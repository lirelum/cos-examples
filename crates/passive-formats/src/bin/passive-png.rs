#![no_std]
#![no_main]

//! Isolated passive PNG `Image` handler (zero `unsafe`).

use cos_sdk::{CapHandle, IMAGE_SCHEMA_HASH, Image, IpcError, dispatch_image};
use cos_std::passive::{FORMAT_PNG, with_sealed_input};
use passive_formats::png;

struct PngHandler;

impl Image for PngHandler {
    fn dimensions(&mut self, data: CapHandle) -> Result<u64, IpcError> {
        with_sealed_input(data, |bytes| Ok(png::parse_dimensions(bytes)?.pack()))
    }

    fn format_id(&mut self, _data: CapHandle) -> Result<u32, IpcError> {
        Ok(FORMAT_PNG)
    }
}

fn run() -> ! {
    cos_std::serve_object!(PngHandler, {
        IMAGE_SCHEMA_HASH, grant = true => dispatch_image,
    })
}

cos_std::object_entry!(run);
