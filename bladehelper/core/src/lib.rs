pub mod config;
pub mod display;
pub mod dynamic_lighting;
pub mod hardware_cache;
pub mod ipc;
pub mod protocol;

pub use config::DaemonConfig;
pub use display::{DisplayRefreshTarget, DisplaySwitchOutcome, InternalDisplayState};
pub use dynamic_lighting::is_dynamic_lighting_enabled_for_pid;
pub use hardware_cache::{CachedHardwareProfile, HardwareCache};
pub use protocol::{DeviceSnapshot, Request, Response};
