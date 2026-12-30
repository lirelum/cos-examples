#![no_std]

//! In-memory byte stream protocol (`MemStreamControl` + standard `ByteSink` / `ByteSource`).
//!
//! Backed by an isolated active object (`mem-stream`) so redirected processes
//! can read from and write to memory-resident streams over real seL4 IPC
//! without deadlocking the launcher.

use cos_sdk::{IpcError, ShimTransport, Transport, cos_interface};
use cos_std::TypedClient;

/// Control facet for inspecting, resetting, and shaping an in-memory stream.
#[cos_interface]
pub trait MemStreamControl {
    /// Total bytes currently stored in the stream buffer.
    #[cos_method(1)]
    fn len(&mut self) -> Result<u32, IpcError>;

    /// Clears all stored bytes and resets the read cursor to 0.
    #[cos_method(2)]
    fn clear(&mut self) -> Result<(), IpcError>;

    /// Resets the read cursor to 0 without clearing stored bytes.
    #[cos_method(3)]
    fn reset_read(&mut self) -> Result<(), IpcError>;

    /// Caps the maximum bytes transferred per `read` or `write` call (0 = unlimited).
    #[cos_method(4)]
    fn set_max_chunk(&mut self, max_chunk: u32) -> Result<(), IpcError>;
}

impl TypedClient for MemStreamControlClient {
    const SCHEMA_HASH: cos_sdk::SchemaHash = MEM_STREAM_CONTROL_SCHEMA_HASH;

    fn from_raw_cap(cap: cos_sdk::CapHandle) -> Self {
        Self::from_cap(cap)
    }

    fn raw_cap(&self) -> cos_sdk::CapHandle {
        self.cap()
    }
}
