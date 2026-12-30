#![no_std]
//! Local draft protocol and init's fork experiment.

mod generated;

use case_support::{bank, owner, require, spawn_in};
use cos_sdk::*;

pub use generated::*;

pub const CAPACITY: usize = DRAFT_CAPACITY as usize;

struct Draft {
    editor: EditClient,
    reader: ReviewClient,
}

impl Draft {
    fn open(ctrl: CapHandle) -> Result<Self, IpcError> {
        let mut owner = owner(ctrl)?;
        Ok(Self {
            editor: open_draft_edit(&mut owner, 0)?,
            reader: open_draft_review(&mut owner, 0)?,
        })
    }

    fn verify(&mut self, expected: &[u8]) -> Result<(), IpcError> {
        for (i, &b) in expected.iter().enumerate() {
            require(self.reader.byte_at(i as u32)? == b as u32)?;
        }
        require(self.reader.byte_at(expected.len() as u32) == Err(IpcError::NotFound))
    }
}

pub fn exercise(root: &mut SpawnFacetClient, restore: CapHandle, code: CapHandle) -> Result<(), IpcError> {
    let mut source = bank(root)?;
    let mut left = bank(root)?;
    let mut right = bank(root)?;
    let ctrl = spawn_in(&mut source)?.spawn(code)?;
    let mut original = Draft::open(ctrl)?;
    original.editor.append(b"Go ")?;
    require(
        EditClient::from_cap(original.reader.cap()).append(b"!")
            == Err(IpcError::InterfaceMismatch),
    )?;
    require(original.editor.append(&[0; CAPACITY]) == Err(IpcError::BufferTooSmall))?;
    original.verify(b"Go ")?;

    let snapshot = ObjectControlClient::from_cap(ctrl).checkpoint(source.memory_facet()?)?;
    original.editor.append(b"home")?;
    let mut a = Draft::open(restore_checkpoint(restore, spawn_in(&mut left)?.cap(), snapshot)?)?;
    a.editor.append(b"east")?;
    let mut b = Draft::open(restore_checkpoint(restore, spawn_in(&mut right)?.cap(), snapshot)?)?;
    b.editor.append(b"west")?;
    original.verify(b"Go home")?;
    source.destroy_all()?;
    require(original.reader.byte_at(0) == Err(IpcError::Revoked))?;
    a.verify(b"Go east")?;
    b.verify(b"Go west")?;
    left.destroy_all()?;
    right.destroy_all()
}
