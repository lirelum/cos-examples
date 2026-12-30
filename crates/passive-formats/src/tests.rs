use cos_sdk::IpcError;
use cos_std::passive::Dimensions;

use crate::{binary, bmp, png, text};

fn make_bmp_info(width: i32, height: i32) -> [u8; 54] {
    let mut b = [0u8; 54];
    b[0..2].copy_from_slice(b"BM");
    b[2..6].copy_from_slice(&(54u32).to_le_bytes());
    b[10..14].copy_from_slice(&(54u32).to_le_bytes());
    b[14..18].copy_from_slice(&(40u32).to_le_bytes());
    b[18..22].copy_from_slice(&width.to_le_bytes());
    b[22..26].copy_from_slice(&height.to_le_bytes());
    b
}

fn make_bmp_core(width: u16, height: u16) -> [u8; 26] {
    let mut b = [0u8; 26];
    b[0..2].copy_from_slice(b"BM");
    b[2..6].copy_from_slice(&(26u32).to_le_bytes());
    b[10..14].copy_from_slice(&(26u32).to_le_bytes());
    b[14..18].copy_from_slice(&(12u32).to_le_bytes());
    b[18..20].copy_from_slice(&width.to_le_bytes());
    b[20..22].copy_from_slice(&height.to_le_bytes());
    b
}

fn make_png(width: u32, height: u32) -> [u8; 33] {
    let mut b = [0u8; 33];
    b[0..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    b[8..12].copy_from_slice(&13u32.to_be_bytes());
    b[12..16].copy_from_slice(b"IHDR");
    b[16..20].copy_from_slice(&width.to_be_bytes());
    b[20..24].copy_from_slice(&height.to_be_bytes());
    b[24] = 8; // bit depth
    b[25] = 6; // RGBA
    let crc = png::crc32(&b[12..29]);
    b[29..33].copy_from_slice(&crc.to_be_bytes());
    b
}

#[test]
fn binary_range_and_checksum() {
    let mut out = [0u8; 8];
    assert_eq!(binary::read_range(b"", 0, &mut out), Ok(0));
    assert_eq!(binary::checksum(b""), binary::FNV1A_OFFSET_BASIS);

    let data = b"\x00\x01hello\x00world\xFF";
    assert_eq!(binary::read_range(data, 2, &mut out[..5]), Ok(5));
    assert_eq!(&out[..5], b"hello");
    assert_eq!(binary::read_range(data, data.len() as u64, &mut out), Ok(0));
    assert_eq!(binary::read_range(data, 999, &mut out), Ok(0));
    assert_ne!(binary::checksum(data), binary::FNV1A_OFFSET_BASIS);
}

#[test]
fn text_utf8_lines_crlf_and_errors() {
    let mut out = [0u8; 32];
    assert_eq!(text::line_count(b""), Ok(0));
    assert_eq!(text::read_line(b"", 0, &mut out), Err(IpcError::NotFound));

    let sample = b"first\r\nsecond\nthird\n";
    assert_eq!(text::line_count(sample), Ok(3));
    let n = text::read_line(sample, 0, &mut out).unwrap() as usize;
    assert_eq!(&out[..n], b"first");
    let n = text::read_line(sample, 1, &mut out).unwrap() as usize;
    assert_eq!(&out[..n], b"second");
    let n = text::read_line(sample, 2, &mut out).unwrap() as usize;
    assert_eq!(&out[..n], b"third");
    assert_eq!(text::read_line(sample, 3, &mut out), Err(IpcError::NotFound));
    assert_eq!(
        text::read_line(sample, 0, &mut out[..2]),
        Err(IpcError::BufferTooSmall)
    );

    // No trailing newline still counts final line.
    assert_eq!(text::line_count(b"only"), Ok(1));
    let n = text::read_line(b"only", 0, &mut out).unwrap() as usize;
    assert_eq!(&out[..n], b"only");

    // Invalid UTF-8 rejected.
    assert_eq!(text::line_count(b"bad\xFFutf8"), Err(IpcError::InvalidArg));
    assert_eq!(
        text::read_line(b"bad\xFFutf8", 0, &mut out),
        Err(IpcError::InvalidArg)
    );
}

#[test]
fn bmp_core_info_and_invalid_headers() {
    let info = make_bmp_info(320, 240);
    assert_eq!(
        bmp::parse_dimensions(&info),
        Ok(Dimensions {
            width: 320,
            height: 240
        })
    );

    // Top-down BMP encodes negative height.
    let top_down = make_bmp_info(128, -64);
    assert_eq!(
        bmp::parse_dimensions(&top_down),
        Ok(Dimensions {
            width: 128,
            height: 64
        })
    );

    let core = make_bmp_core(16, 32);
    assert_eq!(
        bmp::parse_dimensions(&core),
        Ok(Dimensions {
            width: 16,
            height: 32
        })
    );

    // Reject bad signature, zero width, and truncation.
    let mut bad_sig = info;
    bad_sig[0] = b'X';
    assert_eq!(bmp::parse_dimensions(&bad_sig), Err(IpcError::InvalidArg));
    assert_eq!(
        bmp::parse_dimensions(&make_bmp_info(0, 10)),
        Err(IpcError::InvalidArg)
    );
    assert_eq!(
        bmp::parse_dimensions(&info[..20]),
        Err(IpcError::InvalidArg)
    );
}

#[test]
fn png_ihdr_crc_and_invalid_inputs() {
    let valid = make_png(640, 480);
    assert_eq!(
        png::parse_dimensions(&valid),
        Ok(Dimensions {
            width: 640,
            height: 480
        })
    );

    // Flip CRC byte -> rejected.
    let mut bad_crc = valid;
    bad_crc[32] ^= 0x01;
    assert_eq!(png::parse_dimensions(&bad_crc), Err(IpcError::InvalidArg));

    // Flip signature byte -> rejected.
    let mut bad_sig = valid;
    bad_sig[0] = 0x00;
    assert_eq!(png::parse_dimensions(&bad_sig), Err(IpcError::InvalidArg));

    // Zero dimension -> rejected even with valid CRC.
    assert_eq!(
        png::parse_dimensions(&make_png(0, 480)),
        Err(IpcError::InvalidArg)
    );
    assert_eq!(
        png::parse_dimensions(&valid[..16]),
        Err(IpcError::InvalidArg)
    );
}
