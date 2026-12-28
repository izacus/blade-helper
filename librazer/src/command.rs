use crate::device::Device;
use crate::error::{RazerError, Result};
use crate::packet::Packet;
use crate::types::{
    BatteryCare, BatteryChargeLimit, ChargerInfo, Cluster, CpuBoost, FanMode, FanRpmLimits,
    FanZone, FirmwareVersion, FnKeyMode, GpuBoost, KeyboardEffect, KeyboardEffectKind,
    LightsAlwaysOn, LogoMode, MatrixProtocol, MaxFanSpeedMode, OneTimeCharge, PerfMode,
    PowerSource, Rgb, ThermalZone,
};
use log::{debug, trace};

// USB HID command codes - see data/README.md for protocol details
mod cmd {
    // Device info commands
    pub const GET_FIRMWARE_VERSION: u16 = 0x0087;

    // Performance mode commands
    pub const SET_PERF_MODE: u16 = 0x0d02;
    pub const GET_PERF_MODE: u16 = 0x0d82;
    pub const GET_FAN_RPM_LIMITS: u16 = 0x0d83;
    pub const SET_BOOST: u16 = 0x0d07;
    pub const GET_BOOST: u16 = 0x0d87;

    // Fan commands
    pub const SET_FAN_RPM: u16 = 0x0d01;
    pub const GET_FAN_RPM: u16 = 0x0d81;
    pub const GET_FAN_RPM_ACTUAL: u16 = 0x0d88;
    // Feature flags register (bit 1 = max fan speed 0x02, bit 2 = one-time charge 0x04)
    pub const SET_DEVICE_FLAGS: u16 = 0x070f;
    pub const GET_DEVICE_FLAGS: u16 = 0x078f;

    // Logo commands
    pub const SET_LOGO_POWER: u16 = 0x0300;
    pub const GET_LOGO_POWER: u16 = 0x0380;
    pub const SET_LOGO_MODE: u16 = 0x0302;
    pub const GET_LOGO_MODE: u16 = 0x0382;

    // Keyboard commands
    pub const SET_FN_KEY_MODE: u16 = 0x0206;
    pub const GET_FN_KEY_MODE: u16 = 0x0286;
    pub const SET_KBD_BRIGHTNESS: u16 = 0x0303;
    pub const GET_KBD_BRIGHTNESS: u16 = 0x0383;
    pub const SET_MATRIX_EFFECT: u16 = 0x030a;
    pub const SET_MATRIX_ROW: u16 = 0x030b;
    pub const SET_EXTENDED_MATRIX_EFFECT: u16 = 0x0f02;

    // Lights always on
    pub const SET_LIGHTS_ALWAYS_ON: u16 = 0x0004;
    pub const GET_LIGHTS_ALWAYS_ON: u16 = 0x0084;

    // Battery care & power source
    pub const GET_POWER_SOURCE: u16 = 0x078c;
    pub const SET_BATTERY_CARE: u16 = 0x0712;
    pub const GET_BATTERY_CARE: u16 = 0x0792;
}

fn require_len(args: &[u8], expected: usize) -> Result<()> {
    if args.len() < expected {
        return Err(RazerError::InvalidDataSize {
            expected,
            actual: args.len(),
        });
    }
    Ok(())
}

fn send_command(device: &Device, command: u16, args: &[u8]) -> Result<Packet> {
    trace!("Sending command 0x{:04X} with args {:02X?}", command, args);
    let response = device.send(Packet::new(command, args))?;
    if !response.get_args().starts_with(args) {
        return Err(RazerError::ResponseMismatch);
    }
    Ok(response)
}

fn set_perf_mode_internal(device: &Device, perf_mode: PerfMode, fan_mode: FanMode) -> Result<()> {
    if (fan_mode == FanMode::Manual) && !perf_mode.allows_manual_fan() {
        return Err(RazerError::PreconditionFailed(format!(
            "{:?} allowed only in {:?} or {:?}",
            fan_mode,
            PerfMode::Balanced,
            PerfMode::BatteryBalanced
        )));
    }

    send_command(
        device,
        cmd::SET_PERF_MODE,
        &[
            0x01,
            ThermalZone::Zone1 as u8,
            perf_mode as u8,
            fan_mode as u8,
        ],
    )?;

    // Zone 2 (GPU) may not exist on single-zone / iGPU-only laptops
    match send_command(
        device,
        cmd::SET_PERF_MODE,
        &[
            0x01,
            ThermalZone::Zone2 as u8,
            perf_mode as u8,
            fan_mode as u8,
        ],
    ) {
        Ok(_) | Err(RazerError::CommandNotSupported) => Ok(()),
        Err(e) => Err(e),
    }
}

fn set_boost_internal(device: &Device, cluster: Cluster, boost: u8) -> Result<()> {
    let args = &[0x01, cluster as u8, boost];
    if get_perf_mode(device)? != (PerfMode::Custom, FanMode::Auto) {
        return Err(RazerError::PreconditionFailed(format!(
            "Performance mode must be {:?}",
            PerfMode::Custom
        )));
    }
    let response = device.send(Packet::new(cmd::SET_BOOST, args))?;
    if !response.get_args().starts_with(args) {
        return Err(RazerError::ResponseMismatch);
    }
    Ok(())
}

fn get_boost_internal(device: &Device, cluster: Cluster) -> Result<u8> {
    let response = device.send(Packet::new(cmd::GET_BOOST, &[0, cluster as u8, 0]))?;
    let args = response.get_args();
    require_len(args, 3)?;
    if args[1] != cluster as u8 {
        return Err(RazerError::ResponseMismatch);
    }
    Ok(args[2])
}

/// Sets the laptop's performance mode (Silent, Balanced, or Custom).
///
/// Fan mode is automatically set to Auto. Use [`set_fan_mode`] to switch to manual fan control.
pub fn set_perf_mode(device: &Device, perf_mode: PerfMode) -> Result<()> {
    debug!("Setting performance mode to {:?}", perf_mode);
    set_perf_mode_internal(device, perf_mode, FanMode::Auto)
}

fn get_perf_mode_zone(device: &Device, zone: ThermalZone) -> Result<(PerfMode, FanMode)> {
    let response = device.send(Packet::new(cmd::GET_PERF_MODE, &[0, zone as u8, 0, 0]))?;
    let args = response.get_args();
    require_len(args, 4)?;
    Ok((PerfMode::try_from(args[2])?, FanMode::try_from(args[3])?))
}

/// Gets the current performance mode and fan mode.
///
/// Queries Zone 1 and (if supported) Zone 2, ensuring they match on dual-zone laptops.
pub fn get_perf_mode(device: &Device) -> Result<(PerfMode, FanMode)> {
    let zone1 = get_perf_mode_zone(device, ThermalZone::Zone1)?;
    match get_perf_mode_zone(device, ThermalZone::Zone2) {
        Ok(zone2) if zone1 != zone2 => Err(RazerError::Other(format!(
            "Modes do not match between zones: {:?} vs {:?}",
            zone1, zone2
        ))),
        Ok(_) | Err(RazerError::CommandNotSupported) => Ok(zone1),
        Err(e) => Err(e),
    }
}

/// Sets the CPU boost level. Requires Custom performance mode.
pub fn set_cpu_boost(device: &Device, boost: CpuBoost) -> Result<()> {
    debug!("Setting CPU boost to {:?}", boost);
    set_boost_internal(device, Cluster::Cpu, boost as u8)
}

/// Sets the GPU boost level. Requires Custom performance mode.
pub fn set_gpu_boost(device: &Device, boost: GpuBoost) -> Result<()> {
    debug!("Setting GPU boost to {:?}", boost);
    set_boost_internal(device, Cluster::Gpu, boost as u8)
}

/// Gets the current CPU boost level.
pub fn get_cpu_boost(device: &Device) -> Result<CpuBoost> {
    CpuBoost::try_from(get_boost_internal(device, Cluster::Cpu)?)
}

/// Gets the current GPU boost level.
pub fn get_gpu_boost(device: &Device) -> Result<GpuBoost> {
    GpuBoost::try_from(get_boost_internal(device, Cluster::Gpu)?)
}

fn validate_fan_rpm(rpm: u16, range: (u16, u16)) -> Result<()> {
    let (min_rpm, max_rpm) = range;
    if !(min_rpm..=max_rpm).contains(&rpm) {
        return Err(RazerError::PreconditionFailed(format!(
            "RPM must be between {} and {}, got {}",
            min_rpm, max_rpm, rpm
        )));
    }
    Ok(())
}

/// Sets the fan speed in RPM for a single fan zone (`FanZone::Zone1` = CPU, `FanZone::Zone2` = GPU).
///
/// Requires Balanced or BatteryBalanced performance mode with Manual fan mode.
pub fn set_fan_rpm_zone(device: &Device, fan_zone: FanZone, rpm: u16) -> Result<()> {
    validate_fan_rpm(rpm, device.info.fan_rpm_range)?;
    let (perf_mode, fan_mode) = get_perf_mode(device)?;
    if !perf_mode.allows_manual_fan() || fan_mode != FanMode::Manual {
        return Err(RazerError::PreconditionFailed(format!(
            "Performance mode must be {:?} or {:?} and fan mode must be {:?}",
            PerfMode::Balanced,
            PerfMode::BatteryBalanced,
            FanMode::Manual
        )));
    }
    debug!("Setting fan zone {} RPM to {}", fan_zone as u8, rpm);
    send_command(
        device,
        cmd::SET_FAN_RPM,
        &[0x01, fan_zone as u8, (rpm / 100) as u8],
    )
    .map(|_| ())
}

/// Sets the fan speed in RPM for all fan zones.
///
/// Valid range is determined by [`Descriptor::fan_rpm_range`](crate::descriptor::Descriptor::fan_rpm_range).
/// Requires Balanced or BatteryBalanced performance mode with Manual fan mode.
pub fn set_fan_rpm(device: &Device, rpm: u16) -> Result<()> {
    validate_fan_rpm(rpm, device.info.fan_rpm_range)?;
    let (perf_mode, fan_mode) = get_perf_mode(device)?;
    if !perf_mode.allows_manual_fan() || fan_mode != FanMode::Manual {
        return Err(RazerError::PreconditionFailed(format!(
            "Performance mode must be {:?} or {:?} and fan mode must be {:?}",
            PerfMode::Balanced,
            PerfMode::BatteryBalanced,
            FanMode::Manual
        )));
    }
    debug!("Setting fan RPM to {}", rpm);
    send_command(
        device,
        cmd::SET_FAN_RPM,
        &[0x01, FanZone::Zone1 as u8, (rpm / 100) as u8],
    )?;

    // Zone 2 (GPU) may not exist on single-fan laptops
    match send_command(
        device,
        cmd::SET_FAN_RPM,
        &[0x01, FanZone::Zone2 as u8, (rpm / 100) as u8],
    ) {
        Ok(_) | Err(RazerError::CommandNotSupported) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Gets the current target fan RPM for the specified zone.
pub fn get_fan_rpm(device: &Device, fan_zone: FanZone) -> Result<u16> {
    let response = device.send(Packet::new(cmd::GET_FAN_RPM, &[0x01, fan_zone as u8, 0]))?;
    let args = response.get_args();
    require_len(args, 3)?;
    if args[1] != fan_zone as u8 {
        return Err(RazerError::ResponseMismatch);
    }
    Ok(args[2] as u16 * 100)
}

/// Gets the EC / device firmware version (`0x0087`).
pub fn get_firmware_version(device: &Device) -> Result<FirmwareVersion> {
    let response = device.send(Packet::new(cmd::GET_FIRMWARE_VERSION, &[0x00; 4]))?;
    FirmwareVersion::try_from(response.get_args())
}

/// Gets the hardware fan RPM min/max bounds directly from the EC (`0x0d83`).
pub fn get_fan_rpm_limits(device: &Device) -> Result<FanRpmLimits> {
    let response = device.send(Packet::new(cmd::GET_FAN_RPM_LIMITS, &[0x00; 12]))?;
    FanRpmLimits::try_from(response.get_args())
}

/// Gets the current actual fan speed in RPM for the specified zone (`0x0d88`).
pub fn get_fan_rpm_actual(device: &Device, fan_zone: FanZone) -> Result<u16> {
    let response = device.send(Packet::new(
        cmd::GET_FAN_RPM_ACTUAL,
        &[0x01, fan_zone as u8, 0x00],
    ))?;
    let args = response.get_args();
    if args.len() < 3 {
        return Err(RazerError::InvalidDataSize {
            expected: 3,
            actual: args.len(),
        });
    }
    if args[1] != fan_zone as u8 {
        return Err(RazerError::ResponseMismatch);
    }
    Ok(args[2] as u16 * 100)
}

fn get_device_flags(device: &Device) -> Result<u8> {
    let response = device.send(Packet::new(cmd::GET_DEVICE_FLAGS, &[0]))?;
    response
        .get_args()
        .first()
        .copied()
        .ok_or(RazerError::InvalidDataSize {
            expected: 1,
            actual: 0,
        })
}

fn set_device_flags(device: &Device, flags: u8) -> Result<()> {
    send_command(device, cmd::SET_DEVICE_FLAGS, &[flags]).map(|_| ())
}

fn update_flag_bit(current: u8, mask: u8, enable: bool) -> u8 {
    if enable {
        current | mask
    } else {
        current & !mask
    }
}

/// Enables or disables max fan speed mode. Requires Custom performance mode.
pub fn set_max_fan_speed_mode(device: &Device, mode: MaxFanSpeedMode) -> Result<()> {
    if get_perf_mode(device)?.0 != PerfMode::Custom {
        return Err(RazerError::PreconditionFailed(format!(
            "Performance mode must be {:?}",
            PerfMode::Custom
        )));
    }
    let current = get_device_flags(device)?;
    let updated = update_flag_bit(
        current,
        MaxFanSpeedMode::Enable as u8,
        mode == MaxFanSpeedMode::Enable,
    );
    set_device_flags(device, updated)
}

/// Gets the current max fan speed mode setting.
pub fn get_max_fan_speed_mode(device: &Device) -> Result<MaxFanSpeedMode> {
    let flags = get_device_flags(device)?;
    if (flags & (MaxFanSpeedMode::Enable as u8)) != 0 {
        Ok(MaxFanSpeedMode::Enable)
    } else {
        Ok(MaxFanSpeedMode::Disable)
    }
}

/// Gets the current one-time full charge override setting.
pub fn get_one_time_charge(device: &Device) -> Result<OneTimeCharge> {
    let flags = get_device_flags(device)?;
    if (flags & (OneTimeCharge::Enable as u8)) != 0 {
        Ok(OneTimeCharge::Enable)
    } else {
        Ok(OneTimeCharge::Disable)
    }
}

/// Enables or disables one-time full charge (temporarily charges to 100% once).
pub fn set_one_time_charge(device: &Device, mode: OneTimeCharge) -> Result<()> {
    debug!("Setting one-time charge to {:?}", mode);
    let current = get_device_flags(device)?;
    let updated = update_flag_bit(
        current,
        OneTimeCharge::Enable as u8,
        mode == OneTimeCharge::Enable,
    );
    set_device_flags(device, updated)
}

/// Sets the fan mode to Auto or Manual. Requires Balanced or BatteryBalanced performance mode.
pub fn set_fan_mode(device: &Device, mode: FanMode) -> Result<()> {
    let perf_mode = get_perf_mode(device)?.0;
    if !perf_mode.allows_manual_fan() {
        return Err(RazerError::PreconditionFailed(format!(
            "Performance mode must be {:?} or {:?}",
            PerfMode::Balanced,
            PerfMode::BatteryBalanced
        )));
    }
    set_perf_mode_internal(device, perf_mode, mode)
}

/// Sends a custom USB HID command to the device.
///
/// # Warning
/// Use at your own risk. Incorrect commands may cause unexpected behavior.
pub fn custom_command(device: &Device, command: u16, args: &[u8]) -> Result<()> {
    let report = Packet::new(command, args);
    debug!("Report   {:?}", report);
    let response = device.send(report)?;
    debug!("Response {:?}", response);
    Ok(())
}

fn set_logo_power(device: &Device, mode: LogoMode) -> Result<Packet> {
    match mode {
        LogoMode::Off => send_command(device, cmd::SET_LOGO_POWER, &[1, 4, 0]),
        LogoMode::Static | LogoMode::Breathing => {
            send_command(device, cmd::SET_LOGO_POWER, &[1, 4, 1])
        }
    }
}

fn set_logo_mode_internal(device: &Device, mode: LogoMode) -> Result<Packet> {
    match mode {
        LogoMode::Static => send_command(device, cmd::SET_LOGO_MODE, &[1, 4, 0]),
        LogoMode::Breathing => send_command(device, cmd::SET_LOGO_MODE, &[1, 4, 2]),
        _ => Err(RazerError::Other("Invalid logo mode".to_string())),
    }
}

fn get_logo_power(device: &Device) -> Result<bool> {
    let response = device.send(Packet::new(cmd::GET_LOGO_POWER, &[1, 4, 0]))?;
    let args = response.get_args();
    require_len(args, 3)?;
    match args[2] {
        0 => Ok(false),
        1 => Ok(true),
        v => Err(RazerError::InvalidValue {
            value: v,
            type_name: "LogoPower",
        }),
    }
}

fn get_logo_mode_internal(device: &Device) -> Result<LogoMode> {
    let response = device.send(Packet::new(cmd::GET_LOGO_MODE, &[1, 4, 0]))?;
    let args = response.get_args();
    require_len(args, 3)?;
    match args[2] {
        0 => Ok(LogoMode::Static),
        2 => Ok(LogoMode::Breathing),
        v => Err(RazerError::InvalidValue {
            value: v,
            type_name: "LogoMode",
        }),
    }
}

/// Gets the current lid logo mode (Off, Static, or Breathing).
pub fn get_logo_mode(device: &Device) -> Result<LogoMode> {
    let power = get_logo_power(device)?;
    match power {
        true => get_logo_mode_internal(device),
        false => Ok(LogoMode::Off),
    }
}

/// Sets the lid logo mode (Off, Static, or Breathing).
pub fn set_logo_mode(device: &Device, mode: LogoMode) -> Result<()> {
    debug!("Setting logo mode to {:?}", mode);
    if mode != LogoMode::Off {
        set_logo_mode_internal(device, mode)?;
    }
    set_logo_power(device, mode)?;
    Ok(())
}

/// Gets the primary mode of the function/multimedia key row (`0x0286`).
pub fn get_fn_key_mode(device: &Device) -> Result<FnKeyMode> {
    let response = device.send(Packet::new(cmd::GET_FN_KEY_MODE, &[0x00, 0x00]))?;
    let args = response.get_args();
    if args.len() < 2 {
        return Err(RazerError::InvalidDataSize {
            expected: 2,
            actual: args.len(),
        });
    }
    args[1].try_into()
}

/// Sets the primary mode of the function/multimedia key row (`0x0206`).
///
/// Also ensures the EC is in Normal device mode (`0x0004` = `0x00`) rather than Synapse
/// Driver mode (`0x03`) so the configured Fn/media key behavior takes effect immediately.
pub fn set_fn_key_mode(device: &Device, mode: FnKeyMode) -> Result<()> {
    if let Err(e) = ensure_normal_device_mode(device) {
        debug!(
            "Could not ensure Normal device mode before setting Fn key row (ignored): {}",
            e
        );
    }
    debug!("Setting Fn key row mode to {:?}", mode);
    send_command(device, cmd::SET_FN_KEY_MODE, &[0x00, mode as u8]).map(|_| ())
}

/// Gets the current keyboard backlight brightness (0-255).
pub fn get_keyboard_brightness(device: &Device) -> Result<u8> {
    let response = device.send(Packet::new(cmd::GET_KBD_BRIGHTNESS, &[1, 5, 0]))?;
    let args = response.get_args();
    require_len(args, 3)?;
    if args[1] != 5 {
        return Err(RazerError::ResponseMismatch);
    }
    Ok(args[2])
}

/// Sets the keyboard backlight brightness (0-255).
pub fn set_keyboard_brightness(device: &Device, brightness: u8) -> Result<()> {
    debug!("Setting keyboard brightness to {}", brightness);
    let args = &[1, 5, brightness];
    let response = device.send(Packet::new(cmd::SET_KBD_BRIGHTNESS, args))?;
    if !response.get_args().starts_with(args) {
        return Err(RazerError::ResponseMismatch);
    }
    Ok(())
}

/// Number of keyboard LED matrix rows on Razer Blade laptops.
pub const KBD_MATRIX_ROWS: u8 = 6;
/// Number of keyboard LED matrix columns on Razer Blade laptops.
pub const KBD_MATRIX_COLS: u8 = 16;

fn build_matrix_row_args(row: u8, start_col: u8, colors: &[Rgb]) -> Result<Vec<u8>> {
    if colors.is_empty() || (start_col as usize + colors.len()) > KBD_MATRIX_COLS as usize {
        return Err(RazerError::PreconditionFailed(format!(
            "Invalid column range: start_col={}, len={} (max {})",
            start_col,
            colors.len(),
            KBD_MATRIX_COLS
        )));
    }
    let end_col = start_col + (colors.len() as u8) - 1;
    let mut args = Vec::with_capacity(4 + colors.len() * 3);
    args.push(0xff);
    args.push(row);
    args.push(start_col);
    args.push(end_col);
    for c in colors {
        args.push(c.r);
        args.push(c.g);
        args.push(c.b);
    }
    Ok(args)
}

/// Writes a single row of per-key RGB values to the keyboard LED matrix (`0x030b`).
///
/// Call [`commit_keyboard_frame`] after writing all rows to display the frame.
pub fn set_keyboard_matrix_row(
    device: &Device,
    row: u8,
    start_col: u8,
    colors: &[Rgb],
) -> Result<()> {
    let args = build_matrix_row_args(row, start_col, colors)?;
    device.send(Packet::new(cmd::SET_MATRIX_ROW, &args))?;
    Ok(())
}

/// Commits the buffered custom per-key RGB frame to the keyboard (`0x030a`).
pub fn commit_keyboard_frame(device: &Device) -> Result<()> {
    device.send(Packet::new(cmd::SET_MATRIX_EFFECT, &[0x05, 0x00]))?;
    Ok(())
}

/// Sets a solid static RGB color across all keys on the keyboard using custom per-key frames.
pub fn set_keyboard_color(device: &Device, color: Rgb) -> Result<()> {
    debug!("Setting keyboard RGB color to {}", color);
    let row_colors = [color; KBD_MATRIX_COLS as usize];
    for row in 0..KBD_MATRIX_ROWS {
        set_keyboard_matrix_row(device, row, 0, &row_colors)?;
    }
    commit_keyboard_frame(device)
}

/// Builds the argument payload for standard matrix effect command `0x030a`.
pub(crate) fn build_standard_effect_args(effect: KeyboardEffect) -> Vec<u8> {
    match effect {
        KeyboardEffect::Static { color } => vec![0x06, color.r, color.g, color.b],
        KeyboardEffect::Breathing {
            color,
            color2: None,
        } => vec![0x03, 0x01, color.r, color.g, color.b],
        KeyboardEffect::Breathing {
            color,
            color2: Some(c2),
        } => vec![0x03, 0x02, color.r, color.g, color.b, c2.r, c2.g, c2.b],
        KeyboardEffect::Spectrum => vec![0x04],
        KeyboardEffect::Wave { direction } => vec![0x01, direction as u8],
        KeyboardEffect::Reactive { color, speed } => {
            vec![0x02, speed.clamp(1, 3), color.r, color.g, color.b]
        }
        KeyboardEffect::Starlight {
            color,
            color2: None,
            speed,
        } => vec![0x19, 0x01, speed.clamp(1, 3), color.r, color.g, color.b],
        KeyboardEffect::Starlight {
            color,
            color2: Some(c2),
            speed,
        } => vec![
            0x19,
            0x02,
            speed.clamp(1, 3),
            color.r,
            color.g,
            color.b,
            c2.r,
            c2.g,
            c2.b,
        ],
    }
}

/// Builds the argument payload for extended matrix effect command `0x0f02`.
///
/// `storage` is `0x00` (`NOSTORE`, volatile — used during probing) or `0x01` (`VARSTORE`,
/// persisted to onboard EC memory). `led_id` is `0x05` (`BACKLIGHT_LED`).
pub(crate) fn build_extended_effect_args(storage: u8, effect: KeyboardEffect) -> Vec<u8> {
    const BACKLIGHT_LED: u8 = 0x05;
    match effect {
        KeyboardEffect::Static { color } => {
            vec![
                storage,
                BACKLIGHT_LED,
                0x01,
                0x00,
                0x00,
                0x01,
                color.r,
                color.g,
                color.b,
            ]
        }
        KeyboardEffect::Breathing {
            color,
            color2: None,
        } => {
            vec![
                storage,
                BACKLIGHT_LED,
                0x02,
                0x01,
                0x00,
                0x01,
                color.r,
                color.g,
                color.b,
            ]
        }
        KeyboardEffect::Breathing {
            color,
            color2: Some(c2),
        } => {
            vec![
                storage,
                BACKLIGHT_LED,
                0x02,
                0x02,
                0x00,
                0x02,
                color.r,
                color.g,
                color.b,
                c2.r,
                c2.g,
                c2.b,
            ]
        }
        KeyboardEffect::Spectrum => vec![storage, BACKLIGHT_LED, 0x03, 0x00, 0x00, 0x00],
        KeyboardEffect::Wave { direction } => {
            vec![storage, BACKLIGHT_LED, 0x04, direction as u8, 0x28, 0x00]
        }
        KeyboardEffect::Reactive { color, speed } => {
            vec![
                storage,
                BACKLIGHT_LED,
                0x05,
                0x00,
                speed.clamp(1, 4),
                0x01,
                color.r,
                color.g,
                color.b,
            ]
        }
        KeyboardEffect::Starlight {
            color,
            color2: None,
            speed,
        } => {
            vec![
                storage,
                BACKLIGHT_LED,
                0x07,
                0x00,
                speed.clamp(1, 3),
                0x01,
                color.r,
                color.g,
                color.b,
            ]
        }
        KeyboardEffect::Starlight {
            color,
            color2: Some(c2),
            speed,
        } => {
            vec![
                storage,
                BACKLIGHT_LED,
                0x07,
                0x00,
                speed.clamp(1, 3),
                0x02,
                color.r,
                color.g,
                color.b,
                c2.r,
                c2.g,
                c2.b,
            ]
        }
    }
}

fn send_keyboard_effect_internal(
    device: &Device,
    protocol: MatrixProtocol,
    effect: KeyboardEffect,
    persist_extended: bool,
) -> Result<()> {
    match protocol {
        MatrixProtocol::Standard => {
            let args = build_standard_effect_args(effect);
            device.send(Packet::new(cmd::SET_MATRIX_EFFECT, &args))?;
            Ok(())
        }
        MatrixProtocol::Extended => {
            let storage = if persist_extended { 0x01 } else { 0x00 };
            let args = build_extended_effect_args(storage, effect);
            device.send(Packet::new(cmd::SET_EXTENDED_MATRIX_EFFECT, &args))?;
            Ok(())
        }
        MatrixProtocol::CustomFrame => match effect {
            KeyboardEffect::Static { color } => set_keyboard_color(device, color),
            _ => Err(RazerError::CommandNotSupported),
        },
    }
}

/// Applies a hardware keyboard lighting effect using the specified [`MatrixProtocol`].
pub fn set_keyboard_effect(
    device: &Device,
    protocol: MatrixProtocol,
    effect: KeyboardEffect,
) -> Result<()> {
    debug!(
        "Setting keyboard effect {:?} via {:?} protocol",
        effect, protocol
    );
    send_keyboard_effect_internal(device, protocol, effect, true)
}

/// Performs a flicker-free probe of supported hardware keyboard lighting effects.
///
/// Temporarily sets keyboard backlight brightness to `0` while testing candidate effects
/// across `Standard` (`0x030a`), `Extended` (`0x0f02`, volatile `NOSTORE`), and `CustomFrame`
/// (`0x030b` + `0x030a [0x05, 0x00]`), then applies `restore_effect` (or a default visible
/// static color if `None`) before restoring the original brightness.
///
/// Distinguishes transient `DeviceBusy` / transport errors from `CommandNotSupported`:
/// retries busy responses once and returns `None` on unrecoverable transport errors so
/// callers never poison `hardware_cache.toml` with a truncated effect list.
pub fn probe_keyboard_effects(
    device: &Device,
    restore_effect: Option<KeyboardEffect>,
) -> Option<(MatrixProtocol, Vec<KeyboardEffectKind>)> {
    let saved_brightness = get_keyboard_brightness(device).ok();
    let dimmed_for_probe = saved_brightness.is_some_and(|b| b > 0);
    if dimmed_for_probe {
        let _ = set_keyboard_brightness(device, 0);
    }

    let probe_color = Rgb::new(0, 0, 0);
    let probe_protocol =
        |proto: MatrixProtocol| -> std::result::Result<Vec<KeyboardEffectKind>, ()> {
            let mut supported = Vec::new();
            for kind in KeyboardEffectKind::ALL {
                let eff = KeyboardEffect::from_kind_and_color(kind, probe_color);
                let mut attempt = send_keyboard_effect_internal(device, proto, eff, false);
                if matches!(attempt, Err(RazerError::DeviceBusy)) {
                    std::thread::sleep(std::time::Duration::from_millis(15));
                    attempt = send_keyboard_effect_internal(device, proto, eff, false);
                }
                match attempt {
                    Ok(()) => supported.push(kind),
                    Err(RazerError::CommandNotSupported | RazerError::CommandFailed) => {}
                    Err(e) => {
                        debug!(
                            "Aborting {:?} keyboard effect probe on transient error for {:?}: {}",
                            proto, kind, e
                        );
                        return Err(());
                    }
                }
            }
            Ok(supported)
        };

    let mut result = None;
    let standard = probe_protocol(MatrixProtocol::Standard);
    match standard {
        Ok(std_effects) if std_effects.len() >= 2 => {
            result = Some((MatrixProtocol::Standard, std_effects));
        }
        Ok(std_effects) => {
            // Standard returned 0 or 1 effect — also check Extended (0x0f02) and pick the richer one
            match probe_protocol(MatrixProtocol::Extended) {
                Ok(ext_effects) if ext_effects.len() > std_effects.len() => {
                    result = Some((MatrixProtocol::Extended, ext_effects));
                }
                Ok(_) if !std_effects.is_empty() => {
                    result = Some((MatrixProtocol::Standard, std_effects));
                }
                Ok(_) => {
                    if set_keyboard_color(device, probe_color).is_ok() {
                        result = Some((
                            MatrixProtocol::CustomFrame,
                            vec![KeyboardEffectKind::Static],
                        ));
                    }
                }
                Err(()) => {
                    // Transient error during extended probe — do not cache partial result
                    result = None;
                }
            }
        }
        Err(()) => {
            result = None;
        }
    }

    if let Some((proto, ref effects)) = result {
        // Avoid leaving the keyboard stuck on black (0,0,0) after probing
        let to_restore = restore_effect
            .filter(|e| effects.contains(&e.kind()))
            .or_else(|| {
                effects
                    .first()
                    .map(|&kind| KeyboardEffect::from_kind_and_color(kind, Rgb::RAZER_GREEN))
            });
        if let Some(eff) = to_restore {
            let _ = send_keyboard_effect_internal(device, proto, eff, restore_effect.is_some());
        }
    }

    if let Some(b) = saved_brightness {
        if dimmed_for_probe {
            for attempt in 0..3 {
                if set_keyboard_brightness(device, b).is_ok() {
                    break;
                }
                if attempt < 2 {
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
            }
        }
    }

    result
}

/// Gets whether lights stay on when the laptop is closed/sleeping.
pub fn get_lights_always_on(device: &Device) -> Result<LightsAlwaysOn> {
    let response = device.send(Packet::new(cmd::GET_LIGHTS_ALWAYS_ON, &[0, 0]))?;
    let args = response.get_args();
    require_len(args, 1)?;
    args[0].try_into()
}

/// Sets whether lights stay on when the laptop is closed/sleeping (`0x0004` / Razer `SET_DEVICE_MODE`).
///
/// Note: `0x03` (`Enable`) places the Razer EC into Driver/Synapse mode (which suppresses
/// hardware `Fn` hotkeys unless Synapse is running); `0x00` (`Disable`) is Normal mode.
pub fn set_lights_always_on(device: &Device, lights_always_on: LightsAlwaysOn) -> Result<()> {
    let args = &[lights_always_on as u8, 0];
    let response = device.send(Packet::new(cmd::SET_LIGHTS_ALWAYS_ON, args))?;
    if !response.get_args().starts_with(args) {
        return Err(RazerError::ResponseMismatch);
    }
    Ok(())
}

/// Ensures the Razer EC is in Normal device mode (`0x0004` = `0x00`) rather than Synapse
/// Driver mode (`0x03`), so hardware `Fn` combos (volume, screen/keyboard brightness) work
/// natively without Razer Synapse running.
///
/// Returns `Ok(true)` if the device was in Driver mode and switched back to Normal mode,
/// or `Ok(false)` if it was already in Normal mode.
pub fn ensure_normal_device_mode(device: &Device) -> Result<bool> {
    if get_lights_always_on(device)? == LightsAlwaysOn::Enable {
        debug!("Razer EC is in Driver mode (0x03); switching to Normal mode (0x00)");
        set_lights_always_on(device, LightsAlwaysOn::Disable)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Gets the full charger status (`0x078c`): connected power source (byte 0) and
/// the laptop's recommended charger wattage tier (byte 1, if reported by the EC).
pub fn get_charger_info(device: &Device) -> Result<ChargerInfo> {
    let response = device.send(Packet::new(cmd::GET_POWER_SOURCE, &[0x00, 0x00]))?;
    ChargerInfo::try_from(response.get_args())
}

/// Gets the current power source / charger wattage tier (`0x078c`, byte 0).
pub fn get_power_source(device: &Device) -> Result<PowerSource> {
    get_charger_info(device).map(|info| info.source)
}

/// Gets the battery charge limit configuration (enabled state and percentage 50–80%).
pub fn get_battery_charge_limit(device: &Device) -> Result<BatteryChargeLimit> {
    let response = device.send(Packet::new(cmd::GET_BATTERY_CARE, &[0]))?;
    let byte = response
        .get_args()
        .first()
        .copied()
        .ok_or(RazerError::InvalidDataSize {
            expected: 1,
            actual: 0,
        })?;
    byte.try_into()
}

/// Sets the battery charge limit configuration and clears any active one-time charge override.
pub fn set_battery_charge_limit(device: &Device, config: BatteryChargeLimit) -> Result<()> {
    debug!("Setting battery charge limit to {:?}", config);
    let args = &[config.to_byte()];
    let response = device.send(Packet::new(cmd::SET_BATTERY_CARE, args))?;
    if !response.get_args().starts_with(args) {
        return Err(RazerError::ResponseMismatch);
    }
    // Match Synapse behavior: clear one-time charge bit only if currently set,
    // avoiding unnecessary 0x070f writes on models without one-time charge support.
    if let Ok(OneTimeCharge::Enable) = get_one_time_charge(device) {
        let _ = set_one_time_charge(device, OneTimeCharge::Disable);
    }
    Ok(())
}

/// Gets the battery care mode (limits charging to extend battery life).
pub fn get_battery_care(device: &Device) -> Result<BatteryCare> {
    let limit = get_battery_charge_limit(device)?;
    Ok(if limit.enabled {
        BatteryCare::Enable
    } else {
        BatteryCare::Disable
    })
}

/// Sets the battery care mode (limits charging to 80% to extend battery life).
pub fn set_battery_care(device: &Device, mode: BatteryCare) -> Result<()> {
    let config = match mode {
        BatteryCare::Enable => BatteryChargeLimit {
            enabled: true,
            limit: BatteryChargeLimit::DEFAULT_LIMIT,
        },
        BatteryCare::Disable => BatteryChargeLimit::disabled(),
    };
    set_battery_charge_limit(device, config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_require_len() {
        assert!(require_len(&[1, 2, 3], 3).is_ok());
        assert!(require_len(&[1, 2, 3], 2).is_ok());
        assert!(matches!(
            require_len(&[1], 3),
            Err(RazerError::InvalidDataSize {
                expected: 3,
                actual: 1
            })
        ));
    }

    #[test]
    fn test_validate_fan_rpm() {
        assert!(validate_fan_rpm(1900, (1900, 5700)).is_ok());
        assert!(validate_fan_rpm(3800, (1900, 5700)).is_ok());
        assert!(validate_fan_rpm(5700, (1900, 5700)).is_ok());
        assert!(validate_fan_rpm(1800, (1900, 5700)).is_err());
        assert!(validate_fan_rpm(5800, (1900, 5700)).is_err());
        assert!(validate_fan_rpm(5100, (2000, 5000)).is_err());
    }

    #[test]
    fn test_update_flag_bit_preserves_other_bits() {
        // Set one-time charge (0x04) while max fan (0x02) is already set
        assert_eq!(update_flag_bit(0x02, 0x04, true), 0x06);
        // Clear max fan (0x02) while preserving one-time charge (0x04)
        assert_eq!(update_flag_bit(0x06, 0x02, false), 0x04);
        // Clear one-time charge (0x04)
        assert_eq!(update_flag_bit(0x04, 0x04, false), 0x00);
    }

    #[test]
    fn test_build_matrix_row_args_full_row() {
        let colors = [Rgb::new(0x40, 0x20, 0x10); KBD_MATRIX_COLS as usize];
        let args = build_matrix_row_args(2, 0, &colors).unwrap();
        assert_eq!(args.len(), 52);
        assert_eq!(&args[0..4], &[0xff, 0x02, 0x00, 0x0f]);
        assert_eq!(&args[4..7], &[0x40, 0x20, 0x10]);
        assert_eq!(&args[49..52], &[0x40, 0x20, 0x10]);
    }

    #[test]
    fn test_build_matrix_row_args_bounds() {
        assert!(build_matrix_row_args(0, 0, &[]).is_err());
        let too_many = [Rgb::new(0, 0, 0); 17];
        assert!(build_matrix_row_args(0, 0, &too_many).is_err());
        assert!(build_matrix_row_args(0, 15, &[Rgb::new(1, 2, 3), Rgb::new(4, 5, 6)]).is_err());
        // Single LED at last column is valid
        let single = build_matrix_row_args(5, 15, &[Rgb::new(1, 2, 3)]).unwrap();
        assert_eq!(single, vec![0xff, 5, 15, 15, 1, 2, 3]);
    }

    #[test]
    fn test_build_standard_effect_args() {
        let c1 = Rgb::new(0x10, 0x20, 0x30);
        let c2 = Rgb::new(0x40, 0x50, 0x60);
        assert_eq!(
            build_standard_effect_args(KeyboardEffect::Static { color: c1 }),
            vec![0x06, 0x10, 0x20, 0x30]
        );
        assert_eq!(
            build_standard_effect_args(KeyboardEffect::Breathing {
                color: c1,
                color2: None
            }),
            vec![0x03, 0x01, 0x10, 0x20, 0x30]
        );
        assert_eq!(
            build_standard_effect_args(KeyboardEffect::Breathing {
                color: c1,
                color2: Some(c2)
            }),
            vec![0x03, 0x02, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60]
        );
        assert_eq!(
            build_standard_effect_args(KeyboardEffect::Spectrum),
            vec![0x04]
        );
        assert_eq!(
            build_standard_effect_args(KeyboardEffect::Wave {
                direction: crate::types::WaveDirection::Left
            }),
            vec![0x01, 0x01]
        );
        assert_eq!(
            build_standard_effect_args(KeyboardEffect::Reactive {
                color: c1,
                speed: 9
            }),
            vec![0x02, 0x03, 0x10, 0x20, 0x30]
        );
        assert_eq!(
            build_standard_effect_args(KeyboardEffect::Starlight {
                color: c1,
                color2: None,
                speed: 0
            }),
            vec![0x19, 0x01, 0x01, 0x10, 0x20, 0x30]
        );
    }

    #[test]
    fn test_build_extended_effect_args() {
        let c1 = Rgb::new(0xaa, 0xbb, 0xcc);
        assert_eq!(
            build_extended_effect_args(0x01, KeyboardEffect::Static { color: c1 }),
            vec![0x01, 0x05, 0x01, 0x00, 0x00, 0x01, 0xaa, 0xbb, 0xcc]
        );
        assert_eq!(
            build_extended_effect_args(0x00, KeyboardEffect::Spectrum),
            vec![0x00, 0x05, 0x03, 0x00, 0x00, 0x00]
        );
        assert_eq!(
            build_extended_effect_args(
                0x01,
                KeyboardEffect::Wave {
                    direction: crate::types::WaveDirection::Right
                }
            ),
            vec![0x01, 0x05, 0x04, 0x02, 0x28, 0x00]
        );
        assert_eq!(
            build_extended_effect_args(
                0x01,
                KeyboardEffect::Reactive {
                    color: c1,
                    speed: 2
                }
            ),
            vec![0x01, 0x05, 0x05, 0x00, 0x02, 0x01, 0xaa, 0xbb, 0xcc]
        );
    }
}
