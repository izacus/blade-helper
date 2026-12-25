# Razer Laptop Tools

The plan here is to use the solid foundation of tdakhran to build something that follows a few core pillars

* easy to maintain
* able to add and adjust devices without needing to own them, i own 1 razer latop and dont plan on another at this time
* cross platform (linux / windows)
  
## What's in this fork?
* librazer published to crates.io for a generic interface other tools can also use
* bhelper (blade helper cli) cross platform tool for managing razer bios and devices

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

1. Find your device's PID using USB tools (e.g., `lsusb` on Linux)
2. Find model number prefix from [Razer support site](https://mysupport.razer.com/app/answers/detail/a_id/5481) (format: RZ09-XXXXX)
3. Add a `Descriptor` entry in `librazer/src/descriptor.rs` with supported features
4. Test with `blade-helper info` and `blade-helper status`

## Reverse Engineering

Read about the reverse engineering process for Razer Blade 16 in [data/README.md](data/README.md). You can follow the steps and adjust the utility for other Razer laptops.

## Acknowledgments

- [tdakhran](https://github.com/tdakhran) who created the first version of the tool
- [razer-ctl](https://github.com/tdakhran/razer-ctl) the original project that did the reverse engineering
- [openrazer](https://github.com/openrazer) for [Reverse-Engineering-USB-Protocol](https://github.com/openrazer/openrazer/wiki/Reverse-Engineering-USB-Protocol)
- [Razer-Linux](https://github.com/Razer-Linux/razer-laptop-control-no-dkms) for USB HID protocol implementation
