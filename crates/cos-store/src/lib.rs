#![no_std]

//! Userspace crash-safe object storage service protocol and core logic.

pub mod store;

use cos_sdk::*;

#[cos_interface]
pub trait StoreAdmin {
    fn set_device(&mut self, blk_cap: CapHandle) -> Result<(), IpcError>;
    fn attach_io_mem(&mut self, io_mem: CapHandle) -> Result<(), IpcError>;
}

#[cos_interface]
pub trait ObjectStore {
    fn save(&mut self, tag: u64, buf_cap: CapHandle) -> Result<u64, IpcError>;
    fn load(&mut self, dest_mem: CapHandle) -> Result<CapHandle, IpcError>;
    /// Packs `(generation: u64, tag: u64)` or returns `NotFound` when empty.
    fn latest_meta(&mut self) -> Result<u128, IpcError>;
    fn delete(&mut self) -> Result<u64, IpcError>;
    fn reclaim(&mut self) -> Result<(), IpcError>;
}

impl cos_std::TypedClient for StoreAdminClient {
    const SCHEMA_HASH: SchemaHash = STORE_ADMIN_SCHEMA_HASH;

    fn from_raw_cap(cap: CapHandle) -> Self {
        Self::from_cap(cap)
    }

    fn raw_cap(&self) -> CapHandle {
        self.cap()
    }
}
