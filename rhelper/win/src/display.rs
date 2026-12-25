/// Snapshot of the internal laptop display's refresh-rate capabilities and state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InternalDisplayState {
    /// True if an internal panel with at least two distinct refresh rates was found.
    pub available: bool,
    /// Lowest supported refresh rate at the current resolution (prefers 60Hz if present).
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
/// Prefers `60` as `min_hz` when available; returns `None` if fewer than 2 distinct rates exist.
pub fn select_min_max_hz(rates: &[u32]) -> Option<(u32, u32)> {
    let mut unique: Vec<u32> = rates.iter().copied().filter(|&r| r > 0).collect();
    unique.sort_unstable();
    unique.dedup();
    if unique.len() < 2 {
        return None;
    }
    let min_hz = if unique.contains(&60) { 60 } else { unique[0] };
    let max_hz = *unique.last().unwrap();
    if min_hz == max_hz {
        return None;
    }
    Some((min_hz, max_hz))
}

#[cfg(windows)]
mod win {
    use super::{is_internal_output_technology, select_min_max_hz, InternalDisplayState};
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use std::sync::OnceLock;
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
        DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS,
    };

    // Official wingdi.h constant for Windows 11 Dynamic Refresh Rate (DRR)
    const DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE: u32 = 0x0000_0010;

    /// Cached static capabilities of the internal panel so we never re-enumerate display
    /// modes or run `SetDisplayConfig(SDC_VALIDATE)` repeatedly on the UI thread.
    struct CachedDisplayCaps {
        device_name: Vec<u16>,
        min_hz: u32,
        max_hz: u32,
        drr_supported: bool,
    }

    static DISPLAY_CAPS: OnceLock<Option<CachedDisplayCaps>> = OnceLock::new();

    fn query_active_config(
    ) -> Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>), String> {
        let flags = QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_REFRESH_RATE_AWARE;
        let mut path_count: u32 = 0;
        let mut mode_count: u32 = 0;
        let status =
            unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
        if status != ERROR_SUCCESS {
            return Err(format!("GetDisplayConfigBufferSizes failed ({})", status));
        }
        let mut paths = vec![unsafe { zeroed::<DISPLAYCONFIG_PATH_INFO>() }; path_count as usize];
        let mut modes = vec![unsafe { zeroed::<DISPLAYCONFIG_MODE_INFO>() }; mode_count as usize];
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
        if status != ERROR_SUCCESS {
            return Err(format!("QueryDisplayConfig failed ({})", status));
        }
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        Ok((paths, modes))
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

    /// Dry-runs `SetDisplayConfig(SDC_VALIDATE)` with `DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE`
    /// to check whether the internal panel + WDDM driver support Dynamic Refresh Rate without
    /// altering the active display configuration.
    fn probe_drr_supported(
        paths: &[DISPLAYCONFIG_PATH_INFO],
        modes: &[DISPLAYCONFIG_MODE_INFO],
        idx: usize,
    ) -> bool {
        if (paths[idx].flags & DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE) != 0 {
            return true;
        }
        let mut test_paths = paths.to_vec();
        test_paths[idx].flags |= DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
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

    fn init_display_caps() -> Option<CachedDisplayCaps> {
        let (paths, modes) = query_active_config().ok()?;
        let idx = find_internal_path_index(&paths)?;
        let path = &paths[idx];
        let device_name = source_gdi_device_name(path)?;

        let mut current: DEVMODEW = unsafe { zeroed() };
        current.dmSize = size_of::<DEVMODEW>() as u16;
        if unsafe {
            EnumDisplaySettingsW(device_name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut current)
        } == 0
        {
            return None;
        }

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

        let (min_hz, max_hz) = select_min_max_hz(&rates)?;
        let drr_supported = probe_drr_supported(&paths, &modes, idx);

        Some(CachedDisplayCaps {
            device_name,
            min_hz,
            max_hz,
            drr_supported,
        })
    }

    pub fn query_internal_display() -> InternalDisplayState {
        let Some(caps) = DISPLAY_CAPS.get_or_init(init_display_caps).as_ref() else {
            return InternalDisplayState::default();
        };

        let mut current: DEVMODEW = unsafe { zeroed() };
        current.dmSize = size_of::<DEVMODEW>() as u16;
        let current_hz = if unsafe {
            EnumDisplaySettingsW(
                caps.device_name.as_ptr(),
                ENUM_CURRENT_SETTINGS,
                &mut current,
            )
        } != 0
        {
            current.dmDisplayFrequency
        } else {
            caps.max_hz
        };

        let drr_enabled = query_active_config()
            .ok()
            .and_then(|(paths, _)| {
                let idx = find_internal_path_index(&paths)?;
                Some((paths[idx].flags & DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE) != 0)
            })
            .unwrap_or(false);

        InternalDisplayState {
            available: true,
            min_hz: caps.min_hz,
            max_hz: caps.max_hz,
            current_hz,
            drr_supported: caps.drr_supported,
            drr_enabled,
        }
    }

    pub fn set_internal_refresh_rate(target_hz: u32) -> Result<(), String> {
        // First disable DRR if active so a fixed refresh rate sticks cleanly
        let _ = set_internal_drr(false);

        let (paths, _modes) = query_active_config()?;
        let idx = find_internal_path_index(&paths)
            .ok_or_else(|| "Internal laptop display not found".to_string())?;
        let device_name = source_gdi_device_name(&paths[idx])
            .ok_or_else(|| "Could not resolve internal display GDI name".to_string())?;

        let mut mode: DEVMODEW = unsafe { zeroed() };
        mode.dmSize = size_of::<DEVMODEW>() as u16;
        if unsafe { EnumDisplaySettingsW(device_name.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) }
            == 0
        {
            return Err("EnumDisplaySettingsW failed".to_string());
        }

        mode.dmDisplayFrequency = target_hz;
        mode.dmFields = DM_DISPLAYFREQUENCY;
        let res = unsafe {
            ChangeDisplaySettingsExW(
                device_name.as_ptr(),
                &mode,
                ptr::null_mut(),
                CDS_UPDATEREGISTRY,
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
        let caps = DISPLAY_CAPS
            .get_or_init(init_display_caps)
            .as_ref()
            .ok_or_else(|| "Internal laptop display not found".to_string())?;
        let (mut paths, modes) = query_active_config()?;
        let idx = find_internal_path_index(&paths)
            .ok_or_else(|| "Internal laptop display not found".to_string())?;

        if enable {
            // Windows 11 DRR uses the base rate (e.g. 60Hz) + BOOST_REFRESH_RATE (boosts to 120Hz)
            paths[idx].flags |= DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
            paths[idx].targetInfo.refreshRate.Numerator = caps.min_hz;
            paths[idx].targetInfo.refreshRate.Denominator = 1;
        } else {
            paths[idx].flags &= !DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE;
            paths[idx].targetInfo.refreshRate.Numerator = caps.max_hz;
            paths[idx].targetInfo.refreshRate.Denominator = 1;
        }

        let flags = SDC_APPLY
            | SDC_USE_SUPPLIED_DISPLAY_CONFIG
            | SDC_ALLOW_CHANGES
            | SDC_SAVE_TO_DATABASE
            | SDC_VIRTUAL_REFRESH_RATE_AWARE;
        let status = unsafe {
            SetDisplayConfig(
                paths.len() as u32,
                paths.as_mut_ptr(),
                modes.len() as u32,
                modes.as_ptr(),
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

/// Sets a fixed refresh rate (in Hz) on the internal laptop display.
pub fn set_internal_refresh_rate(target_hz: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::set_internal_refresh_rate(target_hz)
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
