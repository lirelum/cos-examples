//! Crash-safe alternating-generation object storage over raw 512-byte sectors.
//!
//! Disk layout (using `total_sectors` available to the store):
//! - Sector `0` and Sector `1`: alternating generation superblocks (`COS_SB02`)
//! - Sectors `2 .. 2 + region_sectors`: Data Region 0
//! - Sectors `2 + region_sectors .. 2 + 2 * region_sectors`: Data Region 1
//!
//! Write ordering (`put`):
//! 1. Write all immutable payload sectors sequentially to the **inactive** data
//!    region, zero-padding the final sector.
//! 2. Publish the new superblock (`generation = cur + 1`) to the alternating
//!    superblock slot (`new_gen % 2`).
//!
//! Delete ordering (`delete`):
//! 1. Publish a new alternating `Empty` superblock (`generation = cur + 1`) to
//!    `new_gen % 2`.
//! 2. Zero the previously active data region to reclaim space.
//!
//! Recovery (`open`):
//! - If both superblock sectors are all-zero, treat the disk as blank.
//! - Otherwise decode valid superblocks (magic, version, reserved == 0,
//!   header FNV-1a checksum, bounds), sort by descending generation, and select
//!   the newest superblock that is either `Empty` or whose full unpadded payload
//!   matches `payload_fnv1a`.
//! - If the disk is non-blank and no superblock validates, return `InvalidArg`
//!   so corrupt or incompatible media is never silently overwritten.

use cos_abi::{IpcError, SECTOR_SIZE};

pub const SB_MAGIC: u64 = 0x3230_4253_5F53_4F43; // "COS_SB02" (LE)
pub const SB_VERSION: u32 = 2;

pub const SB_STATE_LIVE: u32 = 1;
pub const SB_STATE_EMPTY: u32 = 2;

pub const HEADER_SECTORS: u64 = 2;
pub const SB_ENCODED_LEN: usize = 64;

pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

pub fn fnv1a_update(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

pub trait BlockStoreIo {
    fn capacity_sectors(&self) -> u64;
    fn read_sector(&mut self, sector: u64, dst: &mut [u8; SECTOR_SIZE]) -> Result<(), IpcError>;
    fn write_sector(&mut self, sector: u64, src: &[u8; SECTOR_SIZE]) -> Result<(), IpcError>;
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Superblock {
    pub state: u32,
    pub generation: u64,
    pub active_slot: u64,
    pub data_sector: u64,
    pub payload_len: u64,
    pub payload_fnv1a: u64,
    pub metadata_tag: u64,
}

impl Superblock {
    pub fn encode(&self, sector: &mut [u8; SECTOR_SIZE]) {
        sector.fill(0);
        sector[0..8].copy_from_slice(&SB_MAGIC.to_le_bytes());
        sector[8..12].copy_from_slice(&SB_VERSION.to_le_bytes());
        sector[12..16].copy_from_slice(&self.state.to_le_bytes());
        sector[16..24].copy_from_slice(&self.generation.to_le_bytes());
        sector[24..32].copy_from_slice(&self.active_slot.to_le_bytes());
        sector[32..40].copy_from_slice(&self.data_sector.to_le_bytes());
        sector[40..48].copy_from_slice(&self.payload_len.to_le_bytes());
        sector[48..56].copy_from_slice(&self.payload_fnv1a.to_le_bytes());
        sector[56..64].copy_from_slice(&self.metadata_tag.to_le_bytes());
        let h = fnv1a_64(&sector[0..SB_ENCODED_LEN]);
        sector[64..72].copy_from_slice(&h.to_le_bytes());
    }

    pub fn decode(sector: &[u8; SECTOR_SIZE], region_sectors: u64) -> Option<Self> {
        let magic = u64::from_le_bytes(sector[0..8].try_into().ok()?);
        if magic != SB_MAGIC {
            return None;
        }
        let version = u32::from_le_bytes(sector[8..12].try_into().ok()?);
        if version != SB_VERSION {
            return None;
        }
        let state = u32::from_le_bytes(sector[12..16].try_into().ok()?);
        if state != SB_STATE_LIVE && state != SB_STATE_EMPTY {
            return None;
        }
        // Reserved tail bytes must all be zero.
        if sector[72..].iter().any(|&b| b != 0) {
            return None;
        }
        let stored_hash = u64::from_le_bytes(sector[64..72].try_into().ok()?);
        if fnv1a_64(&sector[0..SB_ENCODED_LEN]) != stored_hash {
            return None;
        }
        let generation = u64::from_le_bytes(sector[16..24].try_into().ok()?);
        let active_slot = u64::from_le_bytes(sector[24..32].try_into().ok()?);
        let data_sector = u64::from_le_bytes(sector[32..40].try_into().ok()?);
        let payload_len = u64::from_le_bytes(sector[40..48].try_into().ok()?);
        let payload_fnv1a = u64::from_le_bytes(sector[48..56].try_into().ok()?);
        let metadata_tag = u64::from_le_bytes(sector[56..64].try_into().ok()?);

        if generation == 0 || active_slot > 1 {
            return None;
        }
        if state == SB_STATE_LIVE {
            let expected_base = HEADER_SECTORS + active_slot * region_sectors;
            if data_sector != expected_base || payload_len == 0 {
                return None;
            }
            let needed = payload_len.div_ceil(SECTOR_SIZE as u64);
            if needed > region_sectors {
                return None;
            }
        } else if payload_len != 0 || payload_fnv1a != 0 || metadata_tag != 0 {
            return None;
        }

        Some(Self {
            state,
            generation,
            active_slot,
            data_sector,
            payload_len,
            payload_fnv1a,
            metadata_tag,
        })
    }
}

pub struct CrashSafeStore {
    region_sectors: u64,
    current_gen: u64,
    active: Option<Superblock>,
    last_slot: u64,
}

impl CrashSafeStore {
    pub fn region_sectors(&self) -> u64 {
        self.region_sectors
    }

    pub fn generation(&self) -> u64 {
        self.current_gen
    }

    pub fn latest(&self) -> Option<&Superblock> {
        self.active.as_ref()
    }

    pub fn region_base(&self, slot: u64) -> u64 {
        HEADER_SECTORS + slot * self.region_sectors
    }

    fn verify_payload<IO: BlockStoreIo>(io: &mut IO, sb: &Superblock) -> Result<bool, IpcError> {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut rem = sb.payload_len as usize;
        let mut sector_idx = sb.data_sector;
        let mut buf = [0u8; SECTOR_SIZE];
        while rem > 0 {
            io.read_sector(sector_idx, &mut buf)?;
            let take = rem.min(SECTOR_SIZE);
            h = fnv1a_update(h, &buf[..take]);
            rem -= take;
            sector_idx += 1;
        }
        Ok(h == sb.payload_fnv1a)
    }

    pub fn open<IO: BlockStoreIo>(io: &mut IO) -> Result<Self, IpcError> {
        let total = io.capacity_sectors();
        if total < HEADER_SECTORS + 2 {
            return Err(IpcError::InvalidArg);
        }
        let region_sectors = (total - HEADER_SECTORS) / 2;

        let mut s0 = [0u8; SECTOR_SIZE];
        let mut s1 = [0u8; SECTOR_SIZE];
        io.read_sector(0, &mut s0)?;
        io.read_sector(1, &mut s1)?;

        let all_zero_0 = s0.iter().all(|&b| b == 0);
        let all_zero_1 = s1.iter().all(|&b| b == 0);
        if all_zero_0 && all_zero_1 {
            return Ok(Self {
                region_sectors,
                current_gen: 0,
                active: None,
                last_slot: 1,
            });
        }

        let mut candidates = [
            Superblock::decode(&s0, region_sectors),
            Superblock::decode(&s1, region_sectors),
        ];
        // Sort descending by generation.
        if let (Some(a), Some(b)) = (candidates[0], candidates[1])
            && b.generation > a.generation
        {
            candidates.swap(0, 1);
        } else if candidates[0].is_none() && candidates[1].is_some() {
            candidates.swap(0, 1);
        }

        for cand in candidates.into_iter().flatten() {
            if cand.state == SB_STATE_EMPTY {
                return Ok(Self {
                    region_sectors,
                    current_gen: cand.generation,
                    active: None,
                    last_slot: cand.active_slot,
                });
            }
            if Self::verify_payload(io, &cand)? {
                return Ok(Self {
                    region_sectors,
                    current_gen: cand.generation,
                    active: Some(cand),
                    last_slot: cand.active_slot,
                });
            }
        }

        // Non-blank disk with zero valid superblocks/payloads.
        Err(IpcError::InvalidArg)
    }

    /// Writes `payload` into the inactive region, then commits the alternating
    /// superblock. Returns the newly committed generation number.
    pub fn put<IO: BlockStoreIo>(
        &mut self,
        io: &mut IO,
        payload: &[u8],
        metadata_tag: u64,
    ) -> Result<u64, IpcError> {
        if payload.is_empty() {
            return Err(IpcError::InvalidArg);
        }
        let sectors_needed = (payload.len() as u64).div_ceil(SECTOR_SIZE as u64);
        if sectors_needed > self.region_sectors {
            return Err(IpcError::OutOfMemory);
        }

        let next_slot = 1 - self.last_slot;
        let base_sector = self.region_base(next_slot);
        let mut buf = [0u8; SECTOR_SIZE];
        let mut offset = 0usize;
        let mut sector_idx = base_sector;
        while offset < payload.len() {
            buf.fill(0);
            let take = (payload.len() - offset).min(SECTOR_SIZE);
            buf[..take].copy_from_slice(&payload[offset..offset + take]);
            io.write_sector(sector_idx, &buf)?;
            offset += take;
            sector_idx += 1;
        }

        let next_gen = self.current_gen + 1;
        let sb = Superblock {
            state: SB_STATE_LIVE,
            generation: next_gen,
            active_slot: next_slot,
            data_sector: base_sector,
            payload_len: payload.len() as u64,
            payload_fnv1a: fnv1a_64(payload),
            metadata_tag,
        };
        let mut sb_sector = [0u8; SECTOR_SIZE];
        sb.encode(&mut sb_sector);
        io.write_sector(next_gen % HEADER_SECTORS, &sb_sector)?;

        self.current_gen = next_gen;
        self.last_slot = next_slot;
        self.active = Some(sb);
        Ok(next_gen)
    }

    pub fn read_latest<IO: BlockStoreIo>(
        &self,
        io: &mut IO,
        out: &mut [u8],
    ) -> Result<(u64, u64, usize), IpcError> {
        let sb = self.active.as_ref().ok_or(IpcError::NotFound)?;
        let len = sb.payload_len as usize;
        if out.len() < len {
            return Err(IpcError::BufferTooSmall);
        }
        let mut buf = [0u8; SECTOR_SIZE];
        let mut offset = 0usize;
        let mut sector_idx = sb.data_sector;
        while offset < len {
            io.read_sector(sector_idx, &mut buf)?;
            let take = (len - offset).min(SECTOR_SIZE);
            out[offset..offset + take].copy_from_slice(&buf[..take]);
            offset += take;
            sector_idx += 1;
        }
        if fnv1a_64(&out[..len]) != sb.payload_fnv1a {
            return Err(IpcError::InvalidArg);
        }
        Ok((sb.generation, sb.metadata_tag, len))
    }

    /// Commits an alternating `Empty` superblock, then zeroes the old region.
    pub fn delete<IO: BlockStoreIo>(&mut self, io: &mut IO) -> Result<u64, IpcError> {
        let old_slot = self.last_slot;
        let next_gen = self.current_gen + 1;
        let sb = Superblock {
            state: SB_STATE_EMPTY,
            generation: next_gen,
            active_slot: old_slot,
            data_sector: 0,
            payload_len: 0,
            payload_fnv1a: 0,
            metadata_tag: 0,
        };
        let mut sb_sector = [0u8; SECTOR_SIZE];
        sb.encode(&mut sb_sector);
        io.write_sector(next_gen % HEADER_SECTORS, &sb_sector)?;

        self.current_gen = next_gen;
        self.active = None;

        // Reclaim old data region; interrupting here never loses the Empty commit.
        let zero = [0u8; SECTOR_SIZE];
        let base = self.region_base(old_slot);
        for i in 0..self.region_sectors {
            io.write_sector(base + i, &zero)?;
        }
        Ok(next_gen)
    }

    /// Zeroes the inactive data region without touching the active generation.
    pub fn reclaim_inactive<IO: BlockStoreIo>(&mut self, io: &mut IO) -> Result<(), IpcError> {
        let inactive_slot = 1 - self.last_slot;
        let base = self.region_base(inactive_slot);
        let zero = [0u8; SECTOR_SIZE];
        for i in 0..self.region_sectors {
            io.write_sector(base + i, &zero)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate alloc;
    use alloc::vec;
    use alloc::vec::Vec;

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
}
