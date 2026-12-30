#![no_std]
#![no_main]

use case_support::{Interface, serve};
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
    serve(
        &[
            Interface {
                schema: EDIT_SCHEMA_HASH,
                roles: 1,
                grant: false,
            },
            Interface {
                schema: REVIEW_SCHEMA_HASH,
                roles: 1,
                grant: false,
            },
        ],
        |_, req, input, output| {
            if req.schema_hash() == EDIT_SCHEMA_HASH {
                dispatch_edit(&mut text, req.method_id, input, req.recv_cap, output)
            } else {
                dispatch_review(&mut text, req.method_id, input, req.recv_cap, output)
            }
        },
    );
}

cos_sdk::entry!(run);
