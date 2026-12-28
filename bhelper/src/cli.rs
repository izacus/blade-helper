use clap::{Parser, Subcommand, ValueEnum};
use librazer::types::{
    BatteryCare, BatteryChargeLimit, CpuBoost, FnKeyMode, GpuBoost, KeyboardEffectKind,
    LightsAlwaysOn, LogoMode, MaxFanSpeedMode, OneTimeCharge, PerfMode, Rgb, WaveDirection,
};

fn parse_effect_speed(s: &str) -> Result<u8, String> {
    let val: u8 = s.parse().map_err(|_| {
        format!(
            "Invalid speed '{}': expected 1 (fast), 2 (medium), or 3 (slow)",
            s
        )
    })?;
    if !(1..=3).contains(&val) {
        return Err(format!(
            "Speed must be between 1 (fast) and 3 (slow), got {}",
            val
        ));
    }
    Ok(val)
}

fn parse_charge_limit(s: &str) -> Result<u8, String> {
    let val: u8 = s
        .parse()
        .map_err(|_| format!("Invalid percentage '{}': expected 50-80", s))?;
    if !(BatteryChargeLimit::MIN_LIMIT..=BatteryChargeLimit::MAX_LIMIT).contains(&val)
        || val % 5 != 0
    {
        return Err(format!(
            "Charge limit must be between {} and {} in steps of 5 (e.g. 50, 55, ..., 80)",
            BatteryChargeLimit::MIN_LIMIT,
            BatteryChargeLimit::MAX_LIMIT
        ));
    }
    Ok(val)
}

#[derive(Parser)]
#[command(name = "blade_helper")]
#[command(author, version, about = "CLI for controlling Razer laptop settings")]
#[command(propagate_version = true)]
pub struct Cli {
    /// Enable verbose output
    #[arg(short, long, global = true)]
    pub verbose: bool,

    /// Output in JSON format
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Show current device status (all settings)
    Status,

    /// Get a specific setting value
    Get {
        /// The setting to retrieve
        #[arg(value_enum)]
        setting: SettingName,
    },

    /// Set a device setting
    Set {
        #[command(subcommand)]
        setting: SetCommand,
    },

    /// Show device information
    Info,

    /// Probe a connected Razer laptop to discover its USB node, firmware, and supported features
    ProbeDevice,

    /// Manage configuration
    Config {
        #[command(subcommand)]
        action: ConfigCommand,
    },
}

#[derive(Subcommand)]
pub enum SetCommand {
    /// Set performance mode (balanced, performance, silent, custom, battery-saver, battery-balanced)
    Perf {
        #[arg(value_enum)]
        mode: PerfMode,
    },

    /// Set CPU boost level (requires custom perf mode)
    Cpu {
        #[arg(value_enum)]
        boost: CpuBoost,
    },

    /// Set GPU boost level (requires custom perf mode)
    Gpu {
        #[arg(value_enum)]
        boost: GpuBoost,
    },

    /// Set fan speed (RPM) or mode
    Fan {
        #[command(subcommand)]
        action: FanCommand,
    },

    /// Set keyboard backlight brightness (0-255)
    Keyboard {
        /// Brightness level (0-255)
        #[arg(value_parser = clap::value_parser!(u8))]
        brightness: u8,
    },

    /// Set solid RGB color across the keyboard (e.g. ff0000 or #404040)
    KeyboardColor {
        /// Hex RGB color (RRGGBB or #RRGGBB)
        color: Rgb,
    },

    /// Set hardware keyboard lighting effect (static, breathing, spectrum, wave, reactive, starlight)
    KeyboardEffect {
        /// Lighting effect kind
        #[arg(value_enum)]
        effect: KeyboardEffectKind,

        /// Primary hex RGB color for color-based effects (default: #44d62c)
        #[arg(short, long)]
        color: Option<Rgb>,

        /// Optional secondary hex RGB color for dual-color effects (breathing, starlight)
        #[arg(long)]
        color2: Option<Rgb>,

        /// Effect speed / duration for reactive and starlight (1=fast, 2=medium, 3=slow)
        #[arg(short, long, value_parser = parse_effect_speed)]
        speed: Option<u8>,

        /// Wave animation direction for wave effect (left or right, default: right)
        #[arg(short, long, value_enum)]
        direction: Option<WaveDirection>,
    },

    /// Set primary function/multimedia key row mode
    FnKey {
        #[arg(value_enum)]
        mode: FnKeyMode,
    },

    /// Set lid logo mode
    Logo {
        #[arg(value_enum)]
        mode: LogoMode,
    },

    /// Enable or disable battery care mode (optional charge limit 50-80%)
    BatteryCare {
        #[arg(value_enum)]
        mode: BatteryCare,

        /// Charge limit percentage when enabling (50-80 in steps of 5, default 80)
        #[arg(short, long, value_parser = parse_charge_limit)]
        limit: Option<u8>,
    },

    /// Enable or disable one-time full charge override
    OneTimeCharge {
        #[arg(value_enum)]
        mode: OneTimeCharge,
    },

    /// Set lights always on mode
    LightsAlwaysOn {
        #[arg(value_enum)]
        mode: LightsAlwaysOn,
    },
}

#[derive(Subcommand)]
pub enum FanCommand {
    /// Set fan to automatic mode
    Auto,

    /// Set fan to manual mode with specific RPM (optionally separate CPU/GPU fan RPM)
    Manual {
        /// Fan speed in RPM (or CPU fan RPM if gpu_rpm is also provided)
        rpm: u16,

        /// Optional separate GPU fan speed in RPM
        gpu_rpm: Option<u16>,
    },

    /// Enable or disable max fan speed mode
    Max {
        #[arg(value_enum)]
        mode: MaxFanSpeedMode,
    },
}

#[derive(Subcommand)]
pub enum ConfigCommand {
    /// Show current configuration
    Show,

    /// Set default profile
    SetDefault {
        /// Profile name to set as default
        profile: String,
    },

    /// Clear cached device PID
    ClearCache,

    /// Show configuration file path
    Path,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum SettingName {
    /// Performance mode
    Perf,
    /// CPU boost level
    Cpu,
    /// GPU boost level
    Gpu,
    /// Fan mode and speed
    Fan,
    /// Max fan speed mode
    MaxFan,
    /// Keyboard backlight brightness
    Keyboard,
    /// Function/multimedia key row mode
    FnKey,
    /// Lid logo mode
    Logo,
    /// Battery care mode
    BatteryCare,
    /// Battery health (remaining capacity vs. design capacity)
    BatteryHealth,
    /// One-time full charge override
    OneTimeCharge,
    /// Power source / charger type
    Charger,
    /// Lights always on mode
    LightsAlwaysOn,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_parse_perf_mode() {
        let cli = Cli::try_parse_from(["bhelper", "set", "perf", "performance"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::Perf {
                    mode: PerfMode::Performance
                }
            }
        ));

        let cli = Cli::try_parse_from(["bhelper", "set", "perf", "battery-saver"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::Perf {
                    mode: PerfMode::BatterySaver
                }
            }
        ));

        let cli = Cli::try_parse_from(["bhelper", "set", "perf", "battery-balanced"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::Perf {
                    mode: PerfMode::BatteryBalanced
                }
            }
        ));
    }

    #[test]
    fn test_parse_charge_limit() {
        for pct in ["50", "55", "60", "65", "70", "75", "80"] {
            assert_eq!(parse_charge_limit(pct).unwrap(), pct.parse::<u8>().unwrap());
        }
        assert!(parse_charge_limit("45").is_err());
        assert!(parse_charge_limit("85").is_err());
        assert!(parse_charge_limit("73").is_err());
        assert!(parse_charge_limit("abc").is_err());
    }

    #[test]
    fn test_cli_parse_battery_and_one_time_charge() {
        let cli =
            Cli::try_parse_from(["bhelper", "set", "battery-care", "enable", "--limit", "75"])
                .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::BatteryCare {
                    mode: BatteryCare::Enable,
                    limit: Some(75)
                }
            }
        ));

        let cli = Cli::try_parse_from(["bhelper", "set", "one-time-charge", "enable"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::OneTimeCharge {
                    mode: OneTimeCharge::Enable
                }
            }
        ));

        let cli = Cli::try_parse_from(["bhelper", "get", "one-time-charge"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Get {
                setting: SettingName::OneTimeCharge
            }
        ));

        let cli = Cli::try_parse_from(["bhelper", "get", "battery-health"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Get {
                setting: SettingName::BatteryHealth
            }
        ));
    }

    #[test]
    fn test_cli_parse_keyboard_color() {
        let cli = Cli::try_parse_from(["bhelper", "set", "keyboard-color", "#ff0080"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::KeyboardColor {
                    color: Rgb {
                        r: 0xff,
                        g: 0x00,
                        b: 0x80
                    }
                }
            }
        ));

        let cli = Cli::try_parse_from([
            "bhelper",
            "set",
            "keyboard-effect",
            "breathing",
            "--color",
            "#44d62c",
            "--color2",
            "#0088ff",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::KeyboardEffect {
                    effect: KeyboardEffectKind::Breathing,
                    color: Some(Rgb {
                        r: 0x44,
                        g: 0xd6,
                        b: 0x2c
                    }),
                    color2: Some(Rgb {
                        r: 0x00,
                        g: 0x88,
                        b: 0xff
                    }),
                    speed: None,
                    direction: None,
                }
            }
        ));

        let cli = Cli::try_parse_from([
            "bhelper",
            "set",
            "keyboard-effect",
            "starlight",
            "-c",
            "#ff0080",
            "--color2",
            "#00ffff",
            "--speed",
            "1",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::KeyboardEffect {
                    effect: KeyboardEffectKind::Starlight,
                    color: Some(Rgb {
                        r: 0xff,
                        g: 0x00,
                        b: 0x80
                    }),
                    color2: Some(Rgb {
                        r: 0x00,
                        g: 0xff,
                        b: 0xff
                    }),
                    speed: Some(1),
                    direction: None,
                }
            }
        ));

        let cli = Cli::try_parse_from([
            "bhelper",
            "set",
            "keyboard-effect",
            "wave",
            "--direction",
            "left",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::KeyboardEffect {
                    effect: KeyboardEffectKind::Wave,
                    color: None,
                    color2: None,
                    speed: None,
                    direction: Some(WaveDirection::Left),
                }
            }
        ));

        assert!(Cli::try_parse_from([
            "bhelper",
            "set",
            "keyboard-effect",
            "reactive",
            "--speed",
            "0"
        ])
        .is_err());
        assert!(Cli::try_parse_from([
            "bhelper",
            "set",
            "keyboard-effect",
            "reactive",
            "--speed",
            "4"
        ])
        .is_err());
    }

    #[test]
    fn test_cli_parse_fn_key() {
        let cli = Cli::try_parse_from(["bhelper", "set", "fn-key", "multimedia"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::FnKey {
                    mode: FnKeyMode::Multimedia
                }
            }
        ));

        let cli = Cli::try_parse_from(["bhelper", "get", "fn-key"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Get {
                setting: SettingName::FnKey
            }
        ));

        let cli = Cli::try_parse_from(["bhelper", "get", "charger"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Get {
                setting: SettingName::Charger
            }
        ));
    }

    #[test]
    fn test_cli_parse_fan_manual() {
        let cli = Cli::try_parse_from(["bhelper", "set", "fan", "manual", "5700"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::Fan {
                    action: FanCommand::Manual {
                        rpm: 5700,
                        gpu_rpm: None
                    }
                }
            }
        ));

        let cli = Cli::try_parse_from(["bhelper", "set", "fan", "manual", "3500", "3000"]).unwrap();
        assert!(matches!(
            cli.command,
            Commands::Set {
                setting: SetCommand::Fan {
                    action: FanCommand::Manual {
                        rpm: 3500,
                        gpu_rpm: Some(3000)
                    }
                }
            }
        ));
    }

    #[test]
    fn test_cli_parse_probe_device() {
        let cli = Cli::try_parse_from(["bhelper", "probe-device"]).unwrap();
        assert!(matches!(cli.command, Commands::ProbeDevice));

        let cli = Cli::try_parse_from(["bhelper", "--json", "probe-device"]).unwrap();
        assert!(cli.json);
        assert!(matches!(cli.command, Commands::ProbeDevice));
    }
}
