#![no_std]
#![no_main]

use case_support::serve;
use cos_sdk::*;
use draft::*;

struct Text {
    bytes: [u8; CAPACITY],
    len: usize,
}

impl Edit for Text {
    fn append(&mut self, bytes: &[u8]) -> Result<(), IpcError> {
        let end = self.len + bytes.len();
        self.bytes
            .get_mut(self.len..end)
            .ok_or(IpcError::BufferTooSmall)?
            .copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }
}

impl Review for Text {
    fn byte_at(&mut self, offset: u32) -> Result<u32, IpcError> {
        self.bytes[..self.len]
            .get(offset as usize)
            .map(|&b| b as u32)
            .ok_or(IpcError::NotFound)
    }
}

fn run() {
    let mut text = Text {
        bytes: [0; CAPACITY],
        len: 0,
    };
    serve(DRAFT_INTERFACES, |_, req, input, output| {
        dispatch_draft(
            &mut text,
            req.badge,
            req.schema_hash(),
            req.method_id,
            input,
            req.recv_cap,
            output,
        )
    });
}

cos_sdk::entry!(run);
