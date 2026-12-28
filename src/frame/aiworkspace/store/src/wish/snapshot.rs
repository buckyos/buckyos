//! What a wish stage reads (许愿格 §6.1): one [`ReadSnapshot`] for the duration of the stage, so every map line, profile,
//! tool answer and materialized file comes from the same point in history, without what a wish never sees.

use crate::snapshot::ReadSnapshot;
use crate::workspace::{Caller, Workspace};
use aiworkspace_core::model::*;
use aiworkspace_core::{WsError, WsResult};

pub struct WishSnapshot(ReadSnapshot);

impl std::ops::Deref for WishSnapshot {
    type Target = ReadSnapshot;
    fn deref(&self) -> &ReadSnapshot {
        &self.0
    }
}

impl WishSnapshot {
    pub fn entity(&self, id: &str) -> WsResult<Option<EntityRow>> {
        self.ctx().entity(id)
    }

    /// A live entity the caller may read.
    pub fn readable(&self, id: &str) -> WsResult<EntityRow> {
        let e = aiworkspace_core::read::readable_entity(&self.ctx(), &self.access, id)?;
        if presentation_only(&e) {
            return Err(WsError::not_found(format!("entity {id} not found")));
        }
        if !e.alive() {
            return Err(WsError::deleted(format!("entity {id} is deleted")));
        }
        Ok(e)
    }

    pub fn can_read(&self, e: &EntityRow) -> WsResult<bool> {
        Ok(!presentation_only(e) && self.access.can_read(&self.ctx(), e)?)
    }

    /// Verified bytes of an asset.
    pub fn asset_bytes(&self, object_id: &str) -> WsResult<Vec<u8>> {
        use aiworkspace_core::materialize::ObjectSource;
        self.objects.get_file(object_id)
    }

    /// The same into a file, a piece at a time: a video may be larger than what this process should hold.
    pub fn asset_to_file(&self, object_id: &str, path: &std::path::Path) -> WsResult<u64> {
        self.objects.read_to_file(object_id, path)
    }
}

/// Presentation paths, Viewports and their folder are not part of what a wish sees (third phase §6.2); a Frame's
/// speaker notes are never read out either (the read tools list a Block's keys explicitly).
fn presentation_only(e: &EntityRow) -> bool {
    e.entity_id == SHOWS_ID || is_show_type(&e.type_id)
}

impl Workspace {
    /// Open a stage snapshot for `caller`: nothing private to it is read into a wish.
    pub fn wish_snapshot(&self, caller: &Caller) -> WsResult<WishSnapshot> {
        let mut snap = self.read_snapshot(caller)?;
        snap.access = snap.access.without_private();
        Ok(WishSnapshot(snap))
    }
}
