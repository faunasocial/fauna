//! The history: fixed-grid blocks of integer columns, with no timestamp
//! stored (`collective.md` § The history).
//!
//! The codec is the crate's own — integer arithmetic and the BLAKE3 hash the
//! workspace already carries; no compression or varint crate.

pub mod block;
pub mod column;
pub mod journal;
pub mod tier;
pub mod varint;

use std::collections::BTreeMap;

use fauna_cbor::Cid;

pub use block::{Block, CELLS};
pub use column::{Column, Stat};
pub use journal::OpenBlock;
pub use tier::{DEFAULT_TIERS, Tier, step_down};

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HistoryError {
    #[error("history bytes end early")]
    Truncated,
    #[error("a varint is overlong or not in its shortest form")]
    Varint,
    #[error("a block's digest does not match")]
    Digest,
    #[error("not an FCH1 block")]
    Magic,
    #[error("unknown block version")]
    Version,
    #[error("unknown flag bit or statistic")]
    UnknownFlag,
    #[error("presence runs do not cover the block's cells")]
    Presence,
    #[error("a zero run overruns the column's values")]
    ZeroRun,
    #[error("bytes left over after a column or block")]
    Trailing,
    #[error("block shape is invalid")]
    Shape,
    #[error("columns not sorted by series then statistic")]
    Order,
    #[error("series table address is not a content address")]
    Table,
    #[error("tier steps invalid")]
    Tiers,
}

/// A block's key in the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockKey {
    pub node: [u8; 32],
    pub tier: u8,
    pub start_s: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("history store failed: {0}")]
pub struct StoreError(pub String);

/// Where a node keeps its history. Every host gives it durable storage — a
/// directory on a file system for a nest, a desktop, a phone and the
/// maintainers' machines; in a browser the origin's private file system from
/// the web build's worker. No host keeps the history in memory only.
pub trait HistoryStore {
    fn put(&mut self, key: BlockKey, bytes: &[u8]) -> Result<(), StoreError>;
    fn get(&self, key: BlockKey) -> Result<Option<Vec<u8>>, StoreError>;
    /// The starts of the node's blocks of one tier, ascending.
    fn list(&self, node: [u8; 32], tier: u8) -> Result<Vec<u64>, StoreError>;
    fn delete(&mut self, key: BlockKey) -> Result<(), StoreError>;
    fn put_table(&mut self, address: Cid, bytes: &[u8]) -> Result<(), StoreError>;
    fn get_table(&self, address: Cid) -> Result<Option<Vec<u8>>, StoreError>;
}

/// An in-memory store, for tests only: the doc forbids a host from keeping
/// its history in memory alone.
#[derive(Default)]
pub struct TestHistoryStore {
    pub blocks: BTreeMap<BlockKey, Vec<u8>>,
    pub tables: BTreeMap<[u8; 36], Vec<u8>>,
}

impl HistoryStore for TestHistoryStore {
    fn put(&mut self, key: BlockKey, bytes: &[u8]) -> Result<(), StoreError> {
        self.blocks.insert(key, bytes.to_vec());
        Ok(())
    }
    fn get(&self, key: BlockKey) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.blocks.get(&key).cloned())
    }
    fn list(&self, node: [u8; 32], tier: u8) -> Result<Vec<u64>, StoreError> {
        Ok(self
            .blocks
            .keys()
            .filter(|k| k.node == node && k.tier == tier)
            .map(|k| k.start_s)
            .collect())
    }
    fn delete(&mut self, key: BlockKey) -> Result<(), StoreError> {
        self.blocks.remove(&key);
        Ok(())
    }
    fn put_table(&mut self, address: Cid, bytes: &[u8]) -> Result<(), StoreError> {
        self.tables.insert(*address.as_bytes(), bytes.to_vec());
        Ok(())
    }
    fn get_table(&self, address: Cid) -> Result<Option<Vec<u8>>, StoreError> {
        Ok(self.tables.get(address.as_bytes()).cloned())
    }
}

/// Reads one series' cells over `[from_s, until_s)` at one tier from the
/// store: `(cell time, value)` for every present cell, in time order.
pub fn range(
    store: &dyn HistoryStore,
    node: [u8; 32],
    tier: u8,
    series: u64,
    stat: Stat,
    from_s: u64,
    until_s: u64,
) -> Result<Vec<(u64, i64)>, StoreError> {
    let mut out = Vec::new();
    for start in store.list(node, tier)? {
        let Some(bytes) = store.get(BlockKey {
            node,
            tier,
            start_s: start,
        })?
        else {
            continue;
        };
        let block = Block::decode(&bytes).map_err(|e| StoreError(e.to_string()))?;
        let end = block.cell_time(block.cell_count);
        if end <= from_s || block.start_s >= until_s {
            continue;
        }
        if let Some(col) = block.column(series, stat) {
            for (k, v) in col.cells.iter().enumerate() {
                let t = block.cell_time(k as u64);
                if let Some(v) = v
                    && t >= from_s
                    && t < until_s
                {
                    out.push((t, *v));
                }
            }
        }
    }
    Ok(out)
}
