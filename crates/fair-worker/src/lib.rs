#![no_std]
//! A client can submit and collect only its own work. Only the operator
//! can run a turn, which adds at most four bytes to one job's checksum.

use case_support::{bank, owner, require, spawn_in};
use cos_sdk::*;

#[cos_interface]
pub trait Jobs {
    fn submit(&mut self, bytes: &[u8]) -> Result<(), IpcError>;
    fn collect(&mut self) -> Result<u32, IpcError>;
}

#[cos_interface]
pub trait Operator {
    /// Return the lane served, or NotFound if no work is runnable.
    fn step(&mut self) -> Result<u32, IpcError>;
}

pub fn exercise(root: &mut SpawnFacetClient, code: CapHandle) -> Result<(), IpcError> {
    let mut host = bank(root)?;
    let mut owner = owner(spawn_in(&mut host)?.spawn(code)?)?;
    let mut a = JobsClient::from_cap(owner.mint_facet(JOBS_SCHEMA_HASH, 0)?);
    let mut b = JobsClient::from_cap(owner.mint_facet(JOBS_SCHEMA_HASH, 1)?);
    let mut op = OperatorClient::from_cap(owner.mint_facet(OPERATOR_SCHEMA_HASH, 0)?);
    require(owner.mint_facet(JOBS_SCHEMA_HASH, 2) == Err(IpcError::InvalidArg))?;
    require(OperatorClient::from_cap(a.cap()).step() == Err(IpcError::InterfaceMismatch))?;
    require(b.submit(b"") == Err(IpcError::InvalidArg))?;
    a.submit(&[1, 2, 3, 4, 5, 6, 7, 8, 9])?;
    require(a.submit(&[0]) == Err(IpcError::AlreadyStarted))?;
    b.submit(&[10, 20])?;
    require(a.collect() == Err(IpcError::NotFound))?;
    require(op.step()? == 0 && op.step()? == 1)?;
    require(a.collect() == Err(IpcError::NotFound))?;
    require(b.submit(&[0]) == Err(IpcError::AlreadyStarted))?;
    require(b.collect()? == 30)?;
    require(b.collect() == Err(IpcError::NotFound))?;
    require(op.step()? == 0 && a.collect() == Err(IpcError::NotFound))?;
    require(op.step()? == 0 && a.collect()? == 45)?;
    require(op.step() == Err(IpcError::NotFound))?;
    b.submit(&[7])?;
    require(op.step()? == 1 && b.collect()? == 7)?;
    host.destroy_all()
}
