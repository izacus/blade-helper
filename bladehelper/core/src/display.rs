/// Snapshot of the internal laptop display's refresh-rate capabilities and state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InternalDisplayState {
    /// True if an internal panel with at least two distinct refresh rates was found.
    pub available: bool,
    /// Lowest supported refresh rate at the current resolution (prefers 60Hz when higher rates exist).
    pub min_hz: u32,
    /// Highest supported refresh rate at the current resolution (e.g. 120Hz, 165Hz, 240Hz).
    pub max_hz: u32,
    /// Current active refresh rate in Hz.
    pub current_hz: u32,
    /// Whether Windows 11 Dynamic Refresh Rate (DRR) is supported by this panel and driver.
    pub drr_supported: bool,
    /// Whether Windows 11 Dynamic Refresh Rate (DRR / `BOOST_REFRESH_RATE`) is currently enabled.
    pub drr_enabled: bool,
}

/// Target refresh rate tier for daemon-driven AC ↔ Battery display switching
/// when Windows 11 Dynamic Refresh Rate (DRR / VRR) is unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayRefreshTarget {
    /// Lowest supported refresh rate (prefers 60Hz when higher rates exist, used on battery).
    Min,
    /// Highest supported refresh rate (e.g. 120Hz / 240Hz, used on AC).
    Max,
}

impl DisplayRefreshTarget {
    pub fn as_arg(self) -> &'static str {
        match self {
            Self::Min => "min",
            Self::Max => "max",
        }
    }

    pub fn parse_arg(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "min" => Some(Self::Min),
            "max" => Some(Self::Max),
            _ => None,
        }
    }
}

/// Outcome of attempting an automatic daemon-driven refresh-rate switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplaySwitchOutcome {
    /// Refresh rate was actively switched to the returned Hz.
    Switched(u32),
    /// No switch needed (panel supports Windows DRR/VRR or is already at target Hz).
    NotNeeded,
    /// Switch could not be performed right now and should be retried later
    /// (e.g. lock screen / UAC / RDP access denied, clamshell lid closed, or cloned display).
    Deferred(String),
}

/// Exit codes used by the internal `bladehelper-daemon apply-display-refresh` console helper
/// so Session 0 can distinguish clean completion, transient deferral, and hard errors without
/// inheriting stdout/stderr pipe handles across the privilege boundary.
pub const DISPLAY_HELPER_EXIT_OK: i32 = 0;
pub const DISPLAY_HELPER_EXIT_ERROR: i32 = 1;
pub const DISPLAY_HELPER_EXIT_DEFERRED_ACCESS: i32 = 2;
pub const DISPLAY_HELPER_EXIT_DEFERRED_INACTIVE: i32 = 3;
pub const DISPLAY_HELPER_EXIT_DEFERRED_CLONED: i32 = 4;

/// Output technology constants from `DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY`.
pub const OUTPUT_TECH_LVDS: i32 = 6;
pub const OUTPUT_TECH_DISPLAYPORT_EMBEDDED: i32 = 11;
pub const OUTPUT_TECH_UDI_EMBEDDED: i32 = 13;
pub const OUTPUT_TECH_INTERNAL: i32 = -2147483648; // 0x8000_0000u32 as i32

/// Returns `true` if a `DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY` value represents a built-in laptop panel.
pub fn is_internal_output_technology(tech: i32) -> bool {
    matches!(
        tech,
        OUTPUT_TECH_INTERNAL
            | OUTPUT_TECH_DISPLAYPORT_EMBEDDED
            | OUTPUT_TECH_LVDS
            | OUTPUT_TECH_UDI_EMBEDDED
    )
}

/// Selects `(min_hz, max_hz)` from a list of supported refresh rates at the active resolution.
///
/// Prefers `60` as `min_hz` when available and strictly below `max_hz` (so `48Hz/60Hz` panels
/// still select `(48, 60)` rather than hiding display controls). Returns `None` if fewer than
/// 2 distinct rates exist.
pub fn select_min_max_hz(rates: &[u32]) -> Option<(u32, u32)> {
    let mut unique: Vec<u32> = rates.iter().copied().filter(|&r| r > 0).collect();
    unique.sort_unstable();
    unique.dedup();
    if unique.len() < 2 {
        return None;
    }
    let max_hz = *unique.last().unwrap();
    let min_hz = if unique.contains(&60) && max_hz > 60 {
        60
    } else {
        unique[0]
    };
    if min_hz == max_hz {
        return None;
    }
    Some((min_hz, max_hz))
}

/// Resolves the fixed refresh rate (in Hz) to apply for automatic AC ↔ Battery switching.
///
/// Returns `None` when:
/// - No multi-refresh-rate internal laptop panel is active (e.g., lid closed / clamshell mode),
/// - The panel supports Windows 11 Dynamic Refresh Rate (DRR / VRR) — native VRR is used instead,
/// - The panel is already running at (or within ±1 Hz fractional tolerance of, e.g. `59` vs `60`
///   or `119` vs `120`) the target refresh rate, avoiding unnecessary flicker.
pub fn resolve_display_refresh_hz(
    disp: &InternalDisplayState,
    target: DisplayRefreshTarget,
) -> Option<u32> {
    if !disp.available || disp.drr_supported {
        return None;
    }
    let desired_hz = match target {
        DisplayRefreshTarget::Min => disp.min_hz,
        DisplayRefreshTarget::Max => disp.max_hz,
    };
    if desired_hz == 0 || disp.current_hz.abs_diff(desired_hz) <= 1 {
        None
    } else {
        Some(desired_hz)
    }
}

#[cfg(windows)]
mod win {
    use super::{
        is_internal_output_technology, resolve_display_refresh_hz, select_min_max_hz,
        DisplayRefreshTarget, DisplaySwitchOutcome, InternalDisplayState,
    };
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use std::sync::Mutex;
    use windows_sys::Win32::Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        SetDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
        QDC_VIRTUAL_REFRESH_RATE_AWARE, SDC_ALLOW_CHANGES, SDC_APPLY, SDC_SAVE_TO_DATABASE,
        SDC_USE_SUPPLIED_DISPLAY_CONFIG, SDC_VALIDATE, SDC_VIRTUAL_REFRESH_RATE_AWARE,
    };
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::Graphics::Gdi::{
        ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_UPDATEREGISTRY, DEVMODEW,
        DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH,
        ENUM_CURRENT_SETTINGS,
    };

    // Official wingdi.h constants for Windows 11 Dynamic Refresh Rate (DRR) and mode indices.
    const DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE: u32 = 0x0000_0010;
    const DISPLAYCONFIG_PATH_MODE_IDX_INVALID: u32 = 0xFFFF_FFFF;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_INVALID_PARAMETER: u32 = 87;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    /// Detailed result of probing the active internal display topology.
    pub enum QueryInternalError {
        /// Lock screen (`Winlogon`), UAC secure desktop, or non-interactive session.
        AccessDenied,
        /// Internal display is not active (clamshell / lid closed).
        Inactive,
        /// Internal display is duplicated/cloned with another output.
        Cloned,
        /// Other Windows Display API failure.
        Api(String),
    }

    /// Cached static capabilities of the internal panel keyed by full topology identity
    /// `(device_name, w, h, bpp, target_adapter_luid, target_id, is_cloned_source)`
    /// so clamshell mode, dock/undock, Advanced Optimus MUX switches, clone/extend toggles,
    /// and resolution changes automatically re-probe cleanly.
    struct CachedDisplayCaps {
        device_name: Vec<u16>,
        width: u32,
        height: u32,
        bpp: u32,
        target_luid_low: u32,
        target_luid_high: i32,
        target_id: u32,
        is_cloned_source: bool,
        min_hz: u32,
        max_hz: u32,
        drr_supported: bool,
    }

    static DISPLAY_CAPS: Mutex<Option<CachedDisplayCaps>> = Mutex::new(None);

    struct ActiveDisplayConfig {
        paths: Vec<DISPLAYCONFIG_PATH_INFO>,
        modes: Vec<DISPLAYCONFIG_MODE_INFO>,
        vrr_aware: bool,
    }

    fn query_active_config_with_flags(
        flags: u32,
    ) -> Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>), u32> {
        for _ in 0..3 {
            let mut path_count: u32 = 0;
            let mut mode_count: u32 = 0;
            let status =
                unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
            if status != ERROR_SUCCESS {
                return Err(status);
            }
            let mut paths =
                vec![unsafe { zeroed::<DISPLAYCONFIG_PATH_INFO>() }; path_count as usize];
            let mut modes =
                vec![unsafe { zeroed::<DISPLAYCONFIG_MODE_INFO>() }; mode_count as usize];
            let status = unsafe {
                QueryDisplayConfig(
                    flags,
                    &mut path_count,
                    paths.as_mut_ptr(),
                    &mut mode_count,
                    modes.as_mut_ptr(),
                    ptr::null_mut(),
                )
            };
            if status == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            if status != ERROR_SUCCESS {
                return Err(status);
            }
            paths.truncate(path_count as usize);
            modes.truncate(mode_count as usize);
            return Ok((paths, modes));
        }
        Err(ERROR_INSUFFICIENT_BUFFER)
    }

    /// Queries active CCD paths, automatically falling back to `QDC_ONLY_ACTIVE_PATHS` on
    /// Windows 10 where `QDC_VIRTUAL_REFRESH_RATE_AWARE` returns `ERROR_INVALID_PARAMETER` (87).
    fn query_active_config() -> Result<ActiveDisplayConfig, QueryInternalError> {
        match query_active_config_with_flags(QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_REFRESH_RATE_AWARE)
        {
            Ok((paths, modes)) => Ok(ActiveDisplayConfig {
                paths,
                modes,
                vrr_aware: true,
            }),
            Err(ERROR_INVALID_PARAMETER) => {
                match query_active_config_with_flags(QDC_ONLY_ACTIVE_PATHS) {
                    Ok((paths, modes)) => Ok(ActiveDisplayConfig {
                        paths,
                        modes,
                        vrr_aware: false,
                    }),
                    Err(ERROR_ACCESS_DENIED) => Err(QueryInternalError::AccessDenied),
                    Err(code) => Err(QueryInternalError::Api(format!(
                        "QueryDisplayConfig failed ({})",
                        code
                    ))),
                }
            }
            Err(ERROR_ACCESS_DENIED) => Err(QueryInternalError::AccessDenied),
            Err(code) => Err(QueryInternalError::Api(format!(
                "QueryDisplayConfig failed ({})",
                code
            ))),
        }
    }

    fn source_gdi_device_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<Vec<u16>> {
        let mut name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = unsafe { zeroed() };
        name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        name.header.adapterId = path.sourceInfo.adapterId;
        name.header.id = path.sourceInfo.id;

        let status = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
        if status != ERROR_SUCCESS as i32 {
            return None;
        }
        let len = name
            .viewGdiDeviceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(name.viewGdiDeviceName.len());
        let mut wide = name.viewGdiDeviceName[..len].to_vec();
        wide.push(0);
        Some(wide)
    }

    fn find_internal_path_index(paths: &[DISPLAYCONFIG_PATH_INFO]) -> Option<usize> {
        paths
            .iter()
            .position(|p| is_internal_output_technology(p.targetInfo.outputTechnology))
    }

    /// Returns `true` if another active display path shares the same GDI source as `paths[idx]`
    /// (i.e. Duplicate / Clone mode with an external monitor or projector).
    fn is_source_cloned(paths: &[DISPLAYCONFIG_PATH_INFO], idx: usize) -> bool {
        let src = &paths[idx].sourceInfo;
        paths.iter().enumerate().any(|(i, p)| {
            i != idx
                && p.sourceInfo.id == src.id
                && p.sourceInfo.adapterId.LowPart == src.adapterId.LowPart
                && p.sourceInfo.adapterId.HighPart == src.adapterId.HighPart
        })
    }

    /// Dry-runs `SetDisplayConfig(SDC_VALIDATE)` with `DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE`
    /// at `min_hz` to check whether the internal panel + WDDM driver support Dynamic Refresh Rate
    /// without altering the active display configuration.
    fn probe_drr_supported(
        paths: &[DISPLAYCONFIG_PATH_INFO],
        modes: &[DISPLAYCONFIG_MODE_INFO],
        idx: usize,
        min_hz: u32,
        current_hz: u32,
        vrr_aware: bool,
        is_cloned: bool,
    ) -> bool {
        if !vrr_aware || is_cloned {
            return false;
        }
        if (paths[idx].flags & DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE) != 0 {
            return true;
        }
        let mut test_paths = paths.to_vec();
        test_paths[idx].flags |= DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
        test_paths[idx].targetInfo.refreshRate.Numerator = min_hz;
        test_paths[idx].targetInfo.refreshRate.Denominator = 1;
        // When currently running at the low physical rate (e.g. 60Hz), clear the stale 60Hz
        // targetMode index so CCD isn't pinned to boosting 60Hz -> 60Hz.
        if current_hz.abs_diff(min_hz) <= 1 {
            test_paths[idx].targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        }
        let flags = SDC_VALIDATE
            | SDC_USE_SUPPLIED_DISPLAY_CONFIG
            | SDC_ALLOW_CHANGES
            | SDC_VIRTUAL_REFRESH_RATE_AWARE;
        let status = unsafe {
            SetDisplayConfig(
                test_paths.len() as u32,
                test_paths.as_mut_ptr(),
                modes.len() as u32,
                modes.as_ptr(),
                flags,
            )
        };
        status == ERROR_SUCCESS as i32
    }

    fn query_internal_display_inner(
        reject_cloned: bool,
    ) -> Result<InternalDisplayState, QueryInternalError> {
        let cfg = query_active_config()?;
        let Some(idx) = find_internal_path_index(&cfg.paths) else {
            // Lid closed / clamshell mode — clear stale cache & report inactive
            let mut cache = DISPLAY_CAPS.lock().unwrap_or_else(|e| e.into_inner());
            *cache = None;
            return Err(QueryInternalError::Inactive);
        };
        let path = &cfg.paths[idx];
        let is_cloned = is_source_cloned(&cfg.paths, idx);
        if reject_cloned && is_cloned {
            return Err(QueryInternalError::Cloned);
        }
        let drr_enabled =
            cfg.vrr_aware && (path.flags & DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE) != 0;
        let Some(device_name) = source_gdi_device_name(path) else {
            return Err(QueryInternalError::Api(
                "Could not resolve internal display GDI device name".to_string(),
            ));
        };

        let mut current: DEVMODEW = unsafe { zeroed() };
        current.dmSize = size_of::<DEVMODEW>() as u16;
        if unsafe {
            EnumDisplaySettingsW(device_name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut current)
        } == 0
        {
            return Err(QueryInternalError::Api(
                "EnumDisplaySettingsW(ENUM_CURRENT_SETTINGS) failed".to_string(),
            ));
        }

        let target_luid_low = path.targetInfo.adapterId.LowPart;
        let target_luid_high = path.targetInfo.adapterId.HighPart;
        let target_id = path.targetInfo.id;

        // Reuse cached (min_hz, max_hz, drr_supported) only when full topology identity matches
        let mut cache = DISPLAY_CAPS.lock().unwrap_or_else(|e| e.into_inner());
        let cache_hit = cache.as_ref().is_some_and(|c| {
            c.device_name == device_name
                && c.width == current.dmPelsWidth
                && c.height == current.dmPelsHeight
                && c.bpp == current.dmBitsPerPel
                && c.target_luid_low == target_luid_low
                && c.target_luid_high == target_luid_high
                && c.target_id == target_id
                && c.is_cloned_source == is_cloned
        });

        if !cache_hit {
            let mut rates = Vec::new();
            let mut mode_idx: u32 = 0;
            loop {
                let mut mode: DEVMODEW = unsafe { zeroed() };
                mode.dmSize = size_of::<DEVMODEW>() as u16;
                if unsafe { EnumDisplaySettingsW(device_name.as_ptr(), mode_idx, &mut mode) } == 0 {
                    break;
                }
                if mode.dmPelsWidth == current.dmPelsWidth
                    && mode.dmPelsHeight == current.dmPelsHeight
                    && mode.dmBitsPerPel == current.dmBitsPerPel
                {
                    rates.push(mode.dmDisplayFrequency);
                }
                mode_idx += 1;
            }
            let Some((min_hz, max_hz)) = select_min_max_hz(&rates) else {
                *cache = None;
                return Ok(InternalDisplayState::default());
            };
            let drr_supported = probe_drr_supported(
                &cfg.paths,
                &cfg.modes,
                idx,
                min_hz,
                current.dmDisplayFrequency,
                cfg.vrr_aware,
                is_cloned,
            );
            *cache = Some(CachedDisplayCaps {
                device_name,
                width: current.dmPelsWidth,
                height: current.dmPelsHeight,
                bpp: current.dmBitsPerPel,
                target_luid_low,
                target_luid_high,
                target_id,
                is_cloned_source: is_cloned,
                min_hz,
                max_hz,
                drr_supported,
            });
        }

        if drr_enabled {
            if let Some(c) = cache.as_mut() {
                c.drr_supported = true;
            }
        }
        let caps = cache.as_ref().unwrap();
        Ok(InternalDisplayState {
            available: true,
            min_hz: caps.min_hz,
            max_hz: caps.max_hz,
            current_hz: current.dmDisplayFrequency,
            drr_supported: caps.drr_supported || drr_enabled,
            drr_enabled,
        })
    }

    pub fn query_internal_display() -> InternalDisplayState {
        query_internal_display_inner(false).unwrap_or_default()
    }

    /// Finds the exact enumerated `DEVMODEW` matching `(width, height, bpp)` and `target_hz`
    /// (falling back to closest within ±1 Hz for fractional timings like 59.94 / 119.88 Hz).
    fn find_matching_devmode(
        device_name: &[u16],
        current: &DEVMODEW,
        target_hz: u32,
    ) -> Option<DEVMODEW> {
        let mut best: Option<(u32, DEVMODEW)> = None;
        let mut mode_idx: u32 = 0;
        loop {
            let mut mode: DEVMODEW = unsafe { zeroed() };
            mode.dmSize = size_of::<DEVMODEW>() as u16;
            if unsafe { EnumDisplaySettingsW(device_name.as_ptr(), mode_idx, &mut mode) } == 0 {
                break;
            }
            if mode.dmPelsWidth == current.dmPelsWidth
                && mode.dmPelsHeight == current.dmPelsHeight
                && mode.dmBitsPerPel == current.dmBitsPerPel
            {
                let diff = mode.dmDisplayFrequency.abs_diff(target_hz);
                if diff == 0 {
                    return Some(mode);
                }
                if diff <= 1 && best.as_ref().is_none_or(|(d, _)| diff < *d) {
                    best = Some((diff, mode));
                }
            }
            mode_idx += 1;
        }
        best.map(|(_, m)| m)
    }

    pub fn set_internal_refresh_rate_ex(
        target_hz: u32,
        persist_to_registry: bool,
    ) -> Result<(), String> {
        let mut cfg = query_active_config().map_err(|e| match e {
            QueryInternalError::AccessDenied => {
                "Display access denied (desktop locked or non-interactive)".to_string()
            }
            QueryInternalError::Inactive => "Internal laptop display not found".to_string(),
            QueryInternalError::Cloned => {
                "Internal display is cloned with another monitor".to_string()
            }
            QueryInternalError::Api(msg) => msg,
        })?;
        let idx = find_internal_path_index(&cfg.paths)
            .ok_or_else(|| "Internal laptop display not found".to_string())?;
        let device_name = source_gdi_device_name(&cfg.paths[idx])
            .ok_or_else(|| "Could not resolve internal display GDI name".to_string())?;

        // If DRR is currently enabled, clear it and jump directly to target_hz (no double flicker)
        if cfg.vrr_aware && (cfg.paths[idx].flags & DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE) != 0 {
            cfg.paths[idx].flags &= !DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
            cfg.paths[idx].targetInfo.refreshRate.Numerator = target_hz;
            cfg.paths[idx].targetInfo.refreshRate.Denominator = 1;
            // Clear stale physical targetMode index so CCD switches to the target_hz mode
            // instead of staying pinned on the prior DRR peak rate.
            cfg.paths[idx].targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            let mut flags = SDC_APPLY
                | SDC_USE_SUPPLIED_DISPLAY_CONFIG
                | SDC_ALLOW_CHANGES
                | SDC_VIRTUAL_REFRESH_RATE_AWARE;
            if persist_to_registry {
                flags |= SDC_SAVE_TO_DATABASE;
            }
            let status = unsafe {
                SetDisplayConfig(
                    cfg.paths.len() as u32,
                    cfg.paths.as_mut_ptr(),
                    cfg.modes.len() as u32,
                    cfg.modes.as_ptr(),
                    flags,
                )
            };
            if status == ERROR_SUCCESS as i32 {
                // Verify CCD actually landed on target_hz; otherwise fall through to GDI switch
                let mut verify: DEVMODEW = unsafe { zeroed() };
                verify.dmSize = size_of::<DEVMODEW>() as u16;
                if unsafe {
                    EnumDisplaySettingsW(device_name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut verify)
                } != 0
                    && verify.dmDisplayFrequency.abs_diff(target_hz) <= 1
                {
                    return Ok(());
                }
            }
        }

        let mut current: DEVMODEW = unsafe { zeroed() };
        current.dmSize = size_of::<DEVMODEW>() as u16;
        if unsafe {
            EnumDisplaySettingsW(device_name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut current)
        } == 0
        {
            return Err("EnumDisplaySettingsW failed".to_string());
        }

        let mut mode = find_matching_devmode(&device_name, &current, target_hz).unwrap_or(current);
        mode.dmDisplayFrequency = if mode.dmDisplayFrequency.abs_diff(target_hz) <= 1 {
            mode.dmDisplayFrequency
        } else {
            target_hz
        };
        mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL | DM_DISPLAYFREQUENCY;
        let cds_flags = if persist_to_registry {
            CDS_UPDATEREGISTRY
        } else {
            0
        };
        let res = unsafe {
            ChangeDisplaySettingsExW(
                device_name.as_ptr(),
                &mode,
                ptr::null_mut(),
                cds_flags,
                ptr::null(),
            )
        };
        if res != DISP_CHANGE_SUCCESSFUL {
            return Err(format!(
                "ChangeDisplaySettingsExW({}Hz) failed with code {}",
                target_hz, res
            ));
        }
        Ok(())
    }

    pub fn set_internal_drr(enable: bool) -> Result<(), String> {
        let disp = query_internal_display();
        if !disp.available {
            return Err("Internal laptop display not found".to_string());
        }
        let mut cfg = query_active_config().map_err(|e| match e {
            QueryInternalError::AccessDenied => {
                "Display access denied (desktop locked or non-interactive)".to_string()
            }
            QueryInternalError::Inactive => "Internal laptop display not found".to_string(),
            QueryInternalError::Cloned => {
                "Internal display is cloned with another monitor".to_string()
            }
            QueryInternalError::Api(msg) => msg,
        })?;
        if !cfg.vrr_aware {
            return Err(
                "Dynamic Refresh Rate is not supported on this Windows version".to_string(),
            );
        }
        let idx = find_internal_path_index(&cfg.paths)
            .ok_or_else(|| "Internal laptop display not found".to_string())?;

        if enable {
            // Windows 11 DRR uses the base rate (e.g. 60Hz) + BOOST_REFRESH_RATE (boosts to max_hz)
            cfg.paths[idx].flags |= DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
            cfg.paths[idx].targetInfo.refreshRate.Numerator = disp.min_hz;
            cfg.paths[idx].targetInfo.refreshRate.Denominator = 1;
            if disp.current_hz.abs_diff(disp.min_hz) <= 1 {
                cfg.paths[idx].targetInfo.Anonymous.modeInfoIdx =
                    DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            }
        } else {
            cfg.paths[idx].flags &= !DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
            cfg.paths[idx].targetInfo.refreshRate.Numerator = disp.max_hz;
            cfg.paths[idx].targetInfo.refreshRate.Denominator = 1;
            cfg.paths[idx].targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        }

        let flags = SDC_APPLY
            | SDC_USE_SUPPLIED_DISPLAY_CONFIG
            | SDC_ALLOW_CHANGES
            | SDC_SAVE_TO_DATABASE
            | SDC_VIRTUAL_REFRESH_RATE_AWARE;
        let status = unsafe {
            SetDisplayConfig(
                cfg.paths.len() as u32,
                cfg.paths.as_mut_ptr(),
                cfg.modes.len() as u32,
                cfg.modes.as_ptr(),
                flags,
            )
        };
        if status != ERROR_SUCCESS as i32 {
            return Err(format!(
                "SetDisplayConfig(drr={}) failed ({})",
                enable, status
            ));
        }
        Ok(())
    }

    pub fn apply_display_refresh_target_checked(
        target: DisplayRefreshTarget,
    ) -> Result<DisplaySwitchOutcome, String> {
        let disp = match query_internal_display_inner(true) {
            Ok(d) => d,
            Err(QueryInternalError::AccessDenied) => {
                return Ok(DisplaySwitchOutcome::Deferred(
                    "display access denied (lock screen/UAC/RDP)".to_string(),
                ));
            }
            Err(QueryInternalError::Inactive) => {
                return Ok(DisplaySwitchOutcome::Deferred(
                    "internal display inactive (clamshell/lid closed)".to_string(),
                ));
            }
            Err(QueryInternalError::Cloned) => {
                return Ok(DisplaySwitchOutcome::Deferred(
                    "internal display is cloned with another monitor".to_string(),
                ));
            }
            Err(QueryInternalError::Api(msg)) => return Err(msg),
        };

        let Some(target_hz) = resolve_display_refresh_hz(&disp, target) else {
            return Ok(DisplaySwitchOutcome::NotNeeded);
        };
        // Dynamic-only (no CDS_UPDATEREGISTRY) so automatic battery downclocks never permanently
        // overwrite the user's saved Windows registry refresh rate if the daemon exits or PC powers off.
        set_internal_refresh_rate_ex(target_hz, false)?;
        Ok(DisplaySwitchOutcome::Switched(target_hz))
    }

    pub fn helper_exit_code_for_target(target: DisplayRefreshTarget) -> i32 {
        match query_internal_display_inner(true) {
            Err(QueryInternalError::AccessDenied) => super::DISPLAY_HELPER_EXIT_DEFERRED_ACCESS,
            Err(QueryInternalError::Inactive) => super::DISPLAY_HELPER_EXIT_DEFERRED_INACTIVE,
            Err(QueryInternalError::Cloned) => super::DISPLAY_HELPER_EXIT_DEFERRED_CLONED,
            Err(QueryInternalError::Api(msg)) => {
                eprintln!("Display query failed: {}", msg);
                super::DISPLAY_HELPER_EXIT_ERROR
            }
            Ok(disp) => {
                let Some(target_hz) = resolve_display_refresh_hz(&disp, target) else {
                    return super::DISPLAY_HELPER_EXIT_OK;
                };
                match set_internal_refresh_rate_ex(target_hz, false) {
                    Ok(()) => super::DISPLAY_HELPER_EXIT_OK,
                    Err(e) => {
                        eprintln!("Failed to set {}Hz: {}", target_hz, e);
                        super::DISPLAY_HELPER_EXIT_ERROR
                    }
                }
            }
        }
    }
}

/// Queries the internal laptop display's refresh-rate capabilities and current settings.
pub fn query_internal_display() -> InternalDisplayState {
    #[cfg(windows)]
    {
        win::query_internal_display()
    }
    #[cfg(not(windows))]
    {
        InternalDisplayState::default()
    }
}

/// Sets a fixed refresh rate (in Hz) on the internal laptop display and persists it to the registry.
pub fn set_internal_refresh_rate(target_hz: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::set_internal_refresh_rate_ex(target_hz, true)
    }
    #[cfg(not(windows))]
    {
        let _ = target_hz;
        Err("Display control is only supported on Windows".to_string())
    }
}

/// Enables or disables Windows 11 Dynamic Refresh Rate (DRR) on the internal laptop display.
pub fn set_internal_drr(enable: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::set_internal_drr(enable)
    }
    #[cfg(not(windows))]
    {
        let _ = enable;
        Err("Display control is only supported on Windows".to_string())
    }
}

/// Applies `target` (`Min` on battery, `Max` on AC) to the internal laptop display dynamically
/// (without overwriting the saved Windows registry mode) when the panel is active, uncloned,
/// does not support Windows 11 DRR/VRR, and is not already at the target rate.
pub fn apply_display_refresh_target(
    target: DisplayRefreshTarget,
) -> Result<DisplaySwitchOutcome, String> {
    #[cfg(windows)]
    {
        win::apply_display_refresh_target_checked(target)
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        Ok(DisplaySwitchOutcome::NotNeeded)
    }
}

/// Runs `apply_display_refresh_target` for the console-session helper process and maps the
/// outcome to a structured `DISPLAY_HELPER_EXIT_*` exit code.
pub fn run_display_refresh_helper(target: DisplayRefreshTarget) -> i32 {
    #[cfg(windows)]
    {
        win::helper_exit_code_for_target(target)
    }
    #[cfg(not(windows))]
    {
        let _ = target;
        DISPLAY_HELPER_EXIT_OK
    }
}
