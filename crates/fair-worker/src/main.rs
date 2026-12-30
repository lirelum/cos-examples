#![no_std]
#![no_main]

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

struct Worker {
    lanes: [Lane; LANES],
    next: usize,
    fault_mode: Option<FaultMode>,
    fault_mem: CapHandle,
    caller_result: StepResult,
}

impl Default for Worker {
    fn default() -> Self {
        Self {
            lanes: Default::default(),
            next: 0,
            fault_mode: None,
            fault_mem: CAP_NONE,
            caller_result: StepResult {
                state: StepState::Pending,
                value: 0,
            },
        }
    }
}

impl OwnerFacet for Worker {
    fn mint_facet(&mut self, schema: SchemaHash, config: u64) -> Result<CapHandle, IpcError> {
        let mut base = OWNER_FACET_BADGE + 1;
        for iface in FAIR_WORKER_INTERFACES {
            if iface.schema == schema {
                if config >= iface.roles {
                    return Err(IpcError::InvalidArg);
                }
                return mint_facet(self_info().self_endpoint, base + config, iface.grant);
            }
            base += iface.roles;
        }
        Err(IpcError::InterfaceMismatch)
    }

    fn interface_count(&mut self) -> Result<u32, IpcError> {
        Ok(FAIR_WORKER_INTERFACES.len() as u32)
    }

    fn interface_at(&mut self, index: u32) -> Result<SchemaHash, IpcError> {
        FAIR_WORKER_INTERFACES
            .get(index as usize)
            .map(|i| i.schema)
            .ok_or(IpcError::InvalidArg)
    }
}

impl Operator for Worker {
    fn step(&mut self) -> Result<u32, IpcError> {
        match self.fault_mode {
            Some(FaultMode::VmFault) => {
                // Give the second caller time to queue.
                let start = read_counter_us();
                while read_counter_us().saturating_sub(start) < 20_000 {
                    core::hint::spin_loop();
                }
                // Real AArch64 VM fault (data abort on null address).
                unsafe {
                    let _ = core::ptr::read_volatile(core::ptr::null::<u64>());
                }
            }
            Some(FaultMode::Spin) => {
                // Unbounded CPU spin inside a synchronous call.
                loop {
                    core::hint::spin_loop();
                }
            }
            Some(FaultMode::HoldAndStall) => {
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
                loop {
                    let _ = recv_raw(self_info().self_endpoint, &mut dummy);
                }
            }
            None => {}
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
    fn arm_fault(&mut self, mode: FaultMode, mem_facet: CapHandle) -> Result<(), IpcError> {
        if self.fault_mem != CAP_NONE {
            let _ = drop_cap(self.fault_mem);
            self.fault_mem = CAP_NONE;
        }
        self.fault_mode = Some(mode);
        if mem_facet != CAP_NONE {
            self.fault_mem = mem_facet;
        }
        Ok(())
    }
}

impl StepCaller for Worker {
    fn trigger_step(&mut self, _worker_op: CapHandle) -> Result<(), IpcError> {
        Err(IpcError::Internal)
    }

    fn poll_result(&mut self) -> Result<StepResult, IpcError> {
        Ok(self.caller_result)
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
        if req.error == IpcError::Ok as u32
            && payload.is_empty()
            && badge == FAIR_WORKER_STEP_CALLER_BADGE
            && schema == STEP_CALLER_SCHEMA_HASH
            && req.method_id == STEP_CALLER_METHOD_TRIGGER_STEP
        {
            let worker_op = req.recv_cap;
            worker.caller_result = StepResult {
                state: StepState::Pending,
                value: 0,
            };
            reply_only_raw(Ok((0, CAP_NONE)), &[]);
            if worker_op != CAP_NONE {
                worker.caller_result = match OperatorClient::from_cap(worker_op).step() {
                    Ok(lane) => StepResult {
                        state: StepState::Success,
                        value: lane,
                    },
                    Err(e) => StepResult {
                        state: StepState::Error,
                        value: e as u32,
                    },
                };
                let _ = drop_cap(worker_op);
            } else {
                worker.caller_result = StepResult {
                    state: StepState::Error,
                    value: IpcError::InvalidArg as u32,
                };
            }
            req = recv_raw(ep, &mut input);
            continue;
        }

        let res = if req.error != IpcError::Ok as u32 {
            Err(IpcError::from_u32(req.error))
        } else if badge == OWNER_FACET_BADGE && schema == OWNER_FACET_SCHEMA_HASH {
            dispatch_owner_facet(&mut worker, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == FAIR_WORKER_JOBS_BADGE && schema == JOBS_SCHEMA_HASH {
            dispatch_jobs(
                &mut worker.lanes[0],
                req.method_id,
                payload,
                req.recv_cap,
                &mut output,
            )
        } else if badge == FAIR_WORKER_JOBS_BADGE + 1 && schema == JOBS_SCHEMA_HASH {
            dispatch_jobs(
                &mut worker.lanes[1],
                req.method_id,
                payload,
                req.recv_cap,
                &mut output,
            )
        } else if badge == FAIR_WORKER_OPERATOR_BADGE && schema == OPERATOR_SCHEMA_HASH {
            dispatch_operator(&mut worker, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == FAIR_WORKER_FAULT_INJECT_BADGE && schema == FAULT_INJECT_SCHEMA_HASH {
            dispatch_fault_inject(&mut worker, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == FAIR_WORKER_STEP_CALLER_BADGE && schema == STEP_CALLER_SCHEMA_HASH {
            dispatch_step_caller(&mut worker, req.method_id, payload, req.recv_cap, &mut output)
        } else {
            Err(IpcError::InterfaceMismatch)
        };

        if req.recv_cap != CAP_NONE && worker.fault_mem != req.recv_cap {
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
