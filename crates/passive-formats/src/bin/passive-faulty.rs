#![no_std]
#![no_main]

//! Intentionally faulting passive `Image` handler used to test fault isolation
//! and temporary-resource reclamation.

use cos_sdk::{
    CapHandle, Dimensions, IMAGE_SCHEMA_HASH, Image, ImageFormat, IpcError, dispatch_image,
};

struct FaultyHandler;

impl Image for FaultyHandler {
    fn dimensions(&mut self, _data: CapHandle) -> Result<Dimensions, IpcError> {
        panic!("simulated passive format fault");
    }

    fn format_id(&mut self, _data: CapHandle) -> Result<ImageFormat, IpcError> {
        Ok(ImageFormat::Bmp)
    }
}

fn run() -> ! {
    cos_std::serve_object!(FaultyHandler, {
        IMAGE_SCHEMA_HASH, grant = true => dispatch_image,
    })
}

cos_std::object_entry!(run);
