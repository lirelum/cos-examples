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
    let count = text.split_terminator('\n').count();
    u32::try_from(count).map_err(|_| IpcError::InvalidArg)
}

/// Copies the zero-based line into `out`, stripping a trailing carriage return
/// even when the last line has no newline.
pub fn read_line(data: &[u8], index: u32, out: &mut [u8]) -> Result<u32, IpcError> {
    let text = validate_utf8(data)?;
    let raw = text
        .split_terminator('\n')
        .nth(index as usize)
        .ok_or(IpcError::NotFound)?;
    let line = raw.strip_suffix('\r').unwrap_or(raw);
    let bytes = line.as_bytes();
    if bytes.len() > out.len() {
        return Err(IpcError::BufferTooSmall);
    }
    out[..bytes.len()].copy_from_slice(bytes);
    Ok(bytes.len() as u32)
}
