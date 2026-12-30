#![no_std]
#![no_main]

use case_support::{Interface, serve};
use cos_sdk::*;
use redactor::*;

struct Plugin;

impl Redact for Plugin {
    fn mask(&mut self, text: &[u8], funding: CapHandle) -> Result<CapHandle, IpcError> {
        if funding == CAP_NONE || text.is_empty() {
            return Err(IpcError::InvalidArg);
        }
        let writer = MemoryFacetClient::from_cap(funding).alloc_buffer(text.len() as u64)?;
        let result = fill(writer, text);
        let _ = drop_cap(writer);
        result
    }
}

fn fill(writer: CapHandle, text: &[u8]) -> Result<CapHandle, IpcError> {
    let (addr, size) = buffer_map(writer, true)?;
    if size != text.len() {
        buffer_unmap(addr)?;
        return Err(IpcError::InvalidArg);
    }
    for (i, &byte) in text.iter().enumerate() {
        let masked = if byte.is_ascii_digit() { b'*' } else { byte };
        // SAFETY: this call has a fresh writable mapping covering text.len() bytes.
        unsafe { (addr as *mut u8).add(i).write_volatile(masked) };
    }
    buffer_unmap(addr)?;
    let mut buf = BufferClient::from_cap(writer);
    buf.seal()?;
    buf.ro_facet()
}

fn run() {
    serve(
        &[Interface {
            schema: REDACT_SCHEMA_HASH,
            roles: 1,
            grant: true,
        }],
        |_, req, input, output| {
            dispatch_redact(&mut Plugin, req.method_id, input, req.recv_cap, output)
        },
    );
}

cos_sdk::entry!(run);
