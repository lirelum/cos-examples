#![no_std]
#![no_main]

//! Isolated passive `TextFile` + `BinaryFile` handler (zero `unsafe`).

use cos_sdk::{
    BINARY_FILE_SCHEMA_HASH, BinaryFile, CapHandle, IpcError, TEXT_FILE_SCHEMA_HASH, TextFile,
    dispatch_binary_file, dispatch_text_file,
};
use cos_std::passive::with_sealed_input;
use passive_formats::{binary, text};

struct TextHandler;

impl TextFile for TextHandler {
    fn byte_len(&mut self, data: CapHandle) -> Result<u64, IpcError> {
        with_sealed_input(data, |bytes| {
            let _ = text::validate_utf8(bytes)?;
            Ok(bytes.len() as u64)
        })
    }

    fn line_count(&mut self, data: CapHandle) -> Result<u32, IpcError> {
        with_sealed_input(data, text::line_count)
    }

    fn read_line(&mut self, index: u32, data: CapHandle, out: &mut [u8]) -> Result<u32, IpcError> {
        with_sealed_input(data, |bytes| text::read_line(bytes, index, out))
    }
}

impl BinaryFile for TextHandler {
    fn size(&mut self, data: CapHandle) -> Result<u64, IpcError> {
        with_sealed_input(data, |bytes| Ok(bytes.len() as u64))
    }

    fn read_range(
        &mut self,
        offset: u64,
        data: CapHandle,
        out: &mut [u8],
    ) -> Result<u32, IpcError> {
        with_sealed_input(data, |bytes| binary::read_range(bytes, offset, out))
    }

    fn checksum(&mut self, data: CapHandle) -> Result<u64, IpcError> {
        with_sealed_input(data, |bytes| Ok(binary::checksum(bytes)))
    }
}

fn run() -> ! {
    cos_std::serve_object!(TextHandler, {
        TEXT_FILE_SCHEMA_HASH, grant = true => dispatch_text_file,
        BINARY_FILE_SCHEMA_HASH, grant = true => dispatch_binary_file,
    })
}

cos_std::object_entry!(run);
