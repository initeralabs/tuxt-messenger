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
    let gui_check = std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--validation-gui");
    let physical = std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--validation-physical");
    let (validation, reopen, recover_once) =
        match std::env::args_os().skip(1).collect::<Vec<_>>().as_slice() {
            [] => (false, false, false),
            [flag] if gui_check || physical || flag == "--validation-receive-only" => {
                (true, false, false)
            }
            [flag] if flag == "--validation-reopen" => (true, true, false),
            [flag] if flag == "--validation-recover-once" => (true, true, true),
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
    let policy = Arc::new(if recover_once {
        server::Policy::recovery_validation(cli)
    } else if gui_check {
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
    let service = Arc::new(if validation {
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
