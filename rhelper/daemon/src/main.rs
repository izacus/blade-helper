mod service;

use clap::{Parser, Subcommand};
use log::{error, info, warn};
use rhelper_core::{ipc, DaemonConfig};
use rhelper_daemon::controller::DeviceController;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "rhelper-daemon",
    version,
    about = "Razer Helper background daemon"
)]
struct Cli {
    /// Run as a Windows Service (invoked by the Service Control Manager)
    #[arg(long)]
    service: bool,

    /// Enable verbose debug logging
    #[arg(short, long)]
    verbose: bool,

    #[command(subcommand)]
    command: Option<DaemonCommand>,
}

#[derive(Subcommand)]
enum DaemonCommand {
    /// Register rhelper-daemon as an automatic Windows Service (requires Administrator)
    InstallService,
    /// Remove the rhelper-daemon Windows Service (requires Administrator)
    UninstallService,
}

fn main() {
    let cli = Cli::parse();
    let log_level = if cli.verbose { "debug" } else { "info" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(log_level))
        .format_timestamp_secs()
        .init();

    match cli.command {
        Some(DaemonCommand::InstallService) => {
            #[cfg(windows)]
            {
                if let Err(e) = service::win_service::install_service() {
                    error!("Failed to install Windows service: {}", e);
                    std::process::exit(1);
                }
            }
            #[cfg(not(windows))]
            {
                error!("Windows service installation is only supported on Windows");
                std::process::exit(1);
            }
            return;
        }
        Some(DaemonCommand::UninstallService) => {
            #[cfg(windows)]
            {
                if let Err(e) = service::win_service::uninstall_service() {
                    error!("Failed to uninstall Windows service: {}", e);
                    std::process::exit(1);
                }
            }
            #[cfg(not(windows))]
            {
                error!("Windows service uninstallation is only supported on Windows");
                std::process::exit(1);
            }
            return;
        }
        None => {}
    }

    if cli.service {
        #[cfg(windows)]
        {
            if let Err(e) = service::win_service::run_as_service() {
                error!("Failed to start Windows service dispatcher: {}", e);
                std::process::exit(1);
            }
            return;
        }
        #[cfg(not(windows))]
        {
            error!("--service is only supported on Windows; run normally under systemd on Linux");
            std::process::exit(1);
        }
    }

    info!("Starting rhelper-daemon in foreground mode");
    let shutdown = Arc::new(AtomicBool::new(false));
    run_daemon_loop(shutdown);
}

pub(crate) fn run_daemon_loop(shutdown: Arc<AtomicBool>) {
    let config = DaemonConfig::load();
    let poll_ms = config.poll_interval_ms.max(500);
    let controller = Arc::new(Mutex::new(DeviceController::new(config)));

    // Background power-source monitor thread for automatic AC <-> Battery profile switching
    let poll_ctrl = controller.clone();
    let poll_shutdown = shutdown.clone();
    let poll_handle = thread::spawn(move || {
        while !poll_shutdown.load(Ordering::Relaxed) {
            if let Ok(mut ctrl) = poll_ctrl.lock() {
                ctrl.poll_power_source();
            }
            thread::sleep(Duration::from_millis(poll_ms));
        }
    });

    let listener = match ipc::bind_listener(ipc::DEFAULT_PIPE_NAME) {
        Ok(l) => {
            info!("IPC listener bound on '{}'", ipc::DEFAULT_PIPE_NAME);
            l
        }
        Err(e) => {
            error!("Failed to bind IPC listener: {}", e);
            shutdown.store(true, Ordering::SeqCst);
            let _ = poll_handle.join();
            return;
        }
    };

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok(stream) => {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }
                let ctrl = controller.clone();
                if let Err(e) = ipc::handle_connection(stream, |req| match ctrl.lock() {
                    Ok(mut c) => c.handle_request(req),
                    Err(_) => rhelper_core::Response::Error {
                        message: "Daemon lock poisoned".to_string(),
                    },
                }) {
                    warn!("IPC connection error: {}", e);
                }
            }
            Err(e) => {
                warn!("IPC accept error: {}", e);
            }
        }
    }

    shutdown.store(true, Ordering::SeqCst);
    let _ = poll_handle.join();
}
