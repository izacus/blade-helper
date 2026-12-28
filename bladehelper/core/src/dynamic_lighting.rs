//! Windows 11 Dynamic Lighting (HID LampArray) detection.
//!
//! Windows stores global Dynamic Lighting state at
//! `HKCU\Software\Microsoft\Lighting\AmbientLightingEnabled` (`DWORD`: `1` = enabled, `0` = disabled)
//! and per-device state under
//! `HKCU\Software\Microsoft\Lighting\Devices\<HID#VID_XXXX&PID_YYYY...>\AmbientLightingEnabled`.
//!
//! When running as a `LocalSystem` Windows Service (Session 0), `HKCU` maps to `.DEFAULT`
//! rather than the interactive user's hive, so we resolve the active console session user's
//! SID via WTS (`WTSGetActiveConsoleSessionId` → `WTSQueryUserToken` → `TokenUser`) and
//! fall back to scanning loaded local (`S-1-5-21-*`) and Entra ID (`S-1-12-1-*`) user hives
//! under `HKEY_USERS`.

/// Razer USB Vendor ID (`0x1532`).
pub const RAZER_VID: u16 = 0x1532;

/// Returns `true` if a Windows Dynamic Lighting device subkey name (e.g.
/// `HID#VID_1532&PID_02C5&MI_03#8&dcd8a5&0&0000#{...}`) matches the given USB `vid` and `pid`.
pub fn device_subkey_matches_pid(subkey_name: &str, vid: u16, pid: u16) -> bool {
    let needle = format!("VID_{:04X}&PID_{:04X}", vid, pid);
    subkey_name.to_ascii_uppercase().contains(&needle)
}

/// Returns `true` if an `HKEY_USERS` subkey name represents an interactive user profile hive
/// (local/domain `S-1-5-21-*` or Microsoft Entra ID `S-1-12-1-*`, excluding `*_Classes`).
pub fn is_interactive_user_sid(sid: &str) -> bool {
    (sid.starts_with("S-1-5-21-") || sid.starts_with("S-1-12-1-")) && !sid.ends_with("_Classes")
}

/// Evaluates whether Windows Dynamic Lighting is active for a specific device given:
/// - `global_enabled`: value of `Software\Microsoft\Lighting\AmbientLightingEnabled` (when the
///   `Lighting` key exists; on Windows 11 23H2/24H2, missing `None` defaults to enabled `1`), and
/// - `matching_device_values`: per-device `AmbientLightingEnabled` values for every subkey
///   under `Software\Microsoft\Lighting\Devices` matching this device's VID/PID.
///
/// Dynamic Lighting is active for the device if and only if:
/// 1. The global master toggle is not explicitly disabled (`global_enabled.unwrap_or(1) != 0`), AND
/// 2. At least one matching device entry exists under `Devices\` whose per-device toggle is
///    not explicitly disabled (`v.unwrap_or(1) != 0`).
pub fn evaluate_dynamic_lighting_enabled(
    global_enabled: Option<u32>,
    matching_device_values: &[Option<u32>],
) -> bool {
    if global_enabled.unwrap_or(1) == 0 {
        return false;
    }
    if matching_device_values.is_empty() {
        return false;
    }
    matching_device_values.iter().any(|v| v.unwrap_or(1) != 0)
}

/// Returns `true` if Windows 11 Dynamic Lighting is currently enabled for the Razer laptop
/// with USB product ID `pid`.
#[cfg(windows)]
pub fn is_dynamic_lighting_enabled_for_pid(pid: u16) -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_USERS};

    if !is_session_zero() {
        return check_lighting_under_root(HKEY_CURRENT_USER, "Software\\Microsoft\\Lighting", pid)
            .unwrap_or(false);
    }

    // Session 0 (LocalSystem Windows Service): prefer the active console user's hive.
    if let Some(sid) = active_console_user_sid() {
        let path = format!("{}\\Software\\Microsoft\\Lighting", sid);
        return check_lighting_under_root(HKEY_USERS, &path, pid).unwrap_or(false);
    }

    // Fallback if WTS token lookup fails: scan loaded interactive user hives (local + Entra ID).
    check_hkey_users_for_pid(HKEY_USERS, pid)
}

/// Non-Windows platforms do not have Windows Dynamic Lighting.
#[cfg(not(windows))]
pub fn is_dynamic_lighting_enabled_for_pid(_pid: u16) -> bool {
    false
}

#[cfg(windows)]
struct RegKeyGuard(windows_sys::Win32::System::Registry::HKEY);

#[cfg(windows)]
impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::System::Registry::RegCloseKey(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn is_session_zero() -> bool {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;

    let mut session_id: u32 = 1;
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session_id) };
    ok != 0 && session_id == 0
}

#[cfg(windows)]
fn active_console_user_sid() -> Option<String> {
    use std::ptr;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_USER};
    use windows_sys::Win32::System::RemoteDesktop::{
        WTSGetActiveConsoleSessionId, WTSQueryUserToken,
    };

    unsafe {
        let session_id = WTSGetActiveConsoleSessionId();
        if session_id == 0xFFFF_FFFF {
            return None;
        }
        let mut token: HANDLE = ptr::null_mut();
        if WTSQueryUserToken(session_id, &mut token) == 0 || token.is_null() {
            return None;
        }

        let mut needed: u32 = 0;
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            return None;
        }

        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            return None;
        }

        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_str: *mut u16 = ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid_str) == 0 || sid_str.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *sid_str.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(sid_str, len);
        let result = String::from_utf16_lossy(slice);
        LocalFree(sid_str.cast());
        Some(result)
    }
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn open_read_key(
    root: windows_sys::Win32::System::Registry::HKEY,
    subpath: &str,
) -> Option<RegKeyGuard> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegOpenKeyExW, HKEY, KEY_READ};

    let wide = to_wide(subpath);
    let mut hkey: HKEY = std::ptr::null_mut();
    let status = unsafe { RegOpenKeyExW(root, wide.as_ptr(), 0, KEY_READ, &mut hkey) };
    if status == ERROR_SUCCESS && !hkey.is_null() {
        Some(RegKeyGuard(hkey))
    } else {
        None
    }
}

#[cfg(windows)]
fn query_dword(hkey: windows_sys::Win32::System::Registry::HKEY, value_name: &str) -> Option<u32> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegQueryValueExW, REG_DWORD};

    let wide = to_wide(value_name);
    let mut reg_type: u32 = 0;
    let mut data: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            wide.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    if status == ERROR_SUCCESS && reg_type == REG_DWORD {
        Some(data)
    } else {
        None
    }
}

#[cfg(windows)]
fn enum_subkeys(hkey: windows_sys::Win32::System::Registry::HKEY) -> Vec<String> {
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::RegEnumKeyExW;

    let mut result = Vec::new();
    let mut index: u32 = 0;
    let mut buf = vec![0u16; 512];
    loop {
        let mut len: u32 = buf.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                hkey,
                index,
                buf.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status == ERROR_SUCCESS {
            result.push(String::from_utf16_lossy(&buf[..len as usize]));
            index += 1;
        } else if status == ERROR_MORE_DATA && buf.len() < 4096 {
            buf.resize(buf.len() * 2, 0);
        } else if status == ERROR_NO_MORE_ITEMS {
            break;
        } else {
            // Stop immediately on ERROR_KEY_DELETED, ERROR_ACCESS_DENIED, or other errors
            // so a transient registry failure can never spin indefinitely.
            break;
        }
    }
    result
}

/// Checks `<root>\<lighting_path>` for Dynamic Lighting status.
/// Returns `None` if `<lighting_path>` does not exist under `<root>`.
#[cfg(windows)]
fn check_lighting_under_root(
    root: windows_sys::Win32::System::Registry::HKEY,
    lighting_path: &str,
    pid: u16,
) -> Option<bool> {
    let lighting_key = open_read_key(root, lighting_path)?;
    let global_enabled = query_dword(lighting_key.0, "AmbientLightingEnabled");
    let mut device_values = Vec::new();

    if global_enabled.unwrap_or(1) != 0 {
        if let Some(devices_key) = open_read_key(lighting_key.0, "Devices") {
            for subkey_name in enum_subkeys(devices_key.0) {
                if device_subkey_matches_pid(&subkey_name, RAZER_VID, pid) {
                    if let Some(sub_key) = open_read_key(devices_key.0, &subkey_name) {
                        device_values.push(query_dword(sub_key.0, "AmbientLightingEnabled"));
                    }
                }
            }
        }
    }

    Some(evaluate_dynamic_lighting_enabled(
        global_enabled,
        &device_values,
    ))
}

#[cfg(windows)]
fn check_hkey_users_for_pid(
    hkey_users: windows_sys::Win32::System::Registry::HKEY,
    pid: u16,
) -> bool {
    for sid in enum_subkeys(hkey_users) {
        if !is_interactive_user_sid(&sid) {
            continue;
        }
        let path = format!("{}\\Software\\Microsoft\\Lighting", sid);
        if check_lighting_under_root(hkey_users, &path, pid) == Some(true) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_device_subkey_matches_pid() {
        let sample =
            "HID#VID_1532&PID_02C5&MI_03#8&dcd8a5&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert!(device_subkey_matches_pid(sample, RAZER_VID, 0x02c5));
        assert!(device_subkey_matches_pid(
            &sample.to_ascii_lowercase(),
            RAZER_VID,
            0x02c5
        ));
        assert!(!device_subkey_matches_pid(sample, RAZER_VID, 0x02c6));
        assert!(!device_subkey_matches_pid(sample, 0x046d, 0x02c5));
    }

    #[test]
    fn test_is_interactive_user_sid() {
        assert!(is_interactive_user_sid("S-1-5-21-123456-7890-1001"));
        assert!(is_interactive_user_sid("S-1-12-1-123456-7890-1001"));
        assert!(!is_interactive_user_sid(
            "S-1-5-21-123456-7890-1001_Classes"
        ));
        assert!(!is_interactive_user_sid(
            "S-1-12-1-123456-7890-1001_Classes"
        ));
        assert!(!is_interactive_user_sid(".DEFAULT"));
        assert!(!is_interactive_user_sid("S-1-5-18"));
    }

    #[test]
    fn test_evaluate_dynamic_lighting_enabled() {
        // Global enabled + device enabled -> true
        assert!(evaluate_dynamic_lighting_enabled(Some(1), &[Some(1)]));
        // Global omitted (Windows 11 default-on) + device entry present -> true
        assert!(evaluate_dynamic_lighting_enabled(None, &[Some(1)]));
        assert!(evaluate_dynamic_lighting_enabled(None, &[None]));
        // Global enabled + device subkey exists without explicit override -> inherits true
        assert!(evaluate_dynamic_lighting_enabled(Some(1), &[None]));
        // Global enabled + device explicitly disabled -> false
        assert!(!evaluate_dynamic_lighting_enabled(Some(1), &[Some(0)]));
        // Global enabled + multiple entries, one enabled -> true
        assert!(evaluate_dynamic_lighting_enabled(
            Some(1),
            &[Some(0), Some(1)]
        ));
        // Global explicitly disabled -> false even if device says 1
        assert!(!evaluate_dynamic_lighting_enabled(Some(0), &[Some(1)]));
        // Global enabled/omitted but this device has no entry under Devices\ -> false
        assert!(!evaluate_dynamic_lighting_enabled(Some(1), &[]));
        assert!(!evaluate_dynamic_lighting_enabled(None, &[]));
    }
}
