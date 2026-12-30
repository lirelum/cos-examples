#![no_std]
#![no_main]

//! Isolated passive BMP `Image` handler (zero `unsafe`).

use cos_sdk::{
    CapHandle, Dimensions, IMAGE_SCHEMA_HASH, Image, ImageFormat, IpcError, dispatch_image,
};
use cos_std::passive::with_sealed_input;
use passive_formats::bmp;

struct BmpHandler;

impl Image for BmpHandler {
    fn dimensions(&mut self, data: CapHandle) -> Result<Dimensions, IpcError> {
        with_sealed_input(data, bmp::parse_dimensions)
    }

    fn format_id(&mut self, _data: CapHandle) -> Result<ImageFormat, IpcError> {
        Ok(ImageFormat::Bmp)
    }
}

fn run() -> ! {
    cos_std::serve_object!(BmpHandler, {
        IMAGE_SCHEMA_HASH, grant = true => dispatch_image,
    })
}

cos_std::object_entry!(run);
