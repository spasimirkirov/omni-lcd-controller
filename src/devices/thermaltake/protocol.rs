//! Pure packet construction. See `docs/research/thermaltake-lcd-protocol.md`.
//!
//! Safety: [`Command`] is a closed allow-list. Opcodes known to write flash
//! (`0x0A`, `0x0B`, `0x14`) or reset the device (`0xFF`) are deliberately
//! absent and must not be added.

/// Control report length, excluding the report ID byte Windows requires.
pub const CONTROL_LEN: usize = 440;
/// Frame report length, excluding the report ID byte.
pub const FRAME_LEN: usize = 1024;

const HEADER_LEN: usize = 4;
const PAYLOAD_LEN: usize = FRAME_LEN - HEADER_LEN;
const OP_FRAME: u8 = 0x08;
const FLAG_FIRST: u8 = 0x80;

/// Conservative limit: implementations disagree on whether the packet count
/// is 8 or 16 bits wide, so stay where both readings are identical.
pub const MAX_JPEG_LEN: usize = 255 * PAYLOAD_LEN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    QuerySerial,
    QueryFirmware,
    /// Status poll. On 233C the reply carries the coolant temperature.
    QueryStatus,
    /// Backlight level, 0..=100.
    Brightness(u8),
    /// Selects host-streamed pictures; part of the vendor start-up sequence.
    StreamMode,
}

impl Command {
    pub fn opcode(self) -> u8 {
        match self {
            Self::QuerySerial => 0x85,
            Self::QueryFirmware => 0x87,
            Self::QueryStatus => 0x82,
            Self::Brightness(_) => 0x12,
            Self::StreamMode => 0x1B,
        }
    }

    fn argument(self) -> u8 {
        match self {
            Self::Brightness(percent) => percent.min(100),
            Self::StreamMode => 0x08,
            _ => 0,
        }
    }
}

/// `[report id 0, opcode, 01, 00, 80, argument, 0...]`
pub fn control_report(command: Command) -> [u8; CONTROL_LEN + 1] {
    let mut report = [0u8; CONTROL_LEN + 1];
    report[1] = command.opcode();
    report[2] = 0x01;
    report[4] = FLAG_FIRST;
    report[5] = command.argument();
    report
}

pub fn packet_count(jpeg_len: usize) -> usize {
    jpeg_len.div_ceil(PAYLOAD_LEN)
}

/// Fills `report` with packet `index` of a frame:
/// `[report id 0, 08, n (LE16), flag, payload...]`, where `n` is the packet
/// count for the first packet and the packet index for the others.
pub fn frame_report(jpeg: &[u8], index: usize, report: &mut [u8; FRAME_LEN + 1]) {
    let start = index * PAYLOAD_LEN;
    let chunk = &jpeg[start..jpeg.len().min(start + PAYLOAD_LEN)];
    let (number, flag) = if index == 0 {
        (packet_count(jpeg.len()), FLAG_FIRST)
    } else {
        (index, 0)
    };
    let number = (number as u16).to_le_bytes();

    report.fill(0);
    report[1] = OP_FRAME;
    report[2] = number[0];
    report[3] = number[1];
    report[4] = flag;
    report[5..5 + chunk.len()].copy_from_slice(chunk);
}

/// Reply on the frame interface (`08 81 00 ...`).
#[derive(Debug, PartialEq, Eq)]
pub struct FrameAck;

impl FrameAck {
    pub fn parse(report: &[u8]) -> Option<Self> {
        report.starts_with(&[OP_FRAME, 0x81]).then_some(Self)
    }
}

/// Coolant temperature in °C from a [`Command::QueryStatus`] reply (233C only).
pub fn coolant_temperature(reply: &[u8]) -> Option<f32> {
    if reply.len() < 6 || reply[0] != 0x82 {
        return None;
    }
    let celsius = f32::from(u16::from_le_bytes([reply[4], reply[5]])) / 100.0;
    (1.0..100.0).contains(&celsius).then_some(celsius)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_packets_reassemble_to_the_jpeg() {
        for len in [1, 1019, 1020, 1021, 2040, 30_000, MAX_JPEG_LEN] {
            let jpeg: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let count = packet_count(len);
            let mut report = [0xAA; FRAME_LEN + 1];
            let mut joined = Vec::new();
            for index in 0..count {
                frame_report(&jpeg, index, &mut report);
                assert_eq!(report[0], 0);
                assert_eq!(report[1], 0x08);
                let expected = if index == 0 { count } else { index };
                assert_eq!(
                    usize::from(u16::from_le_bytes([report[2], report[3]])),
                    expected
                );
                assert_eq!(report[4], if index == 0 { 0x80 } else { 0 });
                joined.extend_from_slice(&report[5..]);
            }
            assert_eq!(&joined[..len], &jpeg[..]);
            assert!(joined[len..].iter().all(|b| *b == 0), "padding is zeroed");
        }
    }

    #[test]
    fn control_report_layout() {
        let report = control_report(Command::Brightness(250));
        assert_eq!(&report[..7], &[0, 0x12, 1, 0, 0x80, 100, 0]);
        assert_eq!(report.len(), 441);
    }

    #[test]
    fn no_command_uses_a_forbidden_opcode() {
        for command in [
            Command::QuerySerial,
            Command::QueryFirmware,
            Command::QueryStatus,
            Command::Brightness(0),
            Command::StreamMode,
        ] {
            assert!(![0x0A, 0x0B, 0x14, 0xFF].contains(&command.opcode()));
        }
    }

    #[test]
    fn parses_coolant_temperature() {
        assert_eq!(
            coolant_temperature(&[0x82, 1, 0, 0x80, 0xC6, 0x0A]),
            Some(27.58)
        );
        assert_eq!(coolant_temperature(&[0x82, 1, 0, 0x80, 0, 0]), None);
        assert_eq!(coolant_temperature(&[0x82, 1]), None);
    }
}
