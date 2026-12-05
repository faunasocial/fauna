//! The sweep's late-reference journal (`docs/goal/behavior/backup-restore.md`
//! § 9 step 5b): every reference to a blob recorded while a GC sweep runs,
//! so the delete phase can keep the bytes a reference landing mid-sweep names.
//!
//! **Why it exists.** The sweep decides from a mark (step 2) taken before its
//! delete phase (step 6), and every byte-then-reference writer — the `__index`
//! rail's `PUT /api/v1/blob/{cid}` then `fauna.index.record`, a composer's
//! upload then its post, a file's chunks and manifest then its
//! `fauna.sync.changes.record` — has a gap between the two halves. A reference
//! landing in that gap is invisible to the mark, and only the creation grace
//! (step 5) stood between it and the delete. A zero grace — the admin's
//! "reclaim everything unreferenced now", which the cli app's admin tool
//! passes straight through — protected nothing, and a grace of any length
//! protects nothing for a re-upload, since the grace runs from a hash's FIRST
//! upload. Found at the 0.1.7 candidate reading: an `__index` manifest named a
//! segment the sweep deleted under it.
//!
//! **How.** The nest has one SQLite connection (`CacheDb`), so every write of a
//! reference row goes through it. [`LateReferenceJournal::open`] creates TEMP
//! triggers on that connection over every reference table the mark reads
//! ([`HASH_COLUMNS`], plus the post and profile rows of `content`), which copy
//! each hash (or record id) written into a TEMP table. TEMP objects live only
//! on the connection and vanish with it, so nothing at rest changes. The
//! delete phase drains the journal and keeps what it names; its last drain and
//! each blob's delete run under one hold of the connection, so no reference
//! can land between the decision and the delete.
//!
//! **A new reference table must be listed here**, exactly as it must be walked
//! by the mark (`collect_reachable_hashes`): a source the mark reads and the
//! journal does not is open to this race again.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use rusqlite::Connection;

use crate::db::CacheDb;

/// Every `(table, column, hex)` a blob reference is recorded in — the mark's
/// sources (`backup-restore.md` § 9 step 2) whose reference is a hash column.
/// `hex` marks a column that stores the hash as hex TEXT (the thumbnail
/// pointers), which the trigger decodes with `unhex`.
pub(crate) const HASH_COLUMNS: &[(&str, &str, bool)] = &[
    ("sync_changes", "manifest_hash", false),
    ("sync_changes", "thumbnail_hash", true),
    ("snapshot_files", "manifest_hash", false),
    ("backup_custody", "manifest_hash", false),
    ("backup_custody", "thumbnail_hash", true),
    ("backup_custody_generations", "manifest_hash", false),
    ("atproto_blobs", "media_ref", false),
    ("conv_attachment_refs", "blob_hash", false),
    ("web_rendered", "blob_hash", false),
    ("web_rendered_sealed", "blob_hash", false),
    ("web_render_staged", "blob_hash", false),
    ("content", "blob_hash", false),
];

/// One journal per sweep, named apart, so a cancelled sweep's close (spawned
/// from `Drop`) can never drop a later sweep's triggers.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// What the journal held at a drain.
#[derive(Debug, Default)]
pub(crate) struct LateRefs {
    /// Hashes a reference row named directly.
    pub hashes: HashSet<[u8; 32]>,
    /// Post and profile rows written: `(id, schema, payload)`; the blobs they
    /// name are inside the record, so the delete phase reads them.
    pub records: Vec<([u8; 32], String, Vec<u8>)>,
}

impl LateRefs {
    pub fn is_empty(&self) -> bool {
        self.hashes.is_empty() && self.records.is_empty()
    }
}

/// The open journal of one sweep. Close it with [`Self::close`] or
/// [`Self::close_on`]; dropping it open (a cancelled or failed sweep) spawns
/// the close.
pub(crate) struct LateReferenceJournal {
    db: Arc<CacheDb>,
    generation: u64,
    open: bool,
}

impl LateReferenceJournal {
    fn table(generation: u64) -> String {
        format!("gc_late_refs_{generation}")
    }

    fn open_sql(generation: u64) -> String {
        let table = Self::table(generation);
        let mut sql = format!("CREATE TEMP TABLE {table} (hash BLOB, record_id BLOB);\n");
        let mut n = 0usize;
        let mut trigger = |sql: &mut String, on: &str, when: &str, values: &str| {
            for event in ["INSERT", "UPDATE"] {
                n += 1;
                sql.push_str(&format!(
                    "CREATE TEMP TRIGGER {table}_t{n} AFTER {event} ON {on} \
                     WHEN {when} BEGIN INSERT INTO {table} {values}; END;\n"
                ));
            }
        };
        for (on, column, hex) in HASH_COLUMNS {
            let value = if *hex {
                format!("unhex(NEW.{column})")
            } else {
                format!("NEW.{column}")
            };
            trigger(
                &mut sql,
                on,
                &format!("NEW.{column} IS NOT NULL"),
                &format!("(hash) VALUES ({value})"),
            );
        }
        trigger(
            &mut sql,
            "content",
            "NEW.schema LIKE 'post/%' OR NEW.schema = 'profile'",
            "(record_id) VALUES (NEW.id)",
        );
        sql
    }

    fn close_sql(generation: u64) -> String {
        let table = Self::table(generation);
        // By name: SQLite drops a trigger with the table it is ON, never with
        // the table its body writes.
        let triggers = (HASH_COLUMNS.len() + 1) * 2;
        let mut sql = String::new();
        for n in 1..=triggers {
            sql.push_str(&format!("DROP TRIGGER IF EXISTS temp.{table}_t{n};\n"));
        }
        sql.push_str(&format!("DROP TABLE IF EXISTS temp.{table};\n"));
        sql
    }

    /// Open the journal — BEFORE the sweep's mark reads its first source, so a
    /// reference either committed before the mark read it, or is journaled.
    pub(crate) async fn open(db: &Arc<CacheDb>) -> Result<Self> {
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        {
            let conn = db.conn().await;
            conn.execute_batch(&Self::open_sql(generation))
                .context("opening the GC sweep's late-reference journal")?;
        }
        Ok(Self {
            db: db.clone(),
            generation,
            open: true,
        })
    }

    /// Take everything journaled since the open or the previous drain, on a
    /// connection the caller already holds.
    pub(crate) fn drain_on(&self, conn: &Connection) -> Result<LateRefs> {
        let table = Self::table(self.generation);
        let mut late = LateRefs::default();
        {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT j.hash, j.record_id, c.schema, c.payload FROM temp.{table} j \
                     LEFT JOIN content c ON j.record_id IS NOT NULL AND c.id = j.record_id"
                ))
                .context("prepare the late-reference drain")?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, Option<Vec<u8>>>(0)?,
                        row.get::<_, Option<Vec<u8>>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<Vec<u8>>>(3)?,
                    ))
                })
                .context("query the late-reference journal")?;
            for row in rows {
                let (hash, record_id, schema, payload) =
                    row.context("read a late-reference row")?;
                if let Some(h) = hash.and_then(|h| <[u8; 32]>::try_from(h).ok()) {
                    late.hashes.insert(h);
                }
                // A record already gone again (schema NULL) names nothing.
                if let (Some(id), Some(schema)) = (
                    record_id.and_then(|id| <[u8; 32]>::try_from(id).ok()),
                    schema,
                ) {
                    late.records.push((id, schema, payload.unwrap_or_default()));
                }
            }
        }
        conn.execute(&format!("DELETE FROM temp.{table}"), [])
            .context("clear the late-reference journal")?;
        Ok(late)
    }

    /// [`Self::drain_on`], taking the connection for the call.
    pub(crate) async fn drain(&self) -> Result<LateRefs> {
        let conn = self.db.conn().await;
        self.drain_on(&conn)
    }

    /// Close on a connection the caller already holds.
    pub(crate) fn close_on(mut self, conn: &Connection) -> Result<()> {
        self.open = false;
        conn.execute_batch(&Self::close_sql(self.generation))
            .context("closing the GC sweep's late-reference journal")
    }

    /// Close, taking the connection for the call.
    pub(crate) async fn close(self) -> Result<()> {
        let db = self.db.clone();
        let conn = db.conn().await;
        self.close_on(&conn)
    }
}

impl Drop for LateReferenceJournal {
    fn drop(&mut self) {
        if !self.open {
            return;
        }
        // A sweep cancelled or failed with its journal open: close it off the
        // dropping task. With no runtime the process is ending, and the TEMP
        // objects end with its connection.
        let db = self.db.clone();
        let sql = Self::close_sql(self.generation);
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let conn = db.conn().await;
                if let Err(e) = conn.execute_batch(&sql) {
                    tracing::warn!(error = %e, "failed to close a dropped GC late-reference journal");
                }
            });
        }
    }
}
