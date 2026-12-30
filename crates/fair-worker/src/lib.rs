#![no_std]
//! A client can submit and collect only its own work. Only the operator
//! can run a turn, which adds at most four bytes to one job's checksum.
//!
//! Also exposes `FaultInject` and `StepCaller` for P1.6 stalled/faulting
//! worker recovery experiments.

use case_support::{bank, owner, require, spawn_in};
use cos_sdk::*;

pub const RECOVERY_DEADLINE_US: u64 = 50_000;
pub const RECOVERY_BOUND_US: u64 = 2_000_000;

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

#[cos_interface]
pub trait FaultInject {
    /// mode: 1 = null-deref fault, 2 = infinite spin, 3 = hold 16KiB buffer & stall
    fn arm_fault(&mut self, mode: u32, mem_facet: CapHandle) -> Result<(), IpcError>;
}

#[cos_interface]
pub trait StepCaller {
    /// Replies immediately, then synchronously calls `Operator::step()` on `worker_op`.
    fn trigger_step(&mut self, worker_op: CapHandle) -> Result<(), IpcError>;
    /// Returns: 0 = pending, (1 << 32) | lane = Ok(lane), (2 << 32) | err = Err(err).
    fn poll_result(&mut self) -> Result<u64, IpcError>;
}

fn write_u64_dec(sink: &mut ByteSinkClient, mut v: u64) {
    let mut buf = [0u8; 20];
    if v == 0 {
        let _ = sink.write(b"0");
        return;
    }
    let mut i = buf.len();
    while v > 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    let _ = sink.write(&buf[i..]);
}

fn log_metrics(
    sink: &mut ByteSinkClient,
    mode: u32,
    detect: u64,
    reclaim: u64,
    caller: u64,
    restart: u64,
    total: u64,
) {
    let _ = sink.write(b"[recovery] mode=");
    write_u64_dec(sink, mode as u64);
    let _ = sink.write(b" detect=");
    write_u64_dec(sink, detect);
    let _ = sink.write(b"us reclaim=");
    write_u64_dec(sink, reclaim);
    let _ = sink.write(b"us caller=");
    write_u64_dec(sink, caller);
    let _ = sink.write(b"us restart=");
    write_u64_dec(sink, restart);
    let _ = sink.write(b"us total=");
    write_u64_dec(sink, total);
    let _ = sink.write(b"us\n");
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

/// P1.6 recovery experiment covering:
/// - mode 1: VM fault (null dereference -> kernel fault IPC)
/// - mode 2: infinite spin loop (deadline detection)
/// - mode 3: holds 16 KiB allocated & mapped buffer while stalling forever
pub fn exercise_recovery(
    root_spawn: &mut SpawnFacetClient,
    code: CapHandle,
    log_sink: &mut ByteSinkClient,
) -> Result<(), IpcError> {
    // Persistent snapshot bank.
    let snap_bank_cap = root_spawn.sub_bank(1024 * 1024, 64)?;
    let mut snap_bank = SpaceBankControlClient::from_cap(snap_bank_cap);
    let snap_mem_cap = snap_bank.memory_facet()?;

    // Unrelated healthy worker serving client traffic across every incident.
    let healthy_bank_cap = root_spawn.sub_bank(2 * 1024 * 1024, 128)?;
    let mut healthy_bank = SpaceBankControlClient::from_cap(healthy_bank_cap);
    let healthy_spawn_cap = healthy_bank.spawn_facet()?;
    let healthy_ctrl_cap = SpawnFacetClient::from_cap(healthy_spawn_cap).spawn(code)?;
    let healthy_owner_cap = ObjectControlClient::from_cap(healthy_ctrl_cap).owner_facet()?;
    let mut healthy_owner = OwnerFacetClient::from_cap(healthy_owner_cap);
    let healthy_a_cap = healthy_owner.mint_facet(JOBS_SCHEMA_HASH, 0)?;
    let healthy_op_cap = healthy_owner.mint_facet(OPERATOR_SCHEMA_HASH, 0)?;
    let mut healthy_a = JobsClient::from_cap(healthy_a_cap);
    let mut healthy_op = OperatorClient::from_cap(healthy_op_cap);

    // Persistent synchronous caller object that invokes the misbehaving worker.
    let caller_bank_cap = root_spawn.sub_bank(2 * 1024 * 1024, 128)?;
    let mut caller_bank = SpaceBankControlClient::from_cap(caller_bank_cap);
    let caller_spawn_cap = caller_bank.spawn_facet()?;
    let caller_ctrl_cap = SpawnFacetClient::from_cap(caller_spawn_cap).spawn(code)?;
    let mut caller_ctrl = ObjectControlClient::from_cap(caller_ctrl_cap);
    let caller_owner_cap = caller_ctrl.owner_facet()?;
    let caller_cap = OwnerFacetClient::from_cap(caller_owner_cap).mint_facet(STEP_CALLER_SCHEMA_HASH, 0)?;
    let mut caller = StepCallerClient::from_cap(caller_cap);

    for mode in [1u32, 2u32, 3u32] {
        // 1. Spawn worker and submit jobs for both clients, then snapshot known-good state.
        let w_bank_cap = root_spawn.sub_bank(2 * 1024 * 1024, 128)?;
        let mut w_bank = SpaceBankControlClient::from_cap(w_bank_cap);
        let w_spawn_cap = w_bank.spawn_facet()?;
        let w_mem_cap = w_bank.memory_facet()?;
        let w_ctrl_cap = SpawnFacetClient::from_cap(w_spawn_cap).spawn(code)?;
        let mut w_ctrl = ObjectControlClient::from_cap(w_ctrl_cap);
        let w_owner_cap = w_ctrl.owner_facet()?;
        let mut w_owner = OwnerFacetClient::from_cap(w_owner_cap);
        let w_a_cap = w_owner.mint_facet(JOBS_SCHEMA_HASH, 0)?;
        let w_b_cap = w_owner.mint_facet(JOBS_SCHEMA_HASH, 1)?;
        let w_op_cap = w_owner.mint_facet(OPERATOR_SCHEMA_HASH, 0)?;
        let w_fault_cap = w_owner.mint_facet(FAULT_INJECT_SCHEMA_HASH, 0)?;

        JobsClient::from_cap(w_a_cap).submit(&[1, 2, 3, 4, 5, 6, 7, 8, 9])?;
        JobsClient::from_cap(w_b_cap).submit(&[10, 20])?;

        // Snapshot before arming fault (known-good checkpoint).
        let good_ckpt = w_ctrl.checkpoint(snap_mem_cap)?;
        let pre_fault_bytes = w_bank.used_bytes()?;

        // 2. Arm the fault and launch synchronous caller.
        if mode == 3 {
            FaultInjectClient::from_cap(w_fault_cap).arm_fault(mode, w_mem_cap)?;
        } else {
            FaultInjectClient::from_cap(w_fault_cap).arm_fault(mode, CAP_NONE)?;
        }

        let t0 = read_counter_us();
        caller.trigger_step(w_op_cap)?;

        // 3. Detect fault / stall while proving unrelated healthy client keeps progressing.
        let mut healthy_progress = 0u32;
        let mut saw_held_resources = false;
        loop {
            healthy_a.submit(&[mode as u8, 5])?;
            let _ = healthy_op.step()?;
            if healthy_a.collect()? == (mode as u32) + 5 {
                healthy_progress += 1;
            }

            if mode == 1 {
                if w_ctrl.status()? == OBJECT_STATUS_FAULTED {
                    break;
                }
                if read_counter_us().saturating_sub(t0) >= RECOVERY_BOUND_US {
                    return Err(IpcError::Internal);
                }
            } else {
                if mode == 3 && w_bank.used_bytes()? >= pre_fault_bytes + 16384 {
                    saw_held_resources = true;
                }
                if read_counter_us().saturating_sub(t0) >= RECOVERY_DEADLINE_US {
                    break;
                }
            }
        }
        require(healthy_progress >= 1)?;
        if mode == 3 {
            require(saw_held_resources)?;
        }
        let t_detect = read_counter_us();

        // 4. Revoke & reclaim worker bank (including any held 16 KiB buffer).
        let _ = drop_cap(w_fault_cap);
        let _ = drop_cap(w_op_cap);
        let _ = drop_cap(w_b_cap);
        let _ = drop_cap(w_a_cap);
        let _ = drop_cap(w_owner_cap);
        let _ = drop_cap(w_ctrl_cap);
        let _ = drop_cap(w_mem_cap);
        let _ = drop_cap(w_spawn_cap);
        w_bank.destroy_all()?;
        require(w_bank.used_bytes() == Err(IpcError::Revoked))?;
        let _ = drop_cap(w_bank_cap);
        let t_reclaim = read_counter_us();

        // 5. Recover synchronous caller via cancel_call and verify it observes Revoked.
        caller_ctrl.cancel_call()?;
        let res = caller.poll_result()?;
        let expected_revoked = (2u64 << 32) | (IpcError::Revoked as u64);
        require(res == expected_revoked)?;
        let t_caller = read_counter_us();

        // 6. Restart worker from known-good checkpoint and finish both lanes.
        let r_bank_cap = root_spawn.sub_bank(2 * 1024 * 1024, 128)?;
        let mut r_bank = SpaceBankControlClient::from_cap(r_bank_cap);
        let r_spawn_cap = r_bank.spawn_facet()?;
        let r_ctrl_cap = SpawnFacetClient::from_cap(r_spawn_cap).restore_checkpoint(good_ckpt)?;
        let r_owner_cap = ObjectControlClient::from_cap(r_ctrl_cap).owner_facet()?;
        let mut r_owner = OwnerFacetClient::from_cap(r_owner_cap);
        let r_a_cap = r_owner.mint_facet(JOBS_SCHEMA_HASH, 0)?;
        let r_b_cap = r_owner.mint_facet(JOBS_SCHEMA_HASH, 1)?;
        let r_op_cap = r_owner.mint_facet(OPERATOR_SCHEMA_HASH, 0)?;
        let t_restart = read_counter_us();

        let mut r_op = OperatorClient::from_cap(r_op_cap);
        require(r_op.step()? == 0 && r_op.step()? == 1)?;
        require(JobsClient::from_cap(r_b_cap).collect()? == 30)?;
        require(r_op.step()? == 0 && r_op.step()? == 0)?;
        require(JobsClient::from_cap(r_a_cap).collect()? == 45)?;

        let total_us = t_restart.saturating_sub(t0);
        require(total_us < RECOVERY_BOUND_US)?;
        log_metrics(
            log_sink,
            mode,
            t_detect.saturating_sub(t0),
            t_reclaim.saturating_sub(t_detect),
            t_caller.saturating_sub(t_reclaim),
            t_restart.saturating_sub(t_caller),
            total_us,
        );

        let _ = drop_cap(r_op_cap);
        let _ = drop_cap(r_b_cap);
        let _ = drop_cap(r_a_cap);
        let _ = drop_cap(r_owner_cap);
        let _ = drop_cap(r_ctrl_cap);
        let _ = drop_cap(r_spawn_cap);
        r_bank.destroy_all()?;
        let _ = drop_cap(r_bank_cap);
        let _ = drop_cap(good_ckpt);
    }

    let _ = drop_cap(caller_cap);
    let _ = drop_cap(caller_owner_cap);
    let _ = drop_cap(caller_ctrl_cap);
    let _ = drop_cap(caller_spawn_cap);
    caller_bank.destroy_all()?;
    let _ = drop_cap(caller_bank_cap);

    let _ = drop_cap(healthy_op_cap);
    let _ = drop_cap(healthy_a_cap);
    let _ = drop_cap(healthy_owner_cap);
    let _ = drop_cap(healthy_ctrl_cap);
    let _ = drop_cap(healthy_spawn_cap);
    healthy_bank.destroy_all()?;
    let _ = drop_cap(healthy_bank_cap);

    let _ = drop_cap(snap_mem_cap);
    snap_bank.destroy_all()?;
    let _ = drop_cap(snap_bank_cap);
    Ok(())
}
