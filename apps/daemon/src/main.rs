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
    if getuid().is_root() || getuid() != geteuid() || std::env::args_os().len() != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
    let instance = paths::Instance::start()?;
    let policy = Arc::new(
        server::Policy::local(std::env::current_exe()?.with_file_name("tuxt"))
            .with_integration(instance.data.join("integration")),
    );
    let (provider, events) = tuxt_bluetooth::Provider::start();
    let service = Arc::new(service::Service::new(
        instance.data.clone(),
        Arc::new(keys::Desktop),
        Arc::new(provider),
    ));
    // Opening never generates a key or prompts. Recovery below can reconnect
    // a previously enabled route and dispatch explicitly consented work.
    let _ = service.open(Mode::Existing, false).await;
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let stop = async move {
        tokio::select! {
            result=tokio::signal::ctrl_c()=>result,
            _=term.recv()=>Ok(()),
        }
    };
    let recovery = tokio::spawn(service.clone().recover(policy.clone()));
    let result = tokio::select! {
        result=server::serve(&instance.listener,service.clone(),policy,stop)=>result,
        _=service.monitor()=>Err(io::ErrorKind::BrokenPipe.into()),
        _=service.receive(events)=>Err(io::ErrorKind::BrokenPipe.into()),
    };
    service.stop_admissions();
    let recovered = recovery.await;
    service
        .shutdown()
        .await
        .map_err(|_| io::ErrorKind::BrokenPipe)?;
    recovered.map_err(|_| io::ErrorKind::BrokenPipe)?;
    result
}
