#![no_std]
#![no_main]

use case_support::{Interface, serve};
use cos_sdk::*;
use fair_worker::*;

const TURN: usize = 4;
const LANES: usize = 2;

#[derive(Default)]
struct Lane {
    data: [u8; 32],
    len: usize, // zero means free, cursor == len > 0 means awaiting collection
    cursor: usize,
    sum: u32,
}

impl Jobs for Lane {
    fn submit(&mut self, bytes: &[u8]) -> Result<(), IpcError> {
        if self.len != 0 {
            return Err(IpcError::AlreadyStarted);
        }
        if bytes.is_empty() || bytes.len() > self.data.len() {
            return Err(IpcError::InvalidArg);
        }
        self.data[..bytes.len()].copy_from_slice(bytes);
        self.len = bytes.len();
        Ok(())
    }

    fn collect(&mut self) -> Result<u32, IpcError> {
        if self.len == 0 || self.cursor < self.len {
            return Err(IpcError::NotFound);
        }
        Ok(core::mem::take(self).sum)
    }
}

#[derive(Default)]
struct Worker {
    lanes: [Lane; LANES],
    next: usize,
}

impl Operator for Worker {
    fn step(&mut self) -> Result<u32, IpcError> {
        for _ in 0..LANES {
            let index = self.next;
            self.next = (index + 1) % LANES;
            let lane = &mut self.lanes[index];
            if lane.cursor < lane.len {
                let end = (lane.cursor + TURN).min(lane.len);
                for &byte in &lane.data[lane.cursor..end] {
                    lane.sum += byte as u32;
                }
                lane.cursor = end;
                return Ok(index as u32);
            }
        }
        Err(IpcError::NotFound)
    }
}

fn run() {
    let mut worker = Worker::default();
    serve(
        &[
            Interface {
                schema: JOBS_SCHEMA_HASH,
                roles: LANES as u64,
                grant: false,
            },
            Interface {
                schema: OPERATOR_SCHEMA_HASH,
                roles: 1,
                grant: false,
            },
        ],
        |role, req, input, output| {
            if req.schema_hash() == JOBS_SCHEMA_HASH {
                dispatch_jobs(
                    &mut worker.lanes[role as usize],
                    req.method_id,
                    input,
                    req.recv_cap,
                    output,
                )
            } else {
                dispatch_operator(&mut worker, req.method_id, input, req.recv_cap, output)
            }
        },
    );
}

cos_sdk::entry!(run);
