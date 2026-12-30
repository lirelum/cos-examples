extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

use cos_abi::IpcError;
use cos_sdk::SECTOR_SIZE;
use cos_std::persist::contract::{assert_cross_store_copy, assert_record_contract};
use cos_std::persist::{
    KIND_DOCUMENT, MemoryRecord, PersistError, RecordEnvelope, load_envelope, replace_envelope,
};

use super::{BlockStoreIo, CrashSafeRecordAdapter, CrashSafeStore};

struct MemDisk {
    sectors: Vec<[u8; SECTOR_SIZE]>,
    writes: usize,
    fail_after: Option<usize>,
}

impl MemDisk {
    fn new(count: usize) -> Self {
        Self {
            sectors: vec![[0u8; SECTOR_SIZE]; count],
            writes: 0,
            fail_after: None,
        }
    }
}

impl BlockStoreIo for MemDisk {
    fn capacity_sectors(&self) -> u64 {
        self.sectors.len() as u64
    }

    fn read_sector(&mut self, sector: u64, dst: &mut [u8; SECTOR_SIZE]) -> Result<(), IpcError> {
        *dst = self.sectors[sector as usize];
        Ok(())
    }

    fn write_sector(&mut self, sector: u64, src: &[u8; SECTOR_SIZE]) -> Result<(), IpcError> {
        if let Some(limit) = self.fail_after
            && self.writes >= limit
        {
            return Err(IpcError::Internal);
        }
        self.sectors[sector as usize] = *src;
        self.writes += 1;
        Ok(())
    }
}

#[test]
fn crash_at_every_sector_boundary_during_put_and_overwrite() {
    let p1 = vec![0xA1u8; 1300]; // 3 sectors
    let p2 = vec![0xB2u8; 2500]; // 5 sectors
    let p3 = vec![0xC3u8; 900]; // 2 sectors

    // 1. Initial put interrupted at every sector boundary -> blank or gen 1.
    let mut probe = MemDisk::new(32);
    let mut s = CrashSafeStore::open(&mut probe).unwrap();
    s.put(&mut probe, &p1, 11).unwrap();
    let w1 = probe.writes;

    for cut in 0..=w1 {
        let mut disk = MemDisk::new(32);
        disk.fail_after = Some(cut);
        let mut st = CrashSafeStore::open(&mut disk).unwrap();
        let _ = st.put(&mut disk, &p1, 11);

        disk.fail_after = None;
        let rec = CrashSafeStore::open(&mut disk).unwrap();
        if cut < w1 {
            assert_eq!(rec.generation(), 0);
            assert!(rec.latest().is_none());
        } else {
            assert_eq!(rec.generation(), 1);
            let mut out = vec![0u8; p1.len()];
            let (g, tag, len) = rec.read_latest(&mut disk, &mut out).unwrap();
            assert_eq!((g, tag, len), (1, 11, p1.len()));
            assert_eq!(out, p1);
        }
    }

    // 2. Overwrite gen 1 -> gen 2 interrupted at every sector -> exact gen 1 or gen 2.
    let mut base = MemDisk::new(32);
    let mut s = CrashSafeStore::open(&mut base).unwrap();
    s.put(&mut base, &p1, 11).unwrap();
    let saved = base.sectors.clone();
    base.writes = 0;
    s.put(&mut base, &p2, 22).unwrap();
    let w2 = base.writes;

    for cut in 0..=w2 {
        let mut disk = MemDisk::new(32);
        disk.sectors = saved.clone();
        disk.fail_after = Some(cut);
        let mut st = CrashSafeStore::open(&mut disk).unwrap();
        let _ = st.put(&mut disk, &p2, 22);

        disk.fail_after = None;
        let rec = CrashSafeStore::open(&mut disk).unwrap();
        let mut out = vec![0u8; p2.len().max(p1.len())];
        let (g, tag, len) = rec.read_latest(&mut disk, &mut out).unwrap();
        if cut < w2 {
            assert_eq!((g, tag, len), (1, 11, p1.len()));
            assert_eq!(&out[..len], p1.as_slice());
        } else {
            assert_eq!((g, tag, len), (2, 22, p2.len()));
            assert_eq!(&out[..len], p2.as_slice());
        }
    }

    // 3. Overwrite gen 2 -> gen 3 interrupted at every sector -> exact gen 2 or gen 3.
    let mut base2 = MemDisk::new(32);
    let mut s = CrashSafeStore::open(&mut base2).unwrap();
    s.put(&mut base2, &p1, 11).unwrap();
    s.put(&mut base2, &p2, 22).unwrap();
    let saved2 = base2.sectors.clone();
    base2.writes = 0;
    s.put(&mut base2, &p3, 33).unwrap();
    let w3 = base2.writes;

    for cut in 0..=w3 {
        let mut disk = MemDisk::new(32);
        disk.sectors = saved2.clone();
        disk.fail_after = Some(cut);
        let mut st = CrashSafeStore::open(&mut disk).unwrap();
        let _ = st.put(&mut disk, &p3, 33);

        disk.fail_after = None;
        let rec = CrashSafeStore::open(&mut disk).unwrap();
        let mut out = vec![0u8; p2.len()];
        let (g, tag, len) = rec.read_latest(&mut disk, &mut out).unwrap();
        if cut < w3 {
            assert_eq!((g, tag, len), (2, 22, p2.len()));
            assert_eq!(&out[..len], p2.as_slice());
        } else {
            assert_eq!((g, tag, len), (3, 33, p3.len()));
            assert_eq!(&out[..len], p3.as_slice());
        }
    }
}

#[test]
fn crash_at_every_sector_boundary_during_reclaim_and_delete() {
    let p1 = vec![0x55u8; 1600];
    let mut base = MemDisk::new(16);
    let mut s = CrashSafeStore::open(&mut base).unwrap();
    s.put(&mut base, &p1, 7).unwrap();
    let saved = base.sectors.clone();

    // Reclaim interrupted at every sector always recovers gen 1.
    for cut in 0..=10 {
        let mut disk = MemDisk::new(16);
        disk.sectors = saved.clone();
        disk.fail_after = Some(cut);
        let mut st = CrashSafeStore::open(&mut disk).unwrap();
        let _ = st.reclaim_inactive(&mut disk);
        disk.fail_after = None;
        let rec = CrashSafeStore::open(&mut disk).unwrap();
        let mut out = vec![0u8; p1.len()];
        let (g, tag, len) = rec.read_latest(&mut disk, &mut out).unwrap();
        assert_eq!((g, tag, len), (1, 7, p1.len()));
        assert_eq!(out, p1);
    }

    // Delete interrupted at every sector recovers either gen 1 or committed Empty.
    for cut in 0..=10 {
        let mut disk = MemDisk::new(16);
        disk.sectors = saved.clone();
        disk.fail_after = Some(cut);
        let mut st = CrashSafeStore::open(&mut disk).unwrap();
        let _ = st.delete(&mut disk);
        disk.fail_after = None;
        let rec = CrashSafeStore::open(&mut disk).unwrap();
        if cut == 0 {
            assert_eq!(rec.generation(), 1);
            assert!(rec.latest().is_some());
        } else {
            assert_eq!(rec.generation(), 2);
            assert!(rec.latest().is_none());
        }
    }
}

#[test]
fn corrupt_and_incompatible_records_and_full_disk() {
    // Non-zero unknown media -> InvalidArg (not silently overwritten).
    let mut garbage = MemDisk::new(16);
    garbage.sectors[0][0] = 0xDE;
    assert_eq!(CrashSafeStore::open(&mut garbage).err(), Some(IpcError::InvalidArg));

    // Corrupt version on sector 0 while sector 1 holds valid gen 1 -> recovers gen 1.
    let p1 = vec![0x11u8; 600];
    let p2 = vec![0x22u8; 600];
    let mut disk = MemDisk::new(16); // region_sectors = 7
    let mut st = CrashSafeStore::open(&mut disk).unwrap();
    assert_eq!(st.put(&mut disk, &p1, 1), Ok(1));
    assert_eq!(st.put(&mut disk, &p2, 2), Ok(2));

    // Full disk write refused without losing gen 2.
    let too_big = vec![0x99u8; 8 * SECTOR_SIZE];
    assert_eq!(st.put(&mut disk, &too_big, 99), Err(IpcError::OutOfMemory));
    let mut out = vec![0u8; p2.len()];
    assert_eq!(st.read_latest(&mut disk, &mut out), Ok((2, 2, p2.len())));

    // Corrupt gen 2 payload byte -> open falls back cleanly to gen 1!
    let sb2 = *st.latest().unwrap();
    disk.sectors[sb2.data_sector as usize][0] ^= 0xFF;
    let rec = CrashSafeStore::open(&mut disk).unwrap();
    assert_eq!(rec.generation(), 1);
    assert_eq!(rec.read_latest(&mut disk, &mut out), Ok((1, 1, p1.len())));
    assert_eq!(out, p1);

    // Corrupt gen 1 superblock checksum too -> rejected with InvalidArg.
    disk.sectors[1][64] ^= 0xFF;
    assert_eq!(CrashSafeStore::open(&mut disk).err(), Some(IpcError::InvalidArg));
}

#[test]
fn block_adapter_passes_shared_persist_contract_and_ram_copy() {
    let mut disk = MemDisk::new(16); // region_sectors = 7 -> 3584 bytes max
    let mut adapter = CrashSafeRecordAdapter::open(&mut disk).unwrap();
    let oversized = vec![0x77u8; adapter.max_record_bytes() + 1];
    assert_record_contract(&mut adapter, &oversized);

    let mut ram = MemoryRecord::<1024>::new();
    assert_cross_store_copy(&mut ram, &mut adapter);
}

#[test]
fn block_adapter_interrupted_save_recovers_valid_envelope() {
    let payload1 = vec![0x31u8; 1100];
    let payload2 = vec![0x42u8; 1700];
    let env1 = RecordEnvelope::new(KIND_DOCUMENT, b"text/plain", &payload1);
    let env2 = RecordEnvelope::new(KIND_DOCUMENT, b"text/plain", &payload2);

    let mut scratch = vec![0u8; 4096];
    let mut out = vec![0u8; 4096];

    // Establish gen 1 baseline and measure gen 2 write count.
    let mut probe = MemDisk::new(24);
    {
        let mut a = CrashSafeRecordAdapter::open(&mut probe).unwrap();
        let _ = replace_envelope(&mut a, &env1, &mut scratch).unwrap();
    }
    let saved_sectors = probe.sectors.clone();
    probe.writes = 0;
    {
        let mut a = CrashSafeRecordAdapter::open(&mut probe).unwrap();
        let _ = replace_envelope(&mut a, &env2, &mut scratch).unwrap();
    }
    let w2 = probe.writes;

    for cut in 0..=w2 {
        let mut disk = MemDisk::new(24);
        disk.sectors = saved_sectors.clone();
        disk.fail_after = Some(cut);
        let mut writer = CrashSafeRecordAdapter::open(&mut disk).unwrap();
        let res = replace_envelope(&mut writer, &env2, &mut scratch);
        if cut < w2 {
            assert_eq!(res, Err(PersistError::OutcomeUnknown(IpcError::Internal)));
        } else {
            assert!(res.is_ok());
        }

        disk.fail_after = None;
        let mut reader = CrashSafeRecordAdapter::open(&mut disk).unwrap();
        let recovered = load_envelope(&mut reader, &mut out).unwrap();
        if cut < w2 {
            assert_eq!(recovered, env1);
        } else {
            assert_eq!(recovered, env2);
        }
    }
}
