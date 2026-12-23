//! One consistent read view of a Workspace: its own read-only connection inside one read transaction (WAL), with the
//! grants as they were when it was taken. It is taken under the Workspace's lock and read outside it, while the writer
//! keeps accepting edits.

use crate::docdb::{db_err, meta_get, DocCache, SqlCtx};
use crate::objects::ObjectStore;
use crate::workspace::{Caller, Workspace};
use aiworkspace_core::access::Access;
use aiworkspace_core::value::format_utc_ms;
use aiworkspace_core::WsResult;
use rusqlite::{Connection, OpenFlags};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

pub struct ReadSnapshot {
    conn: Connection,
    cache: RefCell<DocCache>,
    now: String,
    pub access: Access,
    pub principal: String,
    pub workspace_id: String,
    pub epoch: String,
    /// The head the snapshot sees (locates it; never a conflict condition by itself, §6.3).
    pub head_seq: u64,
    pub ws_dir: PathBuf,
    pub objects: Arc<ObjectStore>,
}

impl ReadSnapshot {
    /// The snapshot's own read connection (its read transaction fixes the version every read sees).
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn ctx(&self) -> SqlCtx<'_> {
        SqlCtx { conn: &self.conn, local: None, cache: &self.cache, now: &self.now }
    }
}

impl Workspace {
    /// The Workspace as `caller` may read it now. The grants are evaluated now; the document view is fixed by the first
    /// read inside the transaction.
    pub fn read_snapshot(&self, caller: &Caller) -> WsResult<ReadSnapshot> {
        let access = self.require_ws_any(caller)?;
        let conn = Connection::open_with_flags(self.dir.join("doc.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(db_err)?;
        conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(db_err)?;
        conn.execute_batch("BEGIN DEFERRED").map_err(db_err)?;
        let head_seq: u64 = meta_get(&conn, "head_seq")?.and_then(|s| s.parse().ok()).unwrap_or(0);
        let epoch = meta_get(&conn, "epoch")?.unwrap_or_default();
        // the documents in memory are those of the head this Workspace is at
        let cache = if head_seq == self.head_seq { self.cache.borrow().clone() } else { DocCache::default() };
        Ok(ReadSnapshot {
            conn,
            cache: RefCell::new(cache),
            now: format_utc_ms((self.clock)()),
            access,
            principal: caller.principal.clone(),
            workspace_id: self.workspace_id.clone(),
            epoch,
            head_seq,
            ws_dir: self.dir.clone(),
            objects: self.objects.clone(),
        })
    }
}
