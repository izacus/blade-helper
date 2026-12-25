# BladeHelper Windows UI (`bladehelper-win`) — Product Requirements

## Overview

`bladehelper-win` is a lightweight Windows system-tray application and popup control panel for Razer Blade laptops, inspired by ASUS G-Helper. It acts as a thin UI client over IPC (`bladehelper-core`) connected to the persistent `bladehelper-daemon` background service, which owns USB HID communication via `librazer`.

## Window & System Tray Behavior

1. **System Tray Presence**:
   - Displays a custom Razer-inspired neon-green emblem (distinct non-trademarked interlocking cyber-blade design) in the Windows system tray.
   - **Left-click** on the tray icon opens/toggles the popup window (never opens the context menu).
   - **Right-click** on the tray icon opens the context menu (`Show BladeHelper`, `Exit`).
2. **Exit Behavior**:
   - Closing the popup (`×`, `Escape`, or clicking outside) **hides** the window to the tray without exiting.
   - Choosing **Exit** from the tray menu asks `bladehelper-daemon` (`RestoreExitMode`) to switch the laptop EC to the device `Descriptor`'s configured exit mode for the current power source (e.g., **Performance** on AC / **Battery Balanced** on battery for Blade 14 2025, matching Razer Synapse), and terminates `bladehelper-win`.
   - Stopping `bladehelper-daemon` (via Windows Service `Stop`/`Shutdown` or `Ctrl+C` in foreground mode) performs the same graceful shutdown: wakes the IPC listener immediately, stops power monitoring, restores the descriptor's exit mode for the current power source, and exits cleanly.
   - When `bladehelper-daemon` runs as a `LocalSystem` Windows Service, its named pipe uses a protected DACL + Medium Mandatory Integrity Label (`D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;FRFW;;;IU)S:(ML;;NW;;;ME)`) so non-elevated `bladehelper-win` desktop sessions (both local console and Remote Desktop) can communicate with it while blocking Low-integrity/sandboxed apps, other background services, and network clients.
   - On every accepted IPC connection on Windows, `bladehelper-daemon` verifies the peer client process via `GetNamedPipeClientProcessId` + `QueryFullProcessImageNameW` and only allows `bladehelper-win.exe` (or `bladehelper-daemon.exe` for shutdown wakeups) located in the same directory as the daemon executable.
3. **Single-Instance Enforcement**:
   - Only one instance of `bladehelper-win` may run per user session (enforced via a Win32 named mutex `Local\BladeHelperWinSingleInstance`).
   - Launching `bladehelper-win.exe` while an instance is already running signals the existing instance (`Local\BladeHelperWinShowEvent`) to show and focus its popup, then exits immediately without creating duplicate tray icons or windows.
   - Launching normally opens the popup immediately; launching with `--minimized` or `--tray` starts hidden in the tray for login autostart.
4. **Frameless Popup & Multi-Monitor Placement**:
   - Frameless, always-on-top popup (`no-frame: true`) with **no minimize or maximize buttons** — only a compact title bar with a connection status dot, device identity, and a single `×` close button.
   - All UI sections must fit cleanly inside the popup with **no scrollbar**.
   - Opens in the bottom-right corner of the **exact monitor** where the tray icon was clicked (via `GetCursorPos` → `MonitorFromPoint` → `GetMonitorInfoW`), clamped strictly inside that monitor's work area (`rcWork`) so it never renders offscreen on multi-monitor or high-DPI setups.
   - **Click-outside to dismiss**: Clicking anywhere outside the popup hides it back to the tray once it has received foreground focus.

## Visual Design & Theming

1. **G-Helper-Inspired Card & Icon Layout**:
   - Elevated rounded section cards with inline monochrome vector SVG icons (`Path`) in section headers and mode tiles.
   - Active mode tiles are highlighted with a 2px semantic accent border, colored icon, and subtle tinted fill (green for Silent / Battery Saver, blue for Balanced / Battery Balanced, red for Performance, amber for Custom).
   - Live telemetry (power source, slider percentages/RPM) updates smoothly without layout jitter.
2. **Automatic Windows Light / Dark Mode & Accent Color**:
   - Follows the Windows system theme (`Palette.color-scheme == ColorScheme.dark`) and Windows system accent color (`Palette.accent-background`) automatically in real time for UI highlights, focus rings, sliders, and active controls — never hardcoded to dark mode or a single highlight color.

## Keyboard Navigation & Accessibility

1. **Full Keyboard Navigability**:
   - All interactive tiles (`ModeTile`), pill buttons (`PillButton`), sliders, and the close (`×`) button are keyboard-focusable via `Tab` / `Shift+Tab`.
   - Focused controls display a clear `focus-ring` outline.
   - Focused tiles and buttons activate on `Enter` or `Space`.
   - Pressing `Escape` anywhere in the popup dismisses (hides) the window to the tray.

## Functional Controls

All sections and individual controls are strictly capability-gated from the device's `Descriptor` / probed features (`UiCapabilities`): if a capability is unavailable on a given laptop, its section or control is hidden so no empty or broken sections ever appear.

1. **Decoupled Plugged-In vs. On-Battery Power Profiles**:
   - **Plugged In** section (`Silent`, `Balanced`, `Performance`, `Custom`) with right-aligned active power-source badge (`USB-C` / AC) when plugged in; selecting `Custom` while plugged in reveals compact `CPU` (`Low`, `Med`, `High`, `Boost`, `OC`) and `GPU` (`Low`, `Med`, `High`) boost pills.
   - **On Battery** section (`Battery Saver`, `Battery Balanced`) with an `ACTIVE` badge when on battery.
   - Plugged-In and On-Battery performance modes are **decoupled** and configurable independently:
     - Clicking a mode in the **currently active** power state updates the saved preference and immediately applies it to the EC.
     - Clicking a mode in the **inactive** power state (e.g., clicking `Battery Saver` while plugged in, or `Performance` while on battery) **does not** switch the EC to an invalid mode — it only persists that preference for the next AC ↔ Battery transition.
   - Clearly marks both the currently active EC mode and the remembered default profile for each power state.
   - Automatic switching between Plugged-In and On-Battery profiles is always active in `bladehelper-daemon` (no manual auto-switch toggle needed in the UI).
2. **Fan Control**:
   - `Auto`, `Manual`, and `Max Fan` pill buttons plus a live-preview RPM slider bounded by the device's EC-reported `fan_rpm_range` (`0x0d83`, e.g., 2300–5700 RPM).
3. **Battery Health Optimizer** *(shown when supported)*:
   - Fluent-style slider whose blue track fill reflects the **current battery charge percentage** (0–100%), while the circular drag thumb sets the charge limit (50–80% in 5% steps; dragging to 100% at the right edge disables battery health; keyboard-accessible via `Left`/`Right` arrows).
   - Compact `Once: 100%` button at the right edge of the slider that toggles one-time 100% charge (kept visible and disabled when the charge limit is Off so the slider width never shifts mid-drag; hidden only on devices without battery-care support).
   - Gray status caption underneath reading `"One-time charge 100%"` whenever one-time charge is enabled.
   - Right-aligned live charging/draining wattage readout (`+XX.X W` / `-XX.X W`, read via Windows ACPI `CallNtPowerInformation(SystemBatteryState)` with zero USB traffic), hidden when unavailable and polled only while the popup is visible (at most once per second; currently 2.5s).
4. **Laptop Display** *(shown only when the internal panel supports multiple refresh rates)*:
   - Toggle between lowest (e.g. `60Hz`) and maximum (e.g. `120Hz` / `240Hz`) refresh rate on the built-in laptop panel via Windows Display APIs (`QueryDisplayConfig` / `ChangeDisplaySettingsExW`).
   - `"Dynamic refresh rate"` checkbox toggling Windows 11 Dynamic Refresh Rate (`DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE` via `SetDisplayConfig`), shown only when validated as supported by the panel and driver (`SDC_VALIDATE`).
5. **Laptop Keyboard** *(shown when supported)*:
   - Keyboard backlight brightness slider (0–100%), right-aligned `FN-Lock` (`F1–F12` vs. `Media`) pill toggle, and a `"Windows Dynamic Lighting ↗"` shortcut link opening `ms-settings:personalization-lighting`.
6. **Lighting** *(separate section, shown when lid logo is supported)*:
   - Lid Logo mode pills (`Off`, `Static`, `Breathing`) and a `"Disable lid light on battery"` checkbox that automatically turns off the lid light on battery and restores its previous mode when plugged back in.

## Configuration & Persistence

1. **Machine-Wide Storage**:
   - Settings are stored globally for the entire device (all users) in `%ProgramData%\bladehelper\daemon.toml` (`C:\ProgramData\bladehelper\daemon.toml`).
   - All reading and writing of configuration is owned exclusively by `bladehelper-daemon` (including when running as a `LocalSystem` Windows Service); `bladehelper-win` never reads or writes the config file directly and updates settings solely via IPC (`UpdateConfig`).
   - `%ProgramData%\bladehelper` and `daemon.toml` use a protected Windows DACL (`D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`) with inheritance disabled so only `SYSTEM` and `Administrators` have access — blocking standard users, `LocalService`, `NetworkService`, and other virtual service accounts from reading or modifying the config.

## Power Efficiency (Key Requirement)

Power efficiency is a **core design goal** of both `bladehelper-daemon` and `bladehelper-win` — the background helper must have negligible impact on battery life and must not prevent CPU deep C-states, Modern Standby (`S0ix`), or USB Selective Suspend:

1. **Event-Driven Power Monitoring (Zero Idle USB Polling)**:
   - `bladehelper-daemon` must **not** continuously poll the USB HID EC on a timer to detect AC ↔ Battery changes.
   - On Windows, it must subscribe to OS power-source change notifications (`GUID_ACDC_POWER_SOURCE` via `PowerSettingRegisterNotification` with `DEVICE_NOTIFY_CALLBACK`, plus suspend/resume notifications via `PowerRegisterSuspendResumeNotification`), querying the EC only on startup, on actual OS power transitions, on resume from sleep/Modern Standby/hibernate, and on explicit IPC requests from the UI.
   - On **daemon startup** (before accepting IPC requests) and on **wakeup from sleep, Modern Standby, or hibernate**, `bladehelper-daemon` must drop any stale USB HID handle (on resume), reconnect, and reconcile all configured EC states (performance mode for the current power state and lid logo state) even if the power source did not change.
   - Polling is permitted only as a fallback if OS power-notification registration fails.
2. **Zero Idle UI Activity & Non-Blocking Async I/O**:
   - When the `bladehelper-win` popup is hidden in the system tray, it must perform **zero** IPC/USB telemetry requests and minimize background timer wakeups (preferring event-driven wakeups for tray clicks, menu actions, and single-instance signals rather than tight polling loops).
   - Periodic telemetry refreshes run **only** while the popup window is actively visible.
   - All potentially slow OS, IPC, USB HID, and Windows Display API calls (`QueryDisplayConfig`, `SetDisplayConfig`, `ChangeDisplaySettingsExW`, named-pipe IPC requests) must execute asynchronously off the UI event-loop thread so startup, tray opening, and user interactions never hang or stutter.

## Installation & Packaging (Windows MSI)

1. **Per-Machine MSI Installer** (`bladehelper/win/installer/bladehelper.wxs`, packaged via `bladehelper/win/installer/package-msi.ps1` using WiX v4+):
   - Installs `bladehelper-daemon.exe` and `bladehelper-win.exe` side-by-side into `C:\Program Files\BladeHelper\`.
   - Registers and starts `BladeHelperDaemon` ("BladeHelper Daemon") as an auto-start `LocalSystem` Windows Service (`--service`), and cleanly stops/removes it on upgrade or uninstall.
   - Pre-creates `%ProgramData%\bladehelper` for machine-wide configuration.
   - Adds a Start Menu shortcut (`BladeHelper`) with `bladehelper.ico` and registers `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run\BladeHelper` (`"C:\Program Files\BladeHelper\bladehelper-win.exe" --minimized`) so the tray app launches automatically for all users on login.
   - Supports clean in-place upgrades (`MajorUpgrade`).
