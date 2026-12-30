#![no_std]

//! In-memory byte stream protocol (`MemStreamControl` + standard `ByteSink` / `ByteSource`).
//!
//! Backed by an isolated active object (`mem-stream`) so redirected processes
//! can read from and write to memory-resident streams over real seL4 IPC
//! without deadlocking the launcher.

mod generated;

pub use generated::*;
