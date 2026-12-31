#[cfg(windows)]
pub mod win_service {
    use log::{debug, error, info};
    use std::ffi::OsString;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    };
    use std::time::Duration;
    use windows_service::{
        define_windows_service,
        service::{
            PowerEventParam, ServiceAccess, ServiceControl, ServiceControlAccept,
            ServiceErrorControl, ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState,
            ServiceStatus, ServiceType, SessionChangeReason,
        },
        service_control_handler::{self, ServiceControlHandlerResult},
        service_dispatcher,
        service_manager::{ServiceManager, ServiceManagerAccess},
    };

    pub const SERVICE_NAME: &str = "BladeHelperDaemon";
    const SERVICE_DISPLAY_NAME: &str = "BladeHelper Daemon";
    const SERVICE_DESCRIPTION: &str =
        "Background service for Razer laptop power profile switching and hardware control";

    define_windows_service!(ffi_service_main, service_main);

    pub fn run_as_service() -> windows_service::Result<()> {
        service_dispatcher::start(SERVICE_NAME, ffi_service_main)
    }

    fn service_main(_args: Vec<OsString>) {
        if let Err(e) = run_service_inner() {
            error!("Service exited with error: {}", e);
        }
    }

    fn run_service_inner() -> windows_service::Result<()> {
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_handler = shutdown.clone();
        let (service_tx, service_rx) = mpsc::channel::<crate::ServiceEvent>();

        let status_handle =
            service_control_handler::register(SERVICE_NAME, move |control| match control {
                ServiceControl::Stop | ServiceControl::Shutdown => {
                    info!("{} received stop/shutdown signal from SCM", SERVICE_NAME);
                    shutdown_handler.store(true, Ordering::SeqCst);
                    // Unblock the IPC accept() loop so the daemon shuts down cleanly
                    std::thread::spawn(|| {
                        let _ = bladehelper_core::ipc::send_default_request(
                            &bladehelper_core::Request::Ping,
                        );
                    });
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::SessionChange(param) => {
                    if matches!(
                        param.reason,
                        SessionChangeReason::SessionLogon
                            | SessionChangeReason::SessionUnlock
                            | SessionChangeReason::ConsoleConnect
                    ) {
                        debug!(
                            "{} received session event {:?} (session {})",
                            SERVICE_NAME, param.reason, param.notification.session_id
                        );
                        let _ = service_tx.send(crate::ServiceEvent::SessionActive);
                    }
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::PowerEvent(PowerEventParam::PowerStatusChange) => {
                    debug!(
                        "{} received PBT_APMPOWERSTATUSCHANGE from SCM",
                        SERVICE_NAME
                    );
                    let _ = service_tx.send(crate::ServiceEvent::PowerStatusChange);
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::PowerEvent(_) => ServiceControlHandlerResult::NoError,
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                _ => ServiceControlHandlerResult::NotImplemented,
            })?;

        status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Running,
            controls_accepted: ServiceControlAccept::STOP
                | ServiceControlAccept::SHUTDOWN
                | ServiceControlAccept::POWER_EVENT
                | ServiceControlAccept::SESSION_CHANGE,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        })?;

        info!("{} service running", SERVICE_NAME);
        crate::run_daemon_loop(shutdown, Some(service_rx));

        let _ = status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::StopPending,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::from_secs(3),
            process_id: None,
        });

        status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Stopped,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        })?;

        Ok(())
    }

    pub fn install_service() -> Result<(), Box<dyn std::error::Error>> {
        let manager =
            ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CREATE_SERVICE)?;
        let exe_path = std::env::current_exe()?;
        let service_info = ServiceInfo {
            name: OsString::from(SERVICE_NAME),
            display_name: OsString::from(SERVICE_DISPLAY_NAME),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: exe_path,
            launch_arguments: vec![OsString::from("--service")],
            dependencies: vec![],
            account_name: None,
            account_password: None,
        };
        let service = manager.create_service(&service_info, ServiceAccess::CHANGE_CONFIG)?;
        service.set_description(SERVICE_DESCRIPTION)?;
        if let Err(e) = bladehelper_core::DaemonConfig::ensure_restricted_dir() {
            log::warn!("Could not pre-create restricted config directory: {}", e);
        }
        println!(
            "Installed Windows service '{}' (start type: Auto). Start it with: sc start {}",
            SERVICE_NAME, SERVICE_NAME
        );
        Ok(())
    }

    pub fn uninstall_service() -> Result<(), Box<dyn std::error::Error>> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let service = manager.open_service(
            SERVICE_NAME,
            ServiceAccess::STOP | ServiceAccess::DELETE | ServiceAccess::QUERY_STATUS,
        )?;
        let _ = service.stop();
        service.delete()?;
        println!("Uninstalled Windows service '{}'", SERVICE_NAME);
        Ok(())
    }
}
