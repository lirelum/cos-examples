//! Pure PNG IHDR dimension parser with IEEE 802.3 CRC-32 verification.

use cos_sdk::IpcError;
use cos_std::passive::Dimensions;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const IHDR_LEN: u32 = 13;
const MAX_PNG_DIM: u32 = 0x7FFF_FFFF;

/// Computes the IEEE 802.3 CRC-32 checksum used by PNG chunks.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Validates the PNG signature, IHDR length/type/fields, and CRC-32, then
/// returns the image pixel dimensions.
pub fn parse_dimensions(data: &[u8]) -> Result<Dimensions, IpcError> {
    if data.len() < 33 || data[0..8] != PNG_SIGNATURE {
        return Err(IpcError::InvalidArg);
    }
    let chunk_len = u32::from_be_bytes([data[8], data[9], data[10], data[11]]);
    if chunk_len != IHDR_LEN || &data[12..16] != b"IHDR" {
        return Err(IpcError::InvalidArg);
    }
    let expected_crc = u32::from_be_bytes([data[29], data[30], data[31], data[32]]);
    if crc32(&data[12..29]) != expected_crc {
        return Err(IpcError::InvalidArg);
    }

    let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
    let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    if width == 0 || height == 0 || width > MAX_PNG_DIM || height > MAX_PNG_DIM {
        return Err(IpcError::InvalidArg);
    }

    let bit_depth = data[24];
    let color_type = data[25];
    let compression = data[26];
    let filter = data[27];
    let interlace = data[28];

    if !matches!(bit_depth, 1 | 2 | 4 | 8 | 16)
        || !matches!(color_type, 0 | 2 | 3 | 4 | 6)
        || compression != 0
        || filter != 0
        || interlace > 1
    {
        return Err(IpcError::InvalidArg);
    }

    Ok(Dimensions { width, height })
}
