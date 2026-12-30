#![no_std]
#![no_main]

use cos_sdk::*;
use fair_worker::*;

const TURN: usize = 4;
const LANES: usize = 2;

const BADGE_JOBS_0: Badge = 2;
const BADGE_JOBS_1: Badge = 3;
const BADGE_OPERATOR: Badge = 4;
const BADGE_FAULT_INJECT: Badge = 5;
const BADGE_STEP_CALLER: Badge = 6;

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
    fault_mode: u32,
    fault_mem: CapHandle,
    caller_result: u64,
}

impl OwnerFacet for Worker {
    fn mint_facet(&mut self, schema: SchemaHash, config: u64) -> Result<CapHandle, IpcError> {
        let ep = self_info().self_endpoint;
        if schema == JOBS_SCHEMA_HASH {
            match config {
                0 => mint_facet(ep, BADGE_JOBS_0, false),
                1 => mint_facet(ep, BADGE_JOBS_1, false),
                _ => Err(IpcError::InvalidArg),
            }
        } else if schema == OPERATOR_SCHEMA_HASH && config == 0 {
            mint_facet(ep, BADGE_OPERATOR, false)
        } else if schema == FAULT_INJECT_SCHEMA_HASH && config == 0 {
            mint_facet(ep, BADGE_FAULT_INJECT, true)
        } else if schema == STEP_CALLER_SCHEMA_HASH && config == 0 {
            mint_facet(ep, BADGE_STEP_CALLER, true)
        } else {
            Err(IpcError::InterfaceMismatch)
        }
    }

    fn interface_count(&mut self) -> Result<u32, IpcError> {
        Ok(4)
    }

    fn interface_at(&mut self, index: u32) -> Result<SchemaHash, IpcError> {
        match index {
            0 => Ok(JOBS_SCHEMA_HASH),
            1 => Ok(OPERATOR_SCHEMA_HASH),
            2 => Ok(FAULT_INJECT_SCHEMA_HASH),
            3 => Ok(STEP_CALLER_SCHEMA_HASH),
            _ => Err(IpcError::InvalidArg),
        }
    }
}

impl Operator for Worker {
    fn step(&mut self) -> Result<u32, IpcError> {
        match self.fault_mode {
            1 => {
                // Real AArch64 VM fault (data abort on null address).
                unsafe {
                    let _ = core::ptr::read_volatile(core::ptr::null::<u64>());
                }
            }
            2 => {
                // Unbounded CPU spin inside a synchronous call.
                loop {
                    core::hint::spin_loop();
                }
            }
            3 => {
                // Allocate & map a 16 KiB buffer, dirty it, then stop replying forever.
                if self.fault_mem != CAP_NONE {
                    if let Ok(buf) = MemoryFacetClient::from_cap(self.fault_mem).alloc_buffer(16384)
                    {
                        if let Ok((va, _)) = buffer_map(buf, true) {
                            unsafe {
                                core::ptr::write_volatile(va as *mut u64, 0xDEAD_BEEF);
                            }
                        }
                    }
                }
                let mut dummy = [0u8; 8];
                let _ = recv_raw(self_info().self_endpoint, &mut dummy);
            }
            _ => {}
        }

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

impl FaultInject for Worker {
    fn arm_fault(&mut self, mode: u32, mem_facet: CapHandle) -> Result<(), IpcError> {
        if self.fault_mem != CAP_NONE {
            let _ = drop_cap(self.fault_mem);
            self.fault_mem = CAP_NONE;
        }
        self.fault_mode = mode;
        if mem_facet != CAP_NONE {
            self.fault_mem = mem_facet;
        }
        Ok(())
    }
}

fn run() {
    let ep = self_info().self_endpoint;
    let mut worker = Worker::default();
    let mut input = [0u8; MAX_INLINE_PAYLOAD];
    let mut output = [0u8; MAX_INLINE_PAYLOAD];
    let mut req = recv_raw(ep, &mut input);

    loop {
        let payload = &input[..req.payload_len as usize];
        let badge = req.badge;
        let schema = req.schema_hash();

        // StepCaller::trigger_step replies immediately, then calls the worker
        // synchronously while keeping the supervisor responsive.
        if badge == BADGE_STEP_CALLER
            && schema == STEP_CALLER_SCHEMA_HASH
            && req.method_id == STEP_CALLER_METHOD_TRIGGER_STEP
        {
            let worker_op = req.recv_cap;
            worker.caller_result = 0;
            reply_only_raw(Ok((0, CAP_NONE)), &[]);
            if worker_op != CAP_NONE {
                worker.caller_result = match OperatorClient::from_cap(worker_op).step() {
                    Ok(lane) => (1u64 << 32) | (lane as u64),
                    Err(e) => (2u64 << 32) | (e as u64),
                };
                let _ = drop_cap(worker_op);
            } else {
                worker.caller_result = (2u64 << 32) | (IpcError::InvalidArg as u64);
            }
            req = recv_raw(ep, &mut input);
            continue;
        }

        let res = if req.error != IpcError::Ok as u32 {
            Err(IpcError::from_u32(req.error))
        } else if badge == OWNER_FACET_BADGE && schema == OWNER_FACET_SCHEMA_HASH {
            dispatch_owner_facet(&mut worker, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == BADGE_JOBS_0 && schema == JOBS_SCHEMA_HASH {
            dispatch_jobs(
                &mut worker.lanes[0],
                req.method_id,
                payload,
                req.recv_cap,
                &mut output,
            )
        } else if badge == BADGE_JOBS_1 && schema == JOBS_SCHEMA_HASH {
            dispatch_jobs(
                &mut worker.lanes[1],
                req.method_id,
                payload,
                req.recv_cap,
                &mut output,
            )
        } else if badge == BADGE_OPERATOR && schema == OPERATOR_SCHEMA_HASH {
            dispatch_operator(&mut worker, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == BADGE_FAULT_INJECT && schema == FAULT_INJECT_SCHEMA_HASH {
            dispatch_fault_inject(&mut worker, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == BADGE_STEP_CALLER
            && schema == STEP_CALLER_SCHEMA_HASH
            && req.method_id == STEP_CALLER_METHOD_POLL_RESULT
        {
            output[..8].copy_from_slice(&worker.caller_result.to_le_bytes());
            Ok((8, CAP_NONE))
        } else {
            Err(IpcError::InterfaceMismatch)
        };

        let is_fault_arm = badge == BADGE_FAULT_INJECT && schema == FAULT_INJECT_SCHEMA_HASH;
        if req.recv_cap != CAP_NONE && !is_fault_arm {
            let _ = drop_cap(req.recv_cap);
        }
        let (send_len, sent) = match &res {
            Ok((n, c)) => (*n, *c),
            Err(_) => (0, CAP_NONE),
        };
        req = reply_recv_raw(ep, res, &output[..send_len], &mut input);
        if sent != CAP_NONE {
            let _ = drop_cap(sent);
        }
    }
}

cos_sdk::entry!(run);
