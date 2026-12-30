#![no_std]
#![no_main]

//! Isolated passive `BinaryFile` handler (zero `unsafe`).

use cos_sdk::{
    BINARY_FILE_SCHEMA_HASH, BinaryFile, CapHandle, IpcError, dispatch_binary_file,
};
use cos_std::passive::with_sealed_input;
use passive_formats::binary;

struct BinaryHandler;

impl BinaryFile for BinaryHandler {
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
    cos_std::serve_object!(BinaryHandler, {
        BINARY_FILE_SCHEMA_HASH, grant = true => dispatch_binary_file,
    })
}

cos_std::object_entry!(run);
