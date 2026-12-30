#![no_std]
#![no_main]

//! Userspace storage service over `virtio-blk`.
//! The final sector holds the test harness's boot marker.

use cos_sdk::*;
use cos_std::Cap;
use cos_store::store::{BlockStoreIo, CrashSafeStore, RECORD_ENVELOPE_TAG};
use cos_store::*;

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
        let mut base = OWNER_FACET_BADGE + 1;
        for iface in COS_STORE_INTERFACES {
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
        Ok(COS_STORE_INTERFACES.len() as u32)
    }

    fn interface_at(&mut self, index: u32) -> Result<SchemaHash, IpcError> {
        COS_STORE_INTERFACES
            .get(index as usize)
            .map(|i| i.schema)
            .ok_or(IpcError::InvalidArg)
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
        let sb = store.latest().ok_or(IpcError::NotFound)?;
        let len = sb.payload_len as usize;
        let mut mem = MemoryFacetClient::from_cap(dest_mem);
        let out_buf = Cap::<BufferClient>::from_raw(mem.alloc_buffer(len as u64)?)?;
        let (vaddr, _) = buffer_map(out_buf.raw(), true)?;
        let out_slice = unsafe { core::slice::from_raw_parts_mut(vaddr as *mut u8, len) };
        let res = store.read_latest(io, out_slice);
        let _ = buffer_unmap(vaddr);
        res?;
        Ok(out_buf.into_raw())
    }

    fn latest_meta(&mut self) -> Result<StoreMeta, IpcError> {
        let store = self.store.as_ref().ok_or(IpcError::NotFound)?;
        let sb = store.latest().ok_or(IpcError::NotFound)?;
        Ok(StoreMeta {
            generation: sb.generation,
            tag: sb.metadata_tag,
        })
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
        } else {
            dispatch_cos_store(
                &mut server,
                badge,
                schema,
                req.method_id,
                payload,
                req.recv_cap,
                &mut output,
            )
        };

        if req.recv_cap != CAP_NONE && server.pending_blk != req.recv_cap {
            let _ = drop_cap(req.recv_cap);
        }
        let (send_len, sent) = res.unwrap_or((0, CAP_NONE));
        req = reply_recv_raw(ep, res, &output[..send_len], &mut input);
        if sent != CAP_NONE {
            let _ = drop_cap(sent);
        }
    }
}

cos_sdk::entry!(run);
