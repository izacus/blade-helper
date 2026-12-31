mod service;

use bladehelper_core::{ipc, DaemonConfig};
use bladehelper_daemon::controller::DeviceController;
use bladehelper_daemon::power_monitor::{PowerEventKind, PowerMonitor};
use clap::{Parser, Subcommand};
use log::{debug, error, info, warn};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex,
};

#[derive(Parser)]
#[command(
    name = "bladehelper-daemon",
    version,
    about = "BladeHelper background daemon"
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
    /// Register bladehelper-daemon as an automatic Windows Service (requires Administrator)
    InstallService,
    /// Remove the bladehelper-daemon Windows Service (requires Administrator)
    UninstallService,
    /// Internal helper run in the active console session to switch internal display refresh rate
    #[command(hide = true)]
    ApplyDisplayRefresh {
        /// Target refresh rate tier: "min" (battery, e.g. 60Hz) or "max" (AC, e.g. 120Hz)
        target: String,
    },
}

fn init_logging(is_service: bool, verbose: bool) {
    #[cfg(windows)]
    if is_service {
        let level = if verbose {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        };
        if bladehelper_daemon::event_log::win_event_log::WindowsEventLogger::init(level).is_ok() {
            return;
        }
    }
    #[cfg(not(windows))]
    let _ = is_service;

    let log_level = if verbose { "debug" } else { "info" };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(log_level))
        .format_timestamp_secs()
        .init();
}

fn main() {
    let cli = Cli::parse();
    if let Some(DaemonCommand::ApplyDisplayRefresh { target }) = cli.command {
        #[cfg(windows)]
        unsafe {
            let _ = windows_sys::Win32::System::LibraryLoader::SetDefaultDllDirectories(
                windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
        }
        let Some(parsed) = bladehelper_core::DisplayRefreshTarget::parse_arg(&target) else {
            eprintln!("Invalid display refresh target '{}'", target);
            std::process::exit(bladehelper_core::display::DISPLAY_HELPER_EXIT_ERROR);
        };
        let exit_code = bladehelper_core::display::run_display_refresh_helper(parsed);
        std::process::exit(exit_code);
    }

    init_logging(cli.service, cli.verbose);

    match cli.command {
        Some(DaemonCommand::InstallService) => {
            #[cfg(windows)]
            {
                if let Err(e) = service::win_service::install_service() {
                    error!("Failed to install Windows service: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            #[cfg(not(windows))]
            {
                error!("Windows service installation is only supported on Windows");
                std::process::exit(1);
            }
        }
        Some(DaemonCommand::UninstallService) => {
            #[cfg(windows)]
            {
                if let Err(e) = service::win_service::uninstall_service() {
                    error!("Failed to uninstall Windows service: {}", e);
                    std::process::exit(1);
                }
                return;
            }
            #[cfg(not(windows))]
            {
                error!("Windows service uninstallation is only supported on Windows");
                std::process::exit(1);
            }
        }
        Some(DaemonCommand::ApplyDisplayRefresh { .. }) | None => {}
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

    info!("Starting bladehelper-daemon in foreground mode");
    let shutdown = Arc::new(AtomicBool::new(false));
    #[cfg(windows)]
    install_ctrl_handler(shutdown.clone());
    run_daemon_loop(shutdown, None);
}

#[cfg(windows)]
static CTRL_SHUTDOWN: std::sync::OnceLock<Arc<AtomicBool>> = std::sync::OnceLock::new();

#[cfg(windows)]
unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> i32 {
    if let Some(flag) = CTRL_SHUTDOWN.get() {
        info!("Received console stop signal; initiating graceful shutdown");
        flag.store(true, Ordering::SeqCst);
        std::thread::spawn(|| {
            let _ = ipc::send_default_request(&bladehelper_core::Request::Ping);
        });
        1
    } else {
        0
    }
}

#[cfg(windows)]
fn install_ctrl_handler(shutdown: Arc<AtomicBool>) {
    let _ = CTRL_SHUTDOWN.set(shutdown);
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(Some(console_ctrl_handler), 1);
    }
}

/// Control events forwarded from the Windows Service Control Manager into the daemon loop.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) enum ServiceEvent {
    /// Interactive console session logged on, unlocked, or reconnected.
    SessionActive,
    /// `PBT_APMPOWERSTATUSCHANGE` power-status broadcast from SCM.
    PowerStatusChange,
}

pub(crate) fn run_daemon_loop(
    shutdown: Arc<AtomicBool>,
    service_rx: Option<mpsc::Receiver<ServiceEvent>>,
) {
    if let Err(e) = DaemonConfig::ensure_restricted_dir() {
        warn!("Could not secure daemon config directory on startup: {}", e);
    }
    let config = DaemonConfig::load();
    let poll_ms = config.poll_interval_ms.max(500);
    let controller = Arc::new(Mutex::new(DeviceController::new(config)));

    // Event-driven power-source, reconfiguration, & suspend/hibernate monitor (zero idle USB polling on Windows)
    let poll_ctrl = controller.clone();
    let power_monitor = PowerMonitor::start(shutdown.clone(), poll_ms, move |kind| {
        if let Ok(mut ctrl) = poll_ctrl.lock() {
            match kind {
                PowerEventKind::PowerSourceChanged | PowerEventKind::PowerReconfigured => {
                    ctrl.poll_power_source()
                }
                PowerEventKind::SystemSuspended => ctrl.handle_system_suspend(),
                PowerEventKind::SystemResumed => ctrl.handle_system_resume(),
                PowerEventKind::DisplayResumed => ctrl.handle_display_resume(),
                PowerEventKind::LidOpened => ctrl.handle_session_active(),
            }
        }
    });

    // Listen for Windows Service session logon/unlock/console-connect and power-status events.
    let power_trigger = power_monitor.reconfigure_trigger();
    let session_thread = service_rx.map(|rx| {
        let session_ctrl = controller.clone();
        let session_shutdown = shutdown.clone();
        std::thread::spawn(move || {
            while let Ok(evt) = rx.recv() {
                if session_shutdown.load(Ordering::Relaxed) {
                    break;
                }
                match evt {
                    ServiceEvent::PowerStatusChange => {
                        power_trigger.notify();
                    }
                    ServiceEvent::SessionActive => {
                        // Coalesce bursty logon/unlock notifications and allow desktop activation to settle
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_millis(500);
                        while let Some(rem) =
                            deadline.checked_duration_since(std::time::Instant::now())
                        {
                            if rem.is_zero() {
                                break;
                            }
                            match rx.recv_timeout(rem) {
                                Ok(ServiceEvent::SessionActive) => {}
                                Ok(ServiceEvent::PowerStatusChange) => {
                                    power_trigger.notify();
                                }
                                Err(mpsc::RecvTimeoutError::Timeout) => break,
                                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                            }
                        }
                        if session_shutdown.load(Ordering::Relaxed) {
                            break;
                        }
                        if let Ok(mut ctrl) = session_ctrl.lock() {
                            ctrl.handle_session_active();
                        }
                    }
                }
            }
        })
    });

    let listener = match ipc::bind_listener(ipc::DEFAULT_PIPE_NAME) {
        Ok(l) => {
            info!("IPC listener bound on '{}'", ipc::DEFAULT_PIPE_NAME);
            l
        }
        Err(e) => {
            error!("Failed to bind IPC listener: {}", e);
            shutdown.store(true, Ordering::SeqCst);
            power_monitor.stop();
            return;
        }
    };

    #[cfg(windows)]
    let daemon_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            error!(
                "Cannot determine daemon executable path ({}); refusing to serve IPC",
                e
            );
            shutdown.store(true, Ordering::SeqCst);
            power_monitor.stop();
            return;
        }
    };

    #[cfg(windows)]
    let daemon_session_id = {
        let mut sid: u32 = 0;
        unsafe {
            let _ = windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(
                windows_sys::Win32::System::Threading::GetCurrentProcessId(),
                &mut sid,
            );
        }
        sid
    };

    struct ActiveIpcGuard(Arc<std::sync::atomic::AtomicUsize>);
    impl Drop for ActiveIpcGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    const MAX_CONCURRENT_IPC: usize = 8;
    let active_ipc = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    #[cfg(windows)]
    let mut last_reject_log = std::time::Instant::now() - std::time::Duration::from_secs(60);
    #[cfg(windows)]
    let mut suppressed_rejects: u64 = 0;

    while !shutdown.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok(stream) => {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }
                #[cfg(windows)]
                match ipc::peer_executable_path(&stream) {
                    Ok(client_path) if ipc::is_authorized_client_exe(&daemon_exe, &client_path) => {
                    }
                    Ok(client_path) => {
                        if last_reject_log.elapsed() >= std::time::Duration::from_secs(5) {
                            warn!(
                                "Rejected unauthorized IPC client: {} (suppressed {} prior warnings)",
                                client_path.display(),
                                suppressed_rejects
                            );
                            last_reject_log = std::time::Instant::now();
                            suppressed_rejects = 0;
                        } else {
                            suppressed_rejects += 1;
                        }
                        continue;
                    }
                    Err(e) => {
                        if last_reject_log.elapsed() >= std::time::Duration::from_secs(5) {
                            warn!(
                                "Rejected IPC client (could not identify peer process): {} (suppressed {} prior warnings)",
                                e, suppressed_rejects
                            );
                            last_reject_log = std::time::Instant::now();
                            suppressed_rejects = 0;
                        } else {
                            suppressed_rejects += 1;
                        }
                        continue;
                    }
                }
                #[cfg(windows)]
                {
                    let active_console = unsafe {
                        windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId()
                    };
                    match ipc::peer_session_id(&stream) {
                        Ok(client_sid)
                            if ipc::is_authorized_client_session(
                                daemon_session_id,
                                client_sid,
                                active_console,
                            ) => {}
                        Ok(client_sid) => {
                            if last_reject_log.elapsed() >= std::time::Duration::from_secs(5) {
                                warn!(
                                    "Rejected cross-session IPC client (client_session={}, active_console={}; suppressed {} prior warnings)",
                                    client_sid, active_console, suppressed_rejects
                                );
                                last_reject_log = std::time::Instant::now();
                                suppressed_rejects = 0;
                            } else {
                                suppressed_rejects += 1;
                            }
                            continue;
                        }
                        Err(e) => {
                            if last_reject_log.elapsed() >= std::time::Duration::from_secs(5) {
                                warn!(
                                    "Rejected IPC client (could not verify peer session): {} (suppressed {} prior warnings)",
                                    e, suppressed_rejects
                                );
                                last_reject_log = std::time::Instant::now();
                                suppressed_rejects = 0;
                            } else {
                                suppressed_rejects += 1;
                            }
                            continue;
                        }
                    }
                }
                if active_ipc.load(Ordering::Relaxed) >= MAX_CONCURRENT_IPC {
                    warn!("Dropping IPC connection: too many concurrent clients");
                    continue;
                }
                active_ipc.fetch_add(1, Ordering::SeqCst);
                let active_guard = ActiveIpcGuard(active_ipc.clone());
                let ctrl = controller.clone();
                std::thread::spawn(move || {
                    let _guard = active_guard;
                    if let Err(e) = ipc::handle_connection(stream, |req| {
                        // Answer Ping without locking controller so shutdown wakeups and health checks never stall
                        if matches!(req, bladehelper_core::Request::Ping) {
                            return bladehelper_core::Response::Pong;
                        }
                        match ctrl.lock() {
                            Ok(mut c) => c.handle_request(req),
                            Err(_) => bladehelper_core::Response::Error {
                                message: "Daemon lock poisoned".to_string(),
                            },
                        }
                    }) {
                        if ipc::is_client_disconnect(&e) {
                            debug!("IPC client disconnected before response completed: {}", e);
                        } else {
                            warn!("IPC connection error: {}", e);
                        }
                    }
                });
            }
            Err(e) => {
                warn!("IPC accept error: {}", e);
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }

    shutdown.store(true, Ordering::SeqCst);
    power_monitor.stop();
    if let Some(handle) = session_thread {
        drop(handle);
    }

    // Gracefully restore descriptor exit mode on daemon/service shutdown (matching tray Exit)
    if let Ok(mut ctrl) = controller.lock() {
        if let Err(e) = ctrl.restore_exit_mode() {
            warn!("Could not restore exit mode during shutdown: {}", e);
        }
    }
    info!("bladehelper-daemon stopped cleanly");
}
