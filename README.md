# BladeHelper & Razer Laptop Tools

A cross-platform Rust toolkit and Synapse replacement for Razer Blade laptops, built around **BladeHelper** (a lightweight Windows tray UI + background service), **BHelper** (a cross-platform CLI), and **`librazer`** (a shared USB HID library).

## What's in this repository?

- **BladeHelper** (`bladehelper.exe` & `bladehelper-daemon.exe`) — lightweight G-Helper-inspired Windows system-tray UI and event-driven background service (zero idle USB polling) with a per-machine Windows MSI installer
- **BHelper** (`bhelper`) — cross-platform CLI (Windows & Linux) for managing Razer BIOS/EC settings and probing new laptops (`probe-device`)
- **`librazer`** — cross-platform Rust library for Razer laptop USB HID EC control

## Supported Operating Systems

| Component | Windows 10 / 11 (x64) | Linux (x86_64) |
|-----------|:---------------------:|:--------------:|
| **BladeHelper** (Tray UI & Service) | Supported (MSI installer & portable) | Not yet supported |
| **BHelper** (`bhelper` CLI) | Supported | Supported (requires udev rules) |
| **`librazer`** (Rust library) | Supported | Supported |

## Supported Laptops

| Model | Model Number | Features |
|-------|--------------|----------|
| Razer Blade 15" (2019) | RZ09-03017 | Performance, Fan, Keyboard, Lights Always On |
| Razer Blade 14" (2022) | RZ09-0427 | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 15" (2022) | RZ09-0421 | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 17" (2022) | RZ09-0423 | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 14" (2023) | RZ09-0482 | Performance, Fan, Keyboard, Battery Care, Lights Always On |
| Razer Blade 15" (2023) | RZ09-0485 | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 16" (2023) | RZ09-0483 | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 18" (2023) | RZ09-0484 | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 14" (2024) | RZ09-0508 | Performance, Fan, Keyboard, Battery Care, Lights Always On |
| Razer Blade 16" (2024) | RZ09-0510 | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 18" (2024) | RZ09-0509 | Performance, Fan, Keyboard, Logo, Battery Care, Lights Always On |
| Razer Blade 14" (2025) | RZ09-0530 | Performance, Fan, Keyboard, Keyboard RGB, Fn Key Row, Logo, Battery Care, Charger |
| Razer Blade 16" (2025) | RZ09-0528 | Performance, Fan, Keyboard, Logo, Battery Care |
| Razer Blade 18" (2025) | RZ09-0529 | Performance, Fan, Keyboard, Logo, Battery Care |
| Razer Blade 16" (2026) | RZ09-0581 | Performance, Fan, Keyboard, Logo, Battery Care |

Don't see your laptop? See [Adding Support for Your Laptop](#adding-support-for-your-laptop).

## BladeHelper (Windows Tray UI & Background Service)

`bladehelper.exe` + `bladehelper-daemon.exe` provide a fast, battery-friendly replacement for Razer Synapse on Windows:

<p align="center">
  <img src="bladehelper/win/assets/screenshot.png" alt="BladeHelper Windows UI" width="380" />
</p>

### Installing on Windows

[![Download BladeHelper MSI (Latest Release)][msi-badge]][latest-release]

1. Open the [Latest Release][latest-release] and download **`BladeHelper-<version>-x64.msi`**.
2. Run the `.msi` installer and follow the prompts.
3. BladeHelper starts automatically in the system tray — click the tray icon (or open **BladeHelper** from the Start Menu) to configure your laptop.

The MSI installs BladeHelper to `C:\Program Files\BladeHelper\`, registers and starts the `BladeHelperDaemon` background service, adds a Start Menu shortcut, and configures automatic minimized startup at login. To upgrade, run a newer MSI; to remove, uninstall **BladeHelper** from Windows **Settings → Apps**.

### Features
- **Power-Efficient Event-Driven Daemon**: subscribes to Windows `GUID_ACDC_POWER_SOURCE` and suspend/resume notifications (zero idle USB HID polling, zero idle tray CPU wakeups), logs to the Windows Application Event Log in service mode, and automatically reconciles EC state (including restoring Normal mode so hardware `Fn` hotkeys always work) on startup, resume, and shutdown
- **Decoupled Plugged-In & On-Battery Profiles**: configure AC (`Silent`, `Balanced`, `Performance`, `Custom` with CPU/GPU boost) and Battery (`Battery Saver`, `Battery Balanced`) modes independently without forcing invalid EC states
- **Fan Control**: Auto, Manual RPM (per-device EC limits), and Max Fan (in Custom mode)
- **Battery Charge Limit**: Fluent slider whose accent-colored track shows live battery charge % while the thumb sets the 50–80% / Off (100%) limit, plus a `Once: 100%` top-up button, battery health readout (`%` remaining capacity and full/design Wh), and live charging/draining wattage readout
- **Laptop Display**: switch between 60Hz and max refresh rate (e.g. 120Hz / 240Hz), toggle Windows 11 Dynamic Refresh Rate (DRR/VRR) on supported panels, or automatically *"Switch to 60Hz on battery"* via the background daemon when Windows DRR is unavailable
- **Keyboard & Lighting**: backlight brightness, Top Row (`F1–F12` vs `Media`) switch, hardware keyboard RGB effects (`Static`, `Breathing`, `Spectrum`, `Wave`, `Reactive`, `Starlight`) with native Windows Color Picker (automatically disabled when Windows 11 Dynamic Lighting is active), shortcut to Windows Dynamic Lighting, Lid Logo control (`Off`, `Static`, `Breathing`), and *"Disable lid logo on battery"* with automatic restore on AC
- **Native Windows 11 Look & Feel**: automatic Light/Dark mode + Windows accent color, draggable flyout with Per-Monitor V2 DPI scaling (100%–300%), rounded corners, capability-gated sections, full keyboard navigation & UIA accessibility, single-instance guard
- **Secured Windows Service**: runs as `LocalSystem` with machine-wide config in `%ProgramData%\bladehelper\daemon.toml` (protected `SYSTEM` + `Administrators` ACL) and a hardened Medium-IL named pipe verifying both `bladehelper.exe` peer processes and active console session identity

See [bladehelper/win/REQUIREMENTS.md](bladehelper/win/REQUIREMENTS.md) for the full specification.

## BHelper (Cross-Platform CLI)

`bhelper` is a cross-platform command-line interface (Windows & Linux) backed by `librazer`.

### Capabilities
- **Performance Modes**: Balanced, Performance, Silent, Custom (with CPU/GPU boost control), Battery Saver, Battery Balanced
- **Fan Control**: Auto, Manual RPM (single or independent CPU/GPU RPM, per-device range), Max Speed mode, live dual-fan RPM readout
- **Keyboard**: Brightness (0–255), per-key RGB solid color (`#RRGGBB`), Function/Multimedia primary key row switch
- **Lid Logo** (device-dependent): Off, Static, Breathing
- **Battery Care**: Configurable charge limit (50–80% in 5% steps), One-Time Full Charge override, and cross-platform battery health readout (`bhelper get battery-health`)
- **Power Source**: Detect Battery, USB-C PD (40–100 W), and AC adapter (120–400 W) wattage tiers
- **Lights Always On**: Keep lighting active when on battery

### Installation

Download prebuilt binaries (`bhelper-<version>-windows-x64.exe` or `bhelper-<version>-linux-amd64`) from [GitHub Releases][latest-release], or build from source:

```bash
cargo install --path bhelper
```

#### Linux: USB Permissions

On Linux, install udev rules to access the Razer USB HID device without root:

```bash
sudo cp 99-razer.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules
sudo udevadm trigger
```

Then unplug and replug your laptop (or reboot) for the rules to take effect.

### Usage

```
bhelper [OPTIONS] <COMMAND>

Commands:
  status        Show current device status (all settings)
  get           Get a specific setting value
  set           Set a device setting
  info          Show device information
  probe-device  Probe a connected Razer laptop and print a Descriptor snippet
  config        Manage configuration
  help          Print help

Options:
  -v, --verbose  Enable verbose output
      --json     Output in JSON format
  -h, --help     Print help
  -V, --version  Print version
```

### Examples

```bash
# Show all current settings
bhelper status

# Get device info
bhelper info

# Set performance mode
bhelper set perf silent
bhelper set perf custom
bhelper set cpu high
bhelper set gpu medium

# Set fan to manual at 3500 RPM (or separate CPU / GPU RPM) or auto
bhelper set fan manual 3500
bhelper set fan manual 3500 3000
bhelper set fan auto
bhelper set fan max enable

# Set keyboard brightness (0-255), RGB color/effect, and Fn key row
bhelper set keyboard 128
bhelper set keyboard-color "#404040"
bhelper set keyboard-effect breathing --color "#44d62c" --color2 "#0088ff"
bhelper set keyboard-effect starlight --color "#44d62c" --speed 1
bhelper set keyboard-effect wave --direction left
bhelper set fn-key multimedia

# Set lid logo mode (if supported)
bhelper set logo static

# Battery charge limit (50..80 in steps of 5) and one-time charge
bhelper set battery-care enable --limit 75
bhelper set one-time-charge enable

# Check power source / charger
bhelper get charger

# Get JSON output
bhelper --json status
```

## Adding Support for Your Laptop

To request or add support for an unrecognized Razer Blade model, use `bhelper probe-device`:

1. Run the probe command on your Razer laptop (works on both Windows and Linux):
   ```bash
   bhelper probe-device
   ```
   This safely issues read-only EC queries to detect your USB PID, BIOS/DMI model number prefix, EC firmware version, fan RPM limits, HID interfaces, and supported features, and prints a ready-to-paste Rust `Descriptor` snippet.
2. [Open an issue](https://github.com/izacus/blade-helper/issues/new) in this repository with your laptop's exact model name and the full output of `bhelper probe-device`.
3. *(Optional, for contributors)* Paste the generated `Descriptor` into `SUPPORTED` in [librazer/src/descriptor.rs](librazer/src/descriptor.rs), verify its supported `perf_modes` and exit fallback modes (`exit_perf_mode_ac` / `exit_perf_mode_battery`) with `bhelper info` and `bhelper status`, and open a PR.

## Privacy & Security

BladeHelper collects no data and never connects to the internet on its own. All release binaries are built directly on [GitHub Actions](https://github.com/izacus/blade-helper/actions/workflows/release.yml) from public source code, never on a personal machine, to prevent tampering.

## Reverse Engineering

Read about the USB HID protocol and reverse engineering process in [data/README.md](data/README.md).

## Acknowledgments

- [stvnksslr/razer-laptop-tools](https://github.com/stvnksslr/razer-laptop-tools) — the upstream project this repository is forked from
- [Fatalution/r-helper](https://github.com/Fatalution/r-helper), [CPUnity/CPUnity-R-Helper](https://github.com/CPUnity/CPUnity-R-Helper), [Hidden61ade/r-helper](https://github.com/Hidden61ade/r-helper), [sqmagellan/razer-ctl](https://github.com/sqmagellan/razer-ctl), [blauzim/razer-ctl](https://github.com/blauzim/razer-ctl), [chardidathing/razer-ctl](https://github.com/chardidathing/razer-ctl), and [LuShen2022/razer-laptop-tools-patched](https://github.com/LuShen2022/razer-laptop-tools-patched) — additional Razer Blade device descriptors
- [tdakhran](https://github.com/tdakhran) who created the first version of the tool
- [razer-ctl](https://github.com/tdakhran/razer-ctl) the original project that did the reverse engineering
- [openrazer](https://github.com/openrazer) for [Reverse-Engineering-USB-Protocol](https://github.com/openrazer/openrazer/wiki/Reverse-Engineering-USB-Protocol)
- [Razer-Linux](https://github.com/Razer-Linux/razer-laptop-control-no-dkms) for USB HID protocol implementation

## License

All source code in this repository is licensed under the [MIT License](LICENSE). Prebuilt `bladehelper.exe` binaries and Windows MSI installers statically link the [Slint](https://slint.dev/) UI toolkit under `GPL-3.0-only` and are distributed under the GNU General Public License v3.0.

[latest-release]: https://github.com/izacus/blade-helper/releases/latest
[msi-badge]: https://img.shields.io/github/v/release/izacus/blade-helper?style=for-the-badge&logo=data:image/svg%2Bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAxNiAxNiIgZmlsbD0iI2ZmZiI%2BPHBhdGggZD0iTTAgMGg3LjV2Ny41SDB6TTguNSAwSDE2djcuNUg4LjV6TTAgOC41aDcuNVYxNkgwek04LjUgOC41SDE2VjE2SDguNXoiLz48L3N2Zz4%3D&label=Download%20BladeHelper%20MSI&labelColor=24292f&color=2ea043
