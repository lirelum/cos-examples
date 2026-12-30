#![no_std]
#![no_main]

//! Isolated userspace crash-safe storage service over `virtio-blk` (zero seL4 deps).
//!
//! Reserves the final disk sector for test-mode headers (`capacity - 1`) so
//! `cos-store` owns sectors `0 .. capacity - 1` cleanly.

use cos_sdk::*;
use cos_store::store::{BlockStoreIo, CrashSafeStore, RECORD_ENVELOPE_TAG};
use cos_store::*;

const BADGE_ADMIN: Badge = 2;
const BADGE_STORE: Badge = 3;
const BADGE_RECORD_LOAD: Badge = 4;
const BADGE_RECORD_REPLACE: Badge = 5;

struct VirtioIo {
    blk: BlockDeviceClient,
    capacity: u64,
    sector_buf: CapHandle,
    sector_vaddr: usize,
}

impl BlockStoreIo for VirtioIo {
    fn capacity_sectors(&self) -> u64 {
        self.capacity
    }

    fn read_sector(&mut self, sector: u64, dst: &mut [u8; SECTOR_SIZE]) -> Result<(), IpcError> {
        self.blk.read_sectors(sector, 1, self.sector_buf)?;
        unsafe {
            core::ptr::copy_nonoverlapping(self.sector_vaddr as *const u8, dst.as_mut_ptr(), SECTOR_SIZE);
        }
        Ok(())
    }

    fn write_sector(&mut self, sector: u64, src: &[u8; SECTOR_SIZE]) -> Result<(), IpcError> {
        unsafe {
            core::ptr::copy_nonoverlapping(src.as_ptr(), self.sector_vaddr as *mut u8, SECTOR_SIZE);
        }
        self.blk.write_sectors(sector, 1, self.sector_buf)?;
        Ok(())
    }
}

struct StoreServer {
    io: Option<VirtioIo>,
    store: Option<CrashSafeStore>,
    pending_blk: CapHandle,
}

impl OwnerFacet for StoreServer {
    fn mint_facet(&mut self, schema: SchemaHash, config: u64) -> Result<CapHandle, IpcError> {
        if config != 0 {
            return Err(IpcError::InvalidArg);
        }
        let ep = self_info().self_endpoint;
        if schema == STORE_ADMIN_SCHEMA_HASH {
            mint_facet(ep, BADGE_ADMIN, true)
        } else if schema == OBJECT_STORE_SCHEMA_HASH {
            mint_facet(ep, BADGE_STORE, true)
        } else if schema == RECORD_LOAD_SCHEMA_HASH {
            mint_facet(ep, BADGE_RECORD_LOAD, true)
        } else if schema == RECORD_REPLACE_SCHEMA_HASH {
            mint_facet(ep, BADGE_RECORD_REPLACE, true)
        } else {
            Err(IpcError::InterfaceMismatch)
        }
    }

    fn interface_count(&mut self) -> Result<u32, IpcError> {
        Ok(4)
    }

    fn interface_at(&mut self, index: u32) -> Result<SchemaHash, IpcError> {
        match index {
            0 => Ok(STORE_ADMIN_SCHEMA_HASH),
            1 => Ok(OBJECT_STORE_SCHEMA_HASH),
            2 => Ok(RECORD_LOAD_SCHEMA_HASH),
            3 => Ok(RECORD_REPLACE_SCHEMA_HASH),
            _ => Err(IpcError::InvalidArg),
        }
    }
}

impl StoreAdmin for StoreServer {
    fn set_device(&mut self, blk_cap: CapHandle) -> Result<(), IpcError> {
        if blk_cap == CAP_NONE {
            return Err(IpcError::InvalidArg);
        }
        if self.pending_blk != CAP_NONE {
            let _ = drop_cap(self.pending_blk);
        }
        self.pending_blk = blk_cap;
        Ok(())
    }

    fn attach_io_mem(&mut self, io_mem: CapHandle) -> Result<(), IpcError> {
        if io_mem == CAP_NONE {
            return Err(IpcError::InvalidArg);
        }
        let pending = self.pending_blk;
        if pending == CAP_NONE {
            return Err(IpcError::NotFound);
        }
        self.pending_blk = CAP_NONE;
        let mut blk = BlockDeviceClient::from_cap(pending);
        let total = match blk.capacity_sectors() {
            Ok(n) => n,
            Err(e) => {
                let _ = drop_cap(pending);
                return Err(e);
            }
        };
        if total <= 1 {
            let _ = drop_cap(pending);
            return Err(IpcError::InvalidArg);
        }
        let sector_buf = match MemoryFacetClient::from_cap(io_mem).alloc_buffer(SECTOR_SIZE as u64) {
            Ok(b) => b,
            Err(e) => {
                let _ = drop_cap(pending);
                return Err(e);
            }
        };
        let (vaddr, _) = match buffer_map(sector_buf, true) {
            Ok(p) => p,
            Err(e) => {
                let _ = drop_cap(sector_buf);
                let _ = drop_cap(pending);
                return Err(e);
            }
        };
        let mut io = VirtioIo {
            blk,
            capacity: total - 1, // Reserve final sector for standalone test marker.
            sector_buf,
            sector_vaddr: vaddr,
        };
        let store = match CrashSafeStore::open(&mut io) {
            Ok(s) => s,
            Err(e) => {
                let _ = buffer_unmap(vaddr);
                let _ = drop_cap(sector_buf);
                let _ = drop_cap(pending);
                return Err(e);
            }
        };
        self.io = Some(io);
        self.store = Some(store);
        Ok(())
    }
}

impl ObjectStore for StoreServer {
    fn save(&mut self, tag: u64, buf_cap: CapHandle) -> Result<u64, IpcError> {
        if buf_cap == CAP_NONE {
            return Err(IpcError::InvalidArg);
        }
        let (Some(io), Some(store)) = (self.io.as_mut(), self.store.as_mut()) else {
            return Err(IpcError::NotFound);
        };
        let (vaddr, size) = buffer_map(buf_cap, false)?;
        let data = unsafe { core::slice::from_raw_parts(vaddr as *const u8, size) };
        let res = store.put(io, data, tag);
        let _ = buffer_unmap(vaddr);
        res
    }

    fn load(&mut self, dest_mem: CapHandle) -> Result<CapHandle, IpcError> {
        if dest_mem == CAP_NONE {
            return Err(IpcError::InvalidArg);
        }
        let (Some(io), Some(store)) = (self.io.as_mut(), self.store.as_ref()) else {
            return Err(IpcError::NotFound);
        };
        let Some(sb) = store.latest() else {
            return Err(IpcError::NotFound);
        };
        let len = sb.payload_len as usize;
        let out_buf = MemoryFacetClient::from_cap(dest_mem).alloc_buffer(len as u64)?;
        let (vaddr, _) = match buffer_map(out_buf, true) {
            Ok(p) => p,
            Err(e) => {
                let _ = drop_cap(out_buf);
                return Err(e);
            }
        };
        let out_slice = unsafe { core::slice::from_raw_parts_mut(vaddr as *mut u8, len) };
        let res = store.read_latest(io, out_slice);
        let _ = buffer_unmap(vaddr);
        match res {
            Ok(_) => Ok(out_buf),
            Err(e) => {
                let _ = drop_cap(out_buf);
                Err(e)
            }
        }
    }

    fn latest_meta(&mut self) -> Result<u128, IpcError> {
        let Some(store) = self.store.as_ref() else {
            return Err(IpcError::NotFound);
        };
        let Some(sb) = store.latest() else {
            return Err(IpcError::NotFound);
        };
        Ok(pack_vaddr_size(sb.generation, sb.metadata_tag))
    }

    fn delete(&mut self) -> Result<u64, IpcError> {
        let (Some(io), Some(store)) = (self.io.as_mut(), self.store.as_mut()) else {
            return Err(IpcError::NotFound);
        };
        store.delete(io)
    }

    fn reclaim(&mut self) -> Result<(), IpcError> {
        let (Some(io), Some(store)) = (self.io.as_mut(), self.store.as_mut()) else {
            return Err(IpcError::NotFound);
        };
        store.reclaim_inactive(io)
    }
}

impl RecordLoad for StoreServer {
    fn load(&mut self, dest_mem: CapHandle) -> Result<CapHandle, IpcError> {
        ObjectStore::load(self, dest_mem)
    }
}

impl RecordReplace for StoreServer {
    fn replace(&mut self, buf_cap: CapHandle) -> Result<u64, IpcError> {
        ObjectStore::save(self, RECORD_ENVELOPE_TAG, buf_cap)
    }
}

fn run() {
    let ep = self_info().self_endpoint;
    let mut server = StoreServer {
        io: None,
        store: None,
        pending_blk: CAP_NONE,
    };
    let mut input = [0u8; MAX_INLINE_PAYLOAD];
    let mut output = [0u8; MAX_INLINE_PAYLOAD];
    let mut req = recv_raw(ep, &mut input);

    loop {
        let payload = &input[..req.payload_len as usize];
        let badge = req.badge;
        let schema = req.schema_hash();
        let res = if req.error != IpcError::Ok as u32 {
            Err(IpcError::from_u32(req.error))
        } else if badge == OWNER_FACET_BADGE && schema == OWNER_FACET_SCHEMA_HASH {
            dispatch_owner_facet(&mut server, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == BADGE_ADMIN && schema == STORE_ADMIN_SCHEMA_HASH {
            dispatch_store_admin(&mut server, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == BADGE_STORE && schema == OBJECT_STORE_SCHEMA_HASH {
            dispatch_object_store(&mut server, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == BADGE_RECORD_LOAD && schema == RECORD_LOAD_SCHEMA_HASH {
            dispatch_record_load(&mut server, req.method_id, payload, req.recv_cap, &mut output)
        } else if badge == BADGE_RECORD_REPLACE && schema == RECORD_REPLACE_SCHEMA_HASH {
            dispatch_record_replace(&mut server, req.method_id, payload, req.recv_cap, &mut output)
        } else {
            Err(IpcError::InterfaceMismatch)
        };

        if req.recv_cap != CAP_NONE && server.pending_blk != req.recv_cap {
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
