//! Pure BMP header dimension parser (`BITMAPCOREHEADER` and `BITMAPINFOHEADER`).

use cos_sdk::IpcError;
use cos_std::passive::Dimensions;

/// Validates a BMP header and returns its pixel dimensions.
pub fn parse_dimensions(data: &[u8]) -> Result<Dimensions, IpcError> {
    if data.len() < 26 || &data[0..2] != b"BM" {
        return Err(IpcError::InvalidArg);
    }
    let file_size = u32::from_le_bytes([data[2], data[3], data[4], data[5]]) as usize;
    let pixel_offset = u32::from_le_bytes([data[10], data[11], data[12], data[13]]) as usize;
    let dib_size = u32::from_le_bytes([data[14], data[15], data[16], data[17]]) as usize;

    if file_size != 0 && file_size > data.len() {
        return Err(IpcError::InvalidArg);
    }
    let header_end = 14usize
        .checked_add(dib_size)
        .ok_or(IpcError::InvalidArg)?;
    if header_end > pixel_offset || pixel_offset > data.len() {
        return Err(IpcError::InvalidArg);
    }

    if dib_size == 12 {
        // BITMAPCOREHEADER (12 bytes): u16 width, u16 height.
        let width = u16::from_le_bytes([data[18], data[19]]) as u32;
        let height = u16::from_le_bytes([data[20], data[21]]) as u32;
        if width == 0 || height == 0 {
            return Err(IpcError::InvalidArg);
        }
        Ok(Dimensions { width, height })
    } else if dib_size >= 40 {
        // BITMAPINFOHEADER (40+ bytes): signed i32 width > 0, i32 height != 0.
        let width = i32::from_le_bytes([data[18], data[19], data[20], data[21]]);
        let height = i32::from_le_bytes([data[22], data[23], data[24], data[25]]);
        if width <= 0 || height == 0 {
            return Err(IpcError::InvalidArg);
        }
        Ok(Dimensions {
            width: width as u32,
            height: height.unsigned_abs(),
        })
    } else {
        Err(IpcError::InvalidArg)
    }
}
