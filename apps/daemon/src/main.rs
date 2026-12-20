// SPDX-License-Identifier: MPL-2.0

#![forbid(unsafe_code)]

mod keys;
mod paths;
mod phone;
mod server;
mod service;
#[cfg(test)]
mod tests;

use rustix::process::{geteuid, getuid};
use std::{io, process::ExitCode, sync::Arc};
use tuxt_storage::Mode;

#[tokio::main]
async fn main() -> ExitCode {
    if run().await.is_err() {
        eprintln!(
            "tuxtd could not run. Check the private runtime directory, data directory and writer lock."
        );
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

async fn run() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let flag = args.next();
    let mode = flag.as_deref().and_then(|s| s.to_str());
    if args.next().is_some() || (flag.is_some() && mode.is_none()) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let validation = mode.is_some();
    let recover_once = mode == Some("--validation-recover-once");
    let reopen = recover_once || mode == Some("--validation-reopen");
    let setup_only = cfg!(debug_assertions) && mode == Some("--validation-permission-setup");
    let physical = mode == Some("--validation-physical");
    let operator = match mode {
        Some("--validation-gui-offline") => Some(server::Operator::Offline),
        Some("--validation-gui-delayed") => Some(server::Operator::Delayed),
        Some("--validation-gui-once") => Some(server::Operator::Immediate),
        Some(
            "--validation-gui"
            | "--validation-gui-contacts"
            | "--validation-gui-email"
            | "--validation-receive-only",
        )
        | None => None,
        _ if reopen || physical || setup_only => None,
        _ => return Err(io::ErrorKind::PermissionDenied.into()),
    };
    if getuid().is_root() || getuid() != geteuid() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    if validation {
        // Refuse ordinary desktop paths before binding a socket or opening a vault.
        let root = std::env::var("XDG_RUNTIME_DIR").map_err(|_| io::ErrorKind::PermissionDenied)?;
        let dir = std::path::Path::new(&root);
        if dir.parent() != Some(std::path::Path::new("/dev/shm"))
            || dir.canonicalize()? != dir
            || std::env::var("XDG_DATA_HOME").as_ref() != Ok(&root)
            || std::env::var("HOME").as_ref() != Ok(&root)
            || std::env::var("DBUS_SESSION_BUS_ADDRESS").as_ref()
                != Ok(&format!("unix:path={root}/session"))
            || !root.starts_with("/dev/shm/tuxt-check-")
            || dir.join("tuxt").try_exists()? != reopen
            || (reopen && !dir.join("tuxt/history.db").symlink_metadata()?.is_file())
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    let instance = paths::Instance::start()?;
    let cli = std::env::current_exe()?.with_file_name("tuxt");
    let policy = Arc::new(if setup_only {
        server::Policy::permission_validation(cli)
    } else if recover_once {
        server::Policy::recovery_validation(cli)
    } else if let Some(operation) = operator {
        server::Policy::operator_validation(cli, operation)
    } else if matches!(
        mode,
        Some("--validation-gui-contacts" | "--validation-gui-email")
    ) {
        server::Policy::contact_validation(cli, mode == Some("--validation-gui-email"))
    } else if mode == Some("--validation-gui") {
        server::Policy::gui_validation(cli)
    } else if validation {
        server::Policy::validation(cli)
    } else {
        server::Policy::local(cli).with_integration(instance.data.join("integration"))
    });
    let (provider, events) = tuxt_bluetooth::Provider::start();
    let service = service::Service::new(
        instance.data.clone(),
        Arc::new(keys::Desktop),
        Arc::new(provider),
    );
    let service = Arc::new(if validation && operator.is_none() && !setup_only {
        service.validation()
    } else {
        service
    });
    // Opening never generates a key or prompts. Recovery below can reconnect
    // a previously enabled route and dispatch explicitly consented work.
    if reopen {
        service
            .open(Mode::Existing, false)
            .await
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
    } else if !validation {
        let _ = service.open(Mode::Existing, false).await;
    }
    if recover_once {
        use std::io::Read;
        let mut expected = Vec::new();
        io::stdin().take(18).read_to_end(&mut expected)?;
        service
            .check_recovery_target(&expected)
            .await
            .map_err(|_| io::ErrorKind::PermissionDenied)?;
    }
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let stop = async move {
        tokio::select! {
            result=tokio::signal::ctrl_c()=>result,
            _=term.recv()=>Ok(()),
        }
    };
    let recovery = if recover_once {
        let api = service.clone();
        Some(tokio::spawn(async move { api.recover_once().await }))
    } else if validation && !physical {
        None
    } else {
        Some(tokio::spawn(service.clone().recover(policy.clone())))
    };
    let result = tokio::select! {
        result=server::serve(&instance.listener,service.clone(),policy,stop)=>result,
        _=service.monitor()=>Err(io::ErrorKind::BrokenPipe.into()),
        _=service.receive(events)=>Err(io::ErrorKind::BrokenPipe.into()),
    };
    service.stop_admissions();
    let recovered = match recovery {
        Some(task) => task.await,
        None => Ok(()),
    };
    service
        .shutdown()
        .await
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    recovered.map_err(|_| io::ErrorKind::BrokenPipe)?;
    result
}
