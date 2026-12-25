use crate::error::{RazerError, Result};
use std::sync::atomic::{AtomicU8, Ordering};

/// Monotonic non-zero transaction ID counter for USB HID packets (`1..=255`, skipping reserved `0x00`).
static NEXT_PACKET_ID: AtomicU8 = AtomicU8::new(1);

fn next_packet_id() -> u8 {
    loop {
        let id = NEXT_PACKET_ID.fetch_add(1, Ordering::Relaxed);
        if id != 0 {
            return id;
        }
    }
}

/// USB HID feature report packet for Razer device communication.
///
/// 90-byte structure following the openrazer protocol. Commands are sent as feature
/// reports and responses are read back in the same format.
///
/// # Protocol
/// - Bytes 0-1: Status and transaction ID
/// - Bytes 2-7: Protocol metadata (remaining packets, type, size, command)
/// - Bytes 8-87: Command arguments (80 bytes)
/// - Byte 88: CRC (XOR of bytes 2-87)
/// - Byte 89: Reserved
///
/// See `data/README.md` for reverse engineering details.
#[repr(C)]
#[derive(Debug)]
pub struct Packet {
    status: u8,
    id: u8,
    remaining_packets: u16,
    protocol_type: u8,
    data_size: u8,
    command_class: u8,
    command_id: u8,
    args: [u8; 80],
    crc: u8,
    reserved: u8,
}

/// Status codes for USB HID command packets (per openrazer protocol).
enum CommandStatus {
    /// Initial status for outgoing packets (not yet processed)
    New = 0x00,
    /// Device is busy processing the command
    Busy = 0x01,
    /// Command completed successfully
    Successful = 0x02,
    /// Command failed (generic failure)
    Failure = 0x03,
    /// Command timed out (no response from device)
    Timeout = 0x04,
    /// Command not supported by this device
    NotSupported = 0x05,
}

impl Packet {
    /// Creates a new packet with the given command and arguments.
    ///
    /// The command is a 16-bit value where the high byte is the command class
    /// and the low byte is the command ID (e.g., 0x0d02 for SET_PERF_MODE).
    pub fn new(command: u16, args: &[u8]) -> Packet {
        let mut args_buffer = [0x00; 80];
        args_buffer[..args.len()].copy_from_slice(args);

        let mut packet = Packet {
            status: CommandStatus::New as u8,
            id: next_packet_id(),
            remaining_packets: 0x0000,
            protocol_type: 0x00,
            data_size: args.len() as u8,
            command_class: (command >> 8) as u8,
            command_id: (command & 0xff) as u8,
            args: args_buffer,
            crc: 0x00,
            reserved: 0x00,
        };
        packet.crc = packet.calculate_crc();
        packet
    }

    /// Calculate CRC by XORing bytes 2-87 of the packet (per openrazer protocol).
    fn calculate_crc(&self) -> u8 {
        let mut crc: u8 = 0;
        // XOR remaining_packets (2 bytes, little-endian)
        crc ^= (self.remaining_packets & 0xff) as u8;
        crc ^= (self.remaining_packets >> 8) as u8;
        // XOR protocol_type, data_size, command_class, command_id
        crc ^= self.protocol_type;
        crc ^= self.data_size;
        crc ^= self.command_class;
        crc ^= self.command_id;
        // XOR all 80 args bytes
        for byte in &self.args {
            crc ^= byte;
        }
        crc
    }

    /// Returns the valid argument bytes (up to data_size, clamped to 80 bytes).
    pub fn get_args(&self) -> &[u8] {
        &self.args[..(self.data_size as usize).min(self.args.len())]
    }

    /// Validates that this response packet matches the original report.
    ///
    /// Checks command class, command ID, transaction ID, and status code.
    pub fn ensure_matches_report(self, report: &Packet) -> Result<Self> {
        if (report.command_class, report.command_id, report.id)
            != (self.command_class, self.command_id, self.id)
        {
            return Err(RazerError::ResponseMismatch);
        }

        if self.remaining_packets != report.remaining_packets
            && (self.command_class, self.command_id) != (0x07, 0x92) /* 0x0792 (bho) has special handling */
            && (self.command_class, self.command_id) != (0x07, 0x8f) /* 0x078f flags register has special handling */
            && (self.command_class, self.command_id) != (0x07, 0x8c) /* 0x078c power source query returns rem=0x0002 */
            && (self.command_class, self.command_id) != (0x0d, 0x83)
        /* 0x0d83 fan RPM limits query returns rem=0x000c */
        {
            return Err(RazerError::ResponseMismatch);
        }

        match self.status {
            s if s == CommandStatus::Successful as u8 => {}
            s if s == CommandStatus::NotSupported as u8 => {
                return Err(RazerError::CommandNotSupported);
            }
            s if s == CommandStatus::Busy as u8 => {
                return Err(RazerError::DeviceBusy);
            }
            s if s == CommandStatus::Failure as u8 => {
                return Err(RazerError::CommandFailed);
            }
            s if s == CommandStatus::Timeout as u8 => {
                return Err(RazerError::CommandTimeout);
            }
            s => {
                return Err(RazerError::UnknownStatus(s));
            }
        }

        Ok(self)
    }
}

impl From<&Packet> for Vec<u8> {
    fn from(packet: &Packet) -> Vec<u8> {
        let mut buf = Vec::with_capacity(90);
        buf.push(packet.status);
        buf.push(packet.id);
        buf.extend_from_slice(&packet.remaining_packets.to_le_bytes());
        buf.push(packet.protocol_type);
        buf.push(packet.data_size);
        buf.push(packet.command_class);
        buf.push(packet.command_id);
        buf.extend_from_slice(&packet.args);
        buf.push(packet.crc);
        buf.push(packet.reserved);
        buf
    }
}

impl TryFrom<&[u8]> for Packet {
    type Error = RazerError;

    fn try_from(data: &[u8]) -> std::result::Result<Self, Self::Error> {
        if data.len() != std::mem::size_of::<Packet>() {
            return Err(RazerError::InvalidDataSize {
                expected: std::mem::size_of::<Packet>(),
                actual: data.len(),
            });
        }

        let data_size = data[5];
        if data_size as usize > 80 {
            return Err(RazerError::InvalidDataSize {
                expected: 80,
                actual: data_size as usize,
            });
        }
        let mut args = [0u8; 80];
        args.copy_from_slice(&data[8..88]);
        Ok(Packet {
            status: data[0],
            id: data[1],
            remaining_packets: u16::from_le_bytes([data[2], data[3]]),
            protocol_type: data[4],
            data_size,
            command_class: data[6],
            command_id: data[7],
            args,
            crc: data[88],
            reserved: data[89],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_packet_size() {
        assert_eq!(std::mem::size_of::<Packet>(), 90);
    }

    #[test]
    fn test_packet_new_sets_command() {
        let packet = Packet::new(0x0d02, &[0x01, 0x02]);
        assert_eq!(packet.command_class, 0x0d);
        assert_eq!(packet.command_id, 0x02);
        assert_eq!(packet.data_size, 2);
    }

    #[test]
    fn test_packet_get_args_returns_valid_slice() {
        let packet = Packet::new(0x0d02, &[0x01, 0x02, 0x03]);
        let args = packet.get_args();
        assert_eq!(args.len(), 3);
        assert_eq!(args, &[0x01, 0x02, 0x03]);
    }

    #[test]
    fn test_packet_serialization_roundtrip() {
        let original = Packet::new(0x0d02, &[0x01, 0x02, 0x03, 0x04]);
        let bytes: Vec<u8> = (&original).into();
        assert_eq!(bytes.len(), 90);

        let restored = Packet::try_from(bytes.as_slice()).unwrap();
        assert_eq!(restored.command_class, original.command_class);
        assert_eq!(restored.command_id, original.command_id);
        assert_eq!(restored.data_size, original.data_size);
        assert_eq!(restored.get_args(), original.get_args());

        // Corrupted data_size > 80 must fail cleanly instead of panicking in get_args()
        let mut bad = bytes.clone();
        bad[5] = 0xff;
        assert!(Packet::try_from(bad.as_slice()).is_err());

        // Transaction IDs must never be 0x00 across a full 256-packet wraparound
        for _ in 0..260 {
            assert_ne!(next_packet_id(), 0);
        }
    }

    #[test]
    fn test_packet_crc_calculation() {
        let packet = Packet::new(0x0d02, &[0x01, 0x02]);
        // CRC should be non-zero for non-trivial packets
        assert_ne!(packet.crc, 0);
    }

    #[test]
    fn test_packet_try_from_invalid_size() {
        let short_data = vec![0u8; 50];
        assert!(Packet::try_from(short_data.as_slice()).is_err());
    }

    #[test]
    fn test_ensure_matches_report_allows_078c_remaining_packets() {
        let report = Packet::new(0x078c, &[0x00, 0x00]);
        let mut response = Packet::new(0x078c, &[0x04, 0x0c]);
        response.id = report.id;
        response.status = CommandStatus::Successful as u8;
        response.remaining_packets = 0x0200; // big-endian 0x0002 on wire
        let matched = response.ensure_matches_report(&report).unwrap();
        assert_eq!(matched.get_args(), &[0x04, 0x0c]);
    }

    #[test]
    fn test_ensure_matches_report_allows_0d83_remaining_packets() {
        let report = Packet::new(0x0d83, &[0x00; 12]);
        let mut response = Packet::new(
            0x0d83,
            &[0, 0, 0, 0, 0, 0, 0x17, 0x17, 0x2a, 0x39, 0x39, 0x39],
        );
        response.id = report.id;
        response.status = CommandStatus::Successful as u8;
        response.remaining_packets = 0x0c00; // big-endian 0x000c on wire
        let matched = response.ensure_matches_report(&report).unwrap();
        assert_eq!(matched.get_args()[6], 0x17);
        assert_eq!(matched.get_args()[9], 0x39);
    }
}
