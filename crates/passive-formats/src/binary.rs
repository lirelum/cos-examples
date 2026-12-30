//! Pure byte-range reading and FNV-1a checksumming for immutable binary files.

use cos_sdk::IpcError;

pub const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

/// Copies up to `out.len()` bytes starting at `offset`. Returns `0` when
/// `offset` is at or past EOF.
pub fn read_range(data: &[u8], offset: u64, out: &mut [u8]) -> Result<u32, IpcError> {
    let start = match usize::try_from(offset) {
        Ok(i) if i < data.len() => i,
        _ => return Ok(0),
    };
    let n = (data.len() - start).min(out.len());
    out[..n].copy_from_slice(&data[start..start + n]);
    Ok(n as u32)
}

/// Computes the 64-bit FNV-1a checksum of `data`.
pub fn checksum(data: &[u8]) -> u64 {
    let mut h = FNV1A_OFFSET_BASIS;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(FNV1A_PRIME);
    }
    h
}
