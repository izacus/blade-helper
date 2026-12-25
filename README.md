# Razer Laptop Tools

The plan here is to use the solid foundation of tdakhran to build something that follows a few core pillars

* easy to maintain
* able to add and adjust devices without needing to own them, i own 1 razer latop and dont plan on another at this time
* cross platform (linux / windows)
  
## What's in this fork?
* `librazer` — cross-platform Rust library for Razer laptop USB HID EC control
* `bhelper` (`blade-helper`) — cross-platform CLI for managing Razer BIOS/EC settings and probing new devices (`probe-device`)
* `rhelper-daemon` — power-efficient background service (event-driven Windows power & sleep/hibernate notifications, zero idle USB polling) for automatic AC ↔ Battery profile and lid-logo management
* `rhelper-win` — lightweight G-Helper-inspired Windows system-tray UI (Slint Fluent Light/Dark mode) with a per-machine Windows MSI installer

## RHelper (Windows Tray UI & Background Service)

`rhelper-win` + `rhelper-daemon` provide a lightweight, Synapse-free replacement for managing Razer Blade laptops on Windows:

<p align="center">
  <img src="rhelper/win/assets/screenshot.png" alt="RHelper Windows UI" width="380" />
</p>

### Highlights
- **Power-Efficient Event-Driven Daemon**: uses Windows `GUID_ACDC_POWER_SOURCE` and suspend/resume notifications (zero idle USB HID polling) and reconciles EC state on startup and after sleep/Modern Standby/hibernate
- **Decoupled Plugged-In & On-Battery Profiles**: configure AC and Battery performance modes independently without forcing invalid EC states
- **Capability-Gated UI**: sections and mode tiles adapt automatically to each laptop's `Descriptor` / probed features (no empty or unsupported sections)
- **Native Windows Fluent Light/Dark Mode**: follows Windows system theme automatically, frameless multi-monitor tray popup, full keyboard navigation, single-instance guard
- **Battery Charge Limit & Lid Lighting**: native 50–80% / Off (100%) slider with one-time 100% charge button, plus *"Disable lid light on battery"* with automatic restore on AC
- **Secured Windows Service & MSI Installer**: runs as `LocalSystem` with machine-wide config in `%ProgramData%\rhelper\daemon.toml` (protected `SYSTEM` + `Administrators` ACL) and a Medium-IL named pipe verifying `rhelper-win.exe` peer processes

See [rhelper/win/REQUIREMENTS.md](rhelper/win/REQUIREMENTS.md) for the full specification.

### Installing RHelper on Windows
Download `RHelper-<version>-x64.msi` from [GitHub Releases](../../releases), or build locally with WiX Toolset v4+:

```powershell
.\rhelper\win\installer\package-msi.ps1
```

The MSI installs `rhelper-daemon.exe` and `rhelper-win.exe` to `C:\Program Files\RHelper\`, registers and starts `RHelperDaemon` as an automatic Windows Service, and adds a login autostart entry (`--minimized`) plus Start Menu shortcut.

## Future Features 
* TDP controls + bios controls
* profiles
* a guide on how to get this machine to behave and keep a somewhat consistent battery consumption

## Supported Devices

| Model | Model Number | Features |
|-------|--------------|----------|
| Razer Blade 14" (2023) Mercury | RZ09-0482X | Performance, Fan, Keyboard, Battery Care, Lights Always On |
| Razer Blade 16" (2023) Black | RZ09-0483T | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 14" (2025) | RZ09-0530 | Performance, Fan, Keyboard, Keyboard RGB, Fn Key Row, Logo, Battery Care, Charger |

Additional models can be added - see [Adding Device Support](#adding-device-support) section.

## Features

- **Performance Modes**: Balanced, Performance, Silent, Custom (with CPU/GPU boost control), Battery Saver, Battery Balanced
- **Fan Control**: Auto, Manual RPM (single or independent CPU/GPU RPM, per-device range), Max Speed mode, live dual-fan RPM readout
- **Keyboard**: Brightness (0-255), per-key RGB solid color (`#RRGGBB`), Function/Multimedia primary key row switch
- **Lid Logo** (device-dependent): Off, Static, Breathing
- **Battery Care**: Configurable charge limit (50–80% in 5% steps) and One-Time Full Charge override
- **Power Source**: Detect Battery vs USB-C charger
- **Lights Always On**: Keep lighting active when on battery

## Installation

```bash
cargo install --path bhelper
```

### Linux: USB Permissions

On Linux, you need udev rules to access USB devices without root:

NOTE: this is only for testing and is very insecure, we will likely follow the pattern established by other razer tools

```bash
sudo cp 99-razer.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules
sudo udevadm trigger
```

Then unplug and replug your laptop (or reboot) for the rules to take effect.

## Usage

```
blade-helper [OPTIONS] <COMMAND>

Commands:
  status   Show current device status (all settings)
  get      Get a specific setting value
  set      Set a device setting
  info     Show device information
  config   Manage configuration
  help     Print help

Options:
  -v, --verbose  Enable verbose output
      --json     Output in JSON format
  -h, --help     Print help
  -V, --version  Print version
```

### Examples

```bash
# Show all current settings
blade-helper status

# Get device info
blade-helper info

# Set performance mode to silent
blade-helper set perf silent

# Set custom performance with CPU/GPU boost
blade-helper set perf custom
blade-helper set cpu high
blade-helper set gpu medium

# Set fan to manual at 3500 RPM (or separate CPU / GPU RPM)
blade-helper set fan manual 3500
blade-helper set fan manual 3500 3000

# Set fan to auto
blade-helper set fan auto

# Enable max fan speed
blade-helper set fan max enable

# Set keyboard brightness (0-255) and RGB color
blade-helper set keyboard 128
blade-helper set keyboard-color "#404040"

# Switch Fn key row (function or multimedia primary)
blade-helper set fn-key multimedia

# Set logo mode (if supported)
blade-helper set logo static

# Enable battery care mode (optional --limit 50..80 in steps of 5)
blade-helper set battery-care enable --limit 75
blade-helper set one-time-charge enable

# Check power source / charger
blade-helper get charger

# Get JSON output
blade-helper --json status
```

## Adding Device Support

1. Run `blade-helper probe-device` on your Razer laptop — it auto-detects the USB PID, BIOS/DMI model prefix, EC firmware version, fan RPM limits, and supported features, and prints a ready-to-paste `Descriptor` snippet
2. Add the generated `Descriptor` entry (with supported `perf_modes` and `exit_perf_mode_ac` / `exit_perf_mode_battery`) to `librazer/src/descriptor.rs`
3. Test with `blade-helper info` and `blade-helper status`

## Reverse Engineering

Read about the reverse engineering process for Razer Blade 16 in [data/README.md](data/README.md). You can follow the steps and adjust the utility for other Razer laptops.

## Acknowledgments

- [tdakhran](https://github.com/tdakhran) who created the first version of the tool
- [razer-ctl](https://github.com/tdakhran/razer-ctl) the original project that did the reverse engineering
- [openrazer](https://github.com/openrazer) for [Reverse-Engineering-USB-Protocol](https://github.com/openrazer/openrazer/wiki/Reverse-Engineering-USB-Protocol)
- [Razer-Linux](https://github.com/Razer-Linux/razer-laptop-control-no-dkms) for USB HID protocol implementation
