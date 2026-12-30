#![no_std]

//! Pure `no_std`, zero-`unsafe` parsers for immutable passive data objects.

pub mod binary;
pub mod bmp;
pub mod png;
pub mod text;

#[cfg(test)]
mod tests;
