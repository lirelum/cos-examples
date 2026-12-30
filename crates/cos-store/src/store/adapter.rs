//! Backend adapter exposing [`CrashSafeStore`] through `cos_std::persist`.

use cos_abi::IpcError;
use cos_sdk::SECTOR_SIZE;
use cos_std::persist::{Load, PersistError, Replace, Revision};

use super::{BlockStoreIo, CrashSafeStore};

/// Metadata tag stamped onto opaque `cos_std::persist::RecordEnvelope` values
/// stored in `cos-store`.
pub const RECORD_ENVELOPE_TAG: u64 = 0x434F_5352_0000_0001;

/// Adapts a [`CrashSafeStore`] over any [`BlockStoreIo`] to the
/// backend-agnostic [`Load`] and [`Replace`] traits.
pub struct CrashSafeRecordAdapter<'a, IO: BlockStoreIo> {
    store: CrashSafeStore,
    io: &'a mut IO,
}

impl<'a, IO: BlockStoreIo> CrashSafeRecordAdapter<'a, IO> {
    pub fn open(io: &'a mut IO) -> Result<Self, PersistError> {
        let store = CrashSafeStore::open(io).map_err(|err| match err {
            IpcError::InvalidArg => PersistError::Corrupt,
            other => PersistError::OutcomeUnknown(other),
        })?;
        Ok(Self { store, io })
    }

    pub fn max_record_bytes(&self) -> usize {
        (self.store.region_sectors() as usize) * SECTOR_SIZE
    }

    pub fn store(&self) -> &CrashSafeStore {
        &self.store
    }
}

impl<IO: BlockStoreIo> Load for CrashSafeRecordAdapter<'_, IO> {
    fn load_into(&mut self, dst: &mut [u8]) -> Result<usize, PersistError> {
        let (_gen, _tag, len) = self.store.read_latest(self.io, dst).map_err(|err| match err {
            IpcError::NotFound => PersistError::NotFound,
            IpcError::BufferTooSmall => PersistError::OutOfSpace,
            IpcError::InvalidArg => PersistError::Corrupt,
            other => PersistError::OutcomeUnknown(other),
        })?;
        Ok(len)
    }
}

impl<IO: BlockStoreIo> Replace for CrashSafeRecordAdapter<'_, IO> {
    fn replace_bytes(&mut self, bytes: &[u8]) -> Result<Revision, PersistError> {
        let next_gen = self
            .store
            .put(self.io, bytes, RECORD_ENVELOPE_TAG)
            .map_err(|err| match err {
                IpcError::OutOfMemory => PersistError::OutOfSpace,
                IpcError::InvalidArg => PersistError::InvalidInput,
                other => PersistError::OutcomeUnknown(other),
            })?;
        Ok(Revision(next_gen))
    }
}
