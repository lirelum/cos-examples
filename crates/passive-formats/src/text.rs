//! Pure UTF-8 line inspection for immutable passive text files.

use core::str;

use cos_sdk::IpcError;

/// Validates that `data` is well-formed UTF-8.
pub fn validate_utf8(data: &[u8]) -> Result<&str, IpcError> {
    str::from_utf8(data).map_err(|_| IpcError::InvalidArg)
}

/// Returns the number of lines in a valid UTF-8 slice.
///
/// Empty input has 0 lines. Lines are separated by `\n`, and a single trailing
/// `\n` terminates the final line without creating an extra empty line.
pub fn line_count(data: &[u8]) -> Result<u32, IpcError> {
    let text = validate_utf8(data)?;
    if text.is_empty() {
        return Ok(0);
    }
    let count = text.split_inclusive('\n').count();
    u32::try_from(count).map_err(|_| IpcError::InvalidArg)
}

/// Copies line `index` (0-based, without trailing `\n` or `\r\n`) into `out`.
pub fn read_line(data: &[u8], index: u32, out: &mut [u8]) -> Result<u32, IpcError> {
    let text = validate_utf8(data)?;
    if text.is_empty() {
        return Err(IpcError::NotFound);
    }
    let raw = text
        .split_inclusive('\n')
        .nth(index as usize)
        .ok_or(IpcError::NotFound)?;
    let line = raw
        .strip_suffix('\n')
        .unwrap_or(raw)
        .strip_suffix('\r')
        .unwrap_or_else(|| raw.strip_suffix('\n').unwrap_or(raw));
    let bytes = line.as_bytes();
    if bytes.len() > out.len() {
        return Err(IpcError::BufferTooSmall);
    }
    out[..bytes.len()].copy_from_slice(bytes);
    Ok(bytes.len() as u32)
}
