#![no_std]
//! Output sponsorship is per invocation. The plugin receives no bank control.

use case_support::{bank, owner, require, spawn_in};
use cos_sdk::*;

#[cos_interface]
pub trait Redact {
    fn mask(&mut self, text: &[u8], funding: CapHandle) -> Result<CapHandle, IpcError>;
}

impl cos_std::TypedClient for RedactClient {
    const SCHEMA_HASH: SchemaHash = REDACT_SCHEMA_HASH;

    fn from_raw_cap(cap: CapHandle) -> Self {
        Self::from_cap(cap)
    }

    fn raw_cap(&self) -> CapHandle {
        self.cap()
    }
}

fn verify(output: CapHandle, expected: &[u8]) -> Result<(), IpcError> {
    let mut buf = BufferClient::from_cap(output);
    require(buf.is_sealed() == Ok(1))?;
    require(buf.seal() == Err(IpcError::PermissionDenied))?;
    require(buffer_map(output, true) == Err(IpcError::PermissionDenied))?;
    let (addr, size) = buffer_map(output, false)?;
    // The extension has completed its synchronous call and dropped the writer.
    let matches = size == expected.len()
        && expected.iter().enumerate().all(|(i, byte)| {
            // SAFETY: i is bounded by the mapped length. The sponsor is still live.
            unsafe { (addr as *const u8).add(i).read_volatile() == *byte }
        });
    buffer_unmap(addr)?;
    require(matches)
}

pub fn exercise(root: &mut SpawnFacetClient, code: CapHandle) -> Result<(), IpcError> {
    let mut host = bank(root)?;
    let ctrl = spawn_in(&mut host)?.spawn(code)?;
    let mut plugin = RedactClient::from_cap(owner(ctrl)?.mint_facet(REDACT_SCHEMA_HASH, 0)?);
    let mut sponsor = SpaceBankControlClient::from_cap(root.sub_bank(4096, 1)?);
    let funding = sponsor.memory_facet()?;
    // A refused two-page allocation must leave the full one-page allowance.
    require(MemoryFacetClient::from_cap(funding).alloc_buffer(4097) == Err(IpcError::OutOfMemory))?;
    require(sponsor.used_bytes()? == 0 && sponsor.used_objects()? == 0)?;
    let output = plugin.mask(b"Room 407", funding)?;
    verify(output, b"Room ***")?;
    require(sponsor.used_bytes()? == 4096 && sponsor.used_objects()? == 1)?;
    require(plugin.mask(b"more", funding) == Err(IpcError::OutOfMemory))?;
    require(sponsor.used_bytes()? == 4096 && sponsor.used_objects()? == 1)?;
    sponsor.destroy_all()?;
    require(buffer_map(output, false) == Err(IpcError::Revoked))?;
    require(plugin.mask(b"more", funding) == Err(IpcError::Revoked))?;

    let mut replacement = SpaceBankControlClient::from_cap(root.sub_bank(4096, 1)?);
    let next = plugin.mask(b"98B", replacement.memory_facet()?)?;
    host.destroy_all()?;
    verify(next, b"**B")?;
    replacement.destroy_all()
}
