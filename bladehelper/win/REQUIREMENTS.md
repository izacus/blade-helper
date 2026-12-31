# BladeHelper Windows UI (`bladehelper.exe`) & Service (`bladehelper-daemon.exe`) — Product Requirements

## Overview

**BladeHelper** (`bladehelper.exe` + `bladehelper-daemon.exe`) is a lightweight Windows system-tray application and popup control panel for Razer Blade laptops, inspired by ASUS G-Helper. It acts as a thin UI client over hardened IPC (`bladehelper-core`) connected to the persistent `BladeHelperDaemon` background service, which owns USB HID communication via `librazer`.

## Window, System Tray & Service Lifecycle

1. **System Tray Presence**:
   - Displays a custom Razer-inspired neon-green emblem (distinct non-trademarked interlocking cyber-blade design) in the Windows system tray and in the popup header.
   - Displays a live tray tooltip with the active performance profile and power source (e.g., `BladeHelper — Performance (USB-C 100W)`, `BladeHelper — Balanced (AC 200W)`, `BladeHelper — Battery Saver (On Battery)`, or `BladeHelper — Service Offline`), kept fresh on status snapshots and throttled hover (`TrayIconEvent::Enter`, zero idle polling).
   - **Left-click** on the tray icon opens/toggles the popup window (never opens the context menu), with a bounce-back guard when focus-loss auto-hide fires on mouse-down.
   - **Right-click** on the tray icon opens the context menu (`Show BladeHelper`, `Exit`).
2. **Exit, Window Lifecycle, Daemon Backoff & Auto-Resume**:
   - The popup `MainWindow` is created lazily on demand (never created at boot when launched with `--minimized` / `--tray`), pre-populated immediately from the last cached telemetry snapshot (~1 KB, zero blank flash), and **destroyed** (dropping its Win32 `HWND`, GPU swapchain, and Slint item tree) after closing (`×`, `Escape`, `Alt+F4`, clicking outside, or opening Windows Dynamic Lighting) while stopping all active UI timers (`focus_timer`, `poll_timer`, `anim_timer`).
   - Choosing **Exit** from the tray menu asks `bladehelper-daemon` (`RestoreExitMode`) to ensure Normal device mode (`0x00`), restore the device `Descriptor`'s configured exit performance mode for the current power source (e.g., **Performance** on AC / **Battery Balanced** on battery for Blade 14 2025, matching Razer Synapse) and restore the display's maximum refresh rate if `switch_refresh_rate_on_battery` was active on battery, drop its USB HID handle, and enter an **inert/paused standby state** (0% CPU, ignoring power/resume events and rejecting non-lifecycle IPC requests) without requiring UAC to stop the Windows Service.
   - Restarting `bladehelper.exe` sends `ResumeControl`, which wakes `bladehelper-daemon` from paused standby, reconnects to the EC, and reconciles all configured profiles and lighting states immediately.
   - Stopping `bladehelper-daemon` (via Windows Service `Stop`/`Shutdown` or `Ctrl+C` in foreground mode) wakes the IPC listener, stops power monitoring, restores Normal device mode + the descriptor's exit mode (unless already paused), and exits cleanly.
3. **IPC & Service Security**:
   - When `bladehelper-daemon` runs as a `LocalSystem` Windows Service (`--service`), its named pipe uses a protected DACL + Medium Mandatory Integrity Label (`D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;0x0012019b;;;IU)S:(ML;;NW;;;ME)` — stripping `FILE_CREATE_PIPE_INSTANCE` from interactive users) so non-elevated desktop sessions can communicate while blocking Low-IL/sandboxed apps, other services, and pipe squatting.
   - On every accepted IPC connection on Windows, `bladehelper-daemon` verifies both the peer executable (`GetNamedPipeClientProcessId` + `QueryFullProcessImageNameW`, allowing only `bladehelper.exe` or `bladehelper-daemon.exe` residing in the exact same directory) and the peer session (`GetNamedPipeClientSessionId`, allowing only the active physical console session or the daemon's own session for shutdown wakeups, blocking cross-session RDP / switched-out sessions from disrupting the active console user).
   - `BladeHelperDaemon` also subscribes to `ServiceControlAccept::SESSION_CHANGE` (`SessionLogon`, `SessionUnlock`, `ConsoleConnect`) so display refresh switches deferred while locked or before user logon reconcile automatically once the console session becomes active.
   - IPC concurrency is bounded (max 8 concurrent connections with RAII slot guards), reads are size-bounded (`64 KiB` request / `256 KiB` response), accept errors back off, and rejected-client warnings are rate-limited.
   - In `--service` mode, `bladehelper-daemon` logs to the **Windows Application Event Log** under source `BladeHelperDaemon` (`error!` → Error, `warn!` → Warning, `info!` → Information; UTF-16 bounded). Foreground runs log to `stderr`.
4. **Single-Instance Enforcement**:
   - Only one instance of `bladehelper.exe` may run per user session (Win32 named mutex `Local\BladeHelperWinSingleInstance`).
   - Launching `bladehelper.exe` while already running signals the existing instance (`Local\BladeHelperWinShowEvent`) via an event-driven blocking listener to show and focus its popup, then exits immediately.
   - Launching normally opens the popup immediately; launching with `--minimized` or `--tray` starts hidden in the tray for login autostart and post-install launch.
5. **Frameless Draggable Popup, Animations, Multi-Monitor & Any-DPI Placement**:
   - Frameless, always-on-top Windows 11 rounded-corner flyout (`no-frame: true`, `WS_EX_TOOLWINDOW`, `DWMWCP_ROUND`) with **no minimize or maximize buttons** — only a pinned title bar (logo, device name, subtitle with SKU / EC firmware / BladeHelper version, and single `×` close button).
   - **Multi-GPU / eGPU-Safe Presentation**: Avoids `WS_EX_LAYERED` on the hardware-accelerated WGL/OpenGL (`femtovg`) flyout window so DWM never blanks or stalls presentation across hybrid iGPU/dGPU/eGPU setups; pins the clicked tray monitor from `TrayIconEvent::Click` coordinates before `show()`, pre-positions onto the target monitor, and asserts `HWND_TOPMOST | SWP_SHOWWINDOW` on open.
   - **Draggable**: Pressing and dragging the title bar invokes native Win32 caption dragging (`ReleaseCapture` + `WM_NCLBUTTONDOWN(HTCAPTION)`) so Windows handles live Per-Monitor V2 DPI scaling seamlessly across monitors; dragged placement is preserved across telemetry polls (clamping only if dynamic expansion overflows `rcWork`), and re-opening from the tray anchors back to the bottom-right corner.
   - **Any DPI Scaling (100%–300%)**: Opens in the bottom-right corner of the **exact monitor** where the tray icon was clicked with DPI-scaled margins (`12 * dpi / 96`) and mixed-DPI coordinate projection. When all sections fit within `rcWork`, the window shrinks tightly with **no scrollbar**; on smaller screens or high DPI (e.g., 200%–300%), the window caps strictly inside `rcWork` and scrolls smoothly below the pinned header.
   - **Click-outside to dismiss**: Clicking anywhere outside the popup hides it back to the tray once it has received foreground focus.

## Visual Design, Accessibility & Theming

1. **G-Helper-Inspired Card, Icon & Micro-Animation Layout**:
   - Modular Slint UI (`theme.slint`, `components.slint`, `app.slint`) with elevated rounded section cards, inline monochrome vector SVG icons (`Path`) in section headers and mode tiles, `overflow: elide` on long titles, and zero layout jitter.
   - Fluent micro-animations: `120ms ease-out` hover/active color transitions on tiles and pills, `100ms` thumb / `180ms` charge-fill transitions on the battery slider, and clipped `140ms ease-out` expand/collapse transitions for the Custom CPU/GPU boost and Manual Fan panels.
   - Active mode tiles use semantic accent borders/fills; all other active controls, sliders, checkboxes, and links follow the Windows system accent color (`Palette.accent-background`).
2. **Automatic Windows Light / Dark Mode & Accent Color**:
   - Follows the Windows system theme (`Palette.color-scheme == ColorScheme.dark`) and Windows accent color automatically in real time — never hardcoded to dark mode.
3. **Keyboard Navigation & UIA Accessibility**:
   - All interactive controls (`ModeTile`, `PillButton`, `BatteryLimitSlider`, sliders, checkboxes, links, `×` close button) are keyboard-focusable via `Tab` / `Shift+Tab`, activate via `Enter` / `Space`, expose full Slint UIA `accessible-*` semantics, and render high-contrast focus rings.
   - Pressing `Escape` immediately after opening dismisses the popup to the tray.

## Functional Controls

All sections and individual controls are strictly capability-gated from the device's `Descriptor` / probed features (`UiCapabilities`): unsupported sections or modes never appear.

1. **Decoupled Plugged-In vs. On-Battery Power Profiles**:
   - **Plugged In** section (`Silent`, `Balanced`, `Performance`, `Custom`) with right-aligned power-source badge (`USB-C` / AC) when plugged in; selecting `Custom` while plugged in reveals compact `CPU` (`Low`, `Med`, `High`, `Boost`, `OC`) and `GPU` (`Low`, `Med`, `High`) boost pills.
   - **On Battery** section (`Battery Saver`, `Battery Balanced` — or the shared Plugged-In modes on models without dedicated battery modes) with a right-aligned `ACTIVE` badge when on battery.
   - Plugged-In and On-Battery performance modes are **decoupled**: clicking a mode in the active power state saves and applies it immediately; clicking a mode in the inactive power state only persists the preference for the next AC ↔ Battery transition without forcing an invalid EC mode.
   - Automatic AC ↔ Battery switching is always active in `bladehelper-daemon`.
2. **Fan Control**:
   - `Auto`, `Manual`, and `Max Fan` pill buttons; the manual RPM slider appears only in `Manual` mode, bounded by the EC-reported `fan_rpm_range` (`0x0d83`, synced to `dev.info.fan_rpm_range`).
3. **Battery Charge Limit** *(shown when supported)*:
   - Fluent-style slider whose accent-colored track fill shows **current battery charge %** (0–100%), while the circular drag thumb tracks smoothly in 1% increments while dragging (immune to background telemetry polls), previews the rounded 5% / `Off (100%)` value live in the section header, and snaps/commits to 50–80% in 5% steps (or 100% = Off at `>= 90%`) on pointer release (keyboard-accessible via arrow/`Home`/`End` keys).
   - `Once: 100%` button at the right edge stays visible and disabled when charge limit is Off (preventing slider width jumps mid-drag) and is hidden only on devices without battery-care support.
   - Caption row underneath displays battery health (`Battery health: XX.X% (full / design Wh)` via `librazer::battery::read_battery_health()`, cached for 60s to avoid SetupDi churn) on the left and `"One-time charge 100%"` on the right when active.
   - Right-aligned live charge % and charging/draining wattage (`97% · +18.4 W` / `-11.2 W` via Windows ACPI `CallNtPowerInformation(SystemBatteryState)`, rejecting unknown `u32::MAX` sentinels), polled only while visible.
4. **Laptop Display** *(shown only when the internal panel supports multiple refresh rates)*:
   - Toggle between lowest (e.g. `60Hz`, or `48Hz` on `48/60Hz` panels) and maximum (e.g. `120Hz` / `240Hz`) refresh rate on the built-in panel via Windows Display APIs (`QueryDisplayConfig` / `SetDisplayConfig` / `ChangeDisplaySettingsExW`), with automatic Windows 10 fallback (`QDC_ONLY_ACTIVE_PATHS` when `QDC_VIRTUAL_REFRESH_RATE_AWARE` is unsupported) and full topology caching (keyed by device name, mode, target adapter LUID/ID for Advanced Optimus MUX switches, and clone state).
   - When the panel and driver support Windows 11 Dynamic Refresh Rate (DRR / VRR, validated via `SDC_VALIDATE`), shows the `"Dynamic refresh rate"` checkbox toggling Windows 11 DRR (`DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE = 0x10` at `min_hz` base rate) and keeps the max-Hz pill highlighted while DRR is active.
   - When Windows 11 DRR / VRR is unavailable on that device, replaces the checkbox with `"Switch to 60Hz on battery"` (using the panel's `min_hz`), persisted in `daemon.toml` (`switch_refresh_rate_on_battery`) and enforced asynchronously by `bladehelper-daemon` on a dedicated single-slot coalescing worker (`DisplaySwitchWorker`, never blocking `Mutex<DeviceController>`, IPC, or S0 suspend). Automatic switches apply dynamically (`dwflags = 0`, preserving the user's saved Windows registry refresh rate), skip cloned monitors and VRR panels, tolerate ±1 Hz fractional timings (`59.94` / `119.88` Hz), and defer cleanly across lock-screen/UAC/clamshell states with bounded interruptible settle retries (`1.5s`, `3s` for USB-C dock unplug topology transitions) plus event-driven retries on `SessionLogon` / `SessionUnlock` / `ConsoleConnect` / `GUID_LIDSWITCH_STATE_CHANGE` (`Closed → Open`) / `WM_DISPLAYCHANGE` (`Request::DisplayTopologyChanged`) / `DisplayResumed` / `ResumeControl`.
   - In Session 0 Windows Service mode, automatic display switches execute via a short-lived, windowless console-session helper (`bladehelper-daemon.exe apply-display-refresh <min|max>`) launched with a scoped RAII privilege guard, least-privilege restricted token (`CreateRestrictedToken(..., DISABLE_MAX_PRIVILEGE | LUA_TOKEN)`), sterile minimal Unicode environment block (`SystemDrive`, `SystemRoot`, `WINDIR`), `System32` working directory, `SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)`, structured exit codes (no inherited handles), and shutdown-interruptible wait with `TerminateProcess` on timeout.
5. **Laptop Keyboard** *(shown when supported)*:
   - Keyboard backlight brightness slider (0–100%), `Top Row` (`F1–F12` vs. `Media`) toggle, and (when `kbd-rgb` is supported) a compact G-Helper-style `Color` row split 50/50 between an effect dropdown (`Static`, `Breathing`, `Spectrum`, `Wave`, `Reactive`, `Starlight`, dynamically probed once per `(model, firmware)` and cached in `hardware_cache.toml`) and collapsed color-square buttons (1 square for single-color effects, 2 squares for dual-color effects like `Breathing`/`Starlight`, a `Fast` / `Medium` / `Slow` speed dropdown for `Reactive`/`Starlight`, or `← Left` / `Right →` pills for `Wave`) launching the native Windows Color Picker (`ChooseColorW` on a dedicated thread).
   - When Windows 11 Dynamic Lighting is enabled for this Razer device (`HKCU\Software\Microsoft\Lighting\AmbientLightingEnabled == 1` and the matching `Devices\HID#VID_1532&PID_XXXX...` entry is enabled), both the keyboard color UI row and daemon EC effect writes are automatically disabled/suppressed so Windows Dynamic Lighting remains uninterrupted, and the shortcut link beneath displays `"Controlled by Windows Dynamic Lighting ↗"` (`ms-settings:personalization-lighting`).
   - Configuring `Top Row` ensures Razer Normal device mode (`0x0004` = `0x00`) so hardware `Fn` hotkeys work natively.
6. **Lighting** *(separate section, shown when lid logo is supported)*:
   - Lid Logo mode pills (`Off`, `Static`, `Breathing`) styled with the Windows OS accent color, plus `"Disable lid logo on battery"` checkbox.
   - While on battery with `"Disable lid logo on battery"` enabled, the hardware lid logo stays `Off`, the UI displays the user's saved AC preference (e.g., `Static`) with an `"Off on battery"` header indicator, and changing the Lid Logo selector saves the new preference without turning the hardware lid logo on until plugged back in (or unchecked).

## Configuration & Persistence

- Machine-wide configuration is stored in `%ProgramData%\bladehelper\daemon.toml` (`C:\ProgramData\bladehelper\daemon.toml`), owned exclusively by `bladehelper-daemon`.
- `%ProgramData%\bladehelper` and `daemon.toml` use Owner=`SYSTEM` + protected Windows DACL (`O:SYG:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`), reject NTFS reparse points/symlinks on both load and save, write atomically via temp file, and fail closed when elevated if permissions cannot be applied.
- On-disk TOML schemas, enum wire names, default paths, and MSI upgrade invariants are protected by automated backwards-compatibility tests (`bladehelper/core/tests/config_compat_tests.rs`) so upgrades never silently reset or orphan user settings.

## Power Efficiency (Key Requirement)

Power efficiency is a **core design goal** of both `bladehelper-daemon` and `bladehelper.exe`:

1. **Event-Driven Power & Resume Monitoring (Zero Idle USB Polling)**:
   - Subscribes to Windows `GUID_ACDC_POWER_SOURCE`, `GUID_CONSOLE_DISPLAY_STATE` (`PowerSettingRegisterNotification`), and suspend/resume (`PowerRegisterSuspendResumeNotification`) notifications — zero idle USB polling.
   - **Zero Traffic or Chatter During Suspend / S0 Modern Standby**: On `PBT_APMSUSPEND`, `bladehelper-daemon` immediately cancels any pending coalesce window, releases its USB HID device handle without sending any EC packets, and enters the same inert standby state used on UI exit — suppressing all AC ↔ Battery notifications (`PBT_POWERSETTINGCHANGE`), USB/EC traffic, and non-lifecycle IPC until wake (`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`).
   - On daemon startup, resume from sleep/Modern Standby/hibernate, console display `Off` → `On` wake (catching AC Modern Standby `506`/`507` and closed-lid AC/DC Display Burst → lid-open cycles where Windows does not fire `PBT_APMRESUMEAUTOMATIC`), same-side AC unplug/replug EC drift, and shutdown, `bladehelper-daemon` ensures Razer Normal device mode (`0x00`, rescuing hardware `Fn` hotkeys if Synapse left the EC in Driver mode `0x03`) and reconciles all configured EC states (only writing `set_perf_mode` on display wake / same-side AC events if the live EC mode actually drifted away from the configured profile).
2. **Zero Idle UI Wakeups & Non-Blocking Async I/O**:
   - While hidden in the tray, `bladehelper.exe` performs **zero** IPC/USB polling and **zero** timer wakeups (event-driven tray/menu/single-instance callbacks; all hide paths stop `focus_timer` and `poll_timer`).
   - All slow IPC, USB HID, and Windows Display API calls run serialized on a background worker thread so the UI never hangs or stutters.

## Installation, PE Metadata & Packaging (Windows MSI)

1. **Per-Machine MSI Installer** ([bladehelper.wxs](file:///c:/Users/Jernej/Workspace/razer-laptop-tools/bladehelper/win/installer/bladehelper.wxs), packaged via [package-msi.ps1](file:///c:/Users/Jernej/Workspace/razer-laptop-tools/bladehelper/win/installer/package-msi.ps1) with WiX Toolset v5.0.2):
   - Installs `bladehelper-daemon.exe`, `bladehelper.exe`, and `LICENSE` into `C:\Program Files\BladeHelper\` with Manufacturer `blade-helper`.
   - Registers and starts `BladeHelperDaemon` as an auto-start `LocalSystem` Windows Service (`--service`), and cleanly stops/removes it on upgrade or uninstall.
   - Adds a Start Menu shortcut (`BladeHelper`) and all-users login autostart (`HKLM\...\Run\BladeHelper` with `--minimized`).
   - Closes any running `bladehelper.exe` cleanly during upgrades/uninstalls (`util:CloseApplication`, no reboot prompts), supports same-version and higher-version in-place upgrades (`MajorUpgrade AllowSameVersionUpgrades="yes"`), and preserves `%ProgramData%\bladehelper\daemon.toml`.
   - Launches `bladehelper.exe --minimized` **unelevated** in the interactive user's session (`InstallUISequence` `After="ExecuteAction"`, `UILevel = 5`) after full-UI install/upgrade.
2. **PE Metadata & Manifests**:
   - All Windows binaries (`bladehelper.exe`, `bladehelper-daemon.exe`, `bhelper.exe`) embed full `VERSIONINFO` metadata (`CompanyName = "blade-helper"` for BladeHelper binaries), `bladehelper.ico`, and Windows manifests (`asInvoker`, Windows 10/11 `supportedOS`, `longPathAware`, UTF-8 `activeCodePage`, and `PerMonitorV2` DPI awareness on `bladehelper.exe`).
