#![no_std]

//! Userspace crash-safe object storage service protocol and core logic.

mod generated;
pub mod store;

pub use generated::*;
