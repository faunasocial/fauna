//! The open block (`collective.md` § The history, *The open block*).
//!
//! Held in memory and journalled each second as `(series index, value)`
//! varint pairs, so a crash loses at most the second in flight. One journal
//! record is the cell's index in the block (unsigned varint), the pair count
//! (unsigned varint), then the pairs (the index unsigned, the value signed):
//! the cell index is what lets a replay put each second back in its cell.

use std::collections::BTreeMap;

use fauna_cbor::Cid;

use super::HistoryError;
use super::block::{Block, CELLS};
use super::column::{Column, Stat};
use super::varint::{Reader, put_i, put_u};
use crate::measure::Class;

/// The tier-0 block being filled, one cell a second.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenBlock {
    pub node: [u8; 32],
    pub start_s: u64,
    pub table: Cid,
    /// series index -> (class, one slot per cell)
    cells: BTreeMap<u64, (Class, Vec<Option<i64>>)>,
}

impl OpenBlock {
    pub fn new(node: [u8; 32], start_s: u64, table: Cid) -> Self {
        Self {
            node,
            start_s,
            table,
            cells: BTreeMap::new(),
        }
    }

    /// Whether second `t` lies in this block.
    pub fn holds(&self, t: u64) -> bool {
        t >= self.start_s && t - self.start_s < CELLS
    }

    /// Records the values of second `t` and returns the journal record to
    /// append. `classes` gives each index's class.
    pub fn record(
        &mut self,
        t: u64,
        values: &[(u64, i64)],
        class_of: impl Fn(u64) -> Class,
    ) -> Result<Vec<u8>, HistoryError> {
        if !self.holds(t) {
            return Err(HistoryError::Shape);
        }
        let k = t - self.start_s;
        let mut rec = Vec::new();
        put_u(&mut rec, k);
        put_u(&mut rec, values.len() as u64);
        for &(i, v) in values {
            put_u(&mut rec, i);
            put_i(&mut rec, v);
            self.set(k, i, v, class_of(i));
        }
        Ok(rec)
    }

    fn set(&mut self, k: u64, i: u64, v: i64, class: Class) {
        let e = self
            .cells
            .entry(i)
            .or_insert_with(|| (class, vec![None; CELLS as usize]));
        e.1[k as usize] = Some(v);
    }

    /// Rebuilds the open block from its journal; a record cut short by a crash
    /// at the end is dropped, any other damage refused.
    pub fn replay(
        node: [u8; 32],
        start_s: u64,
        table: Cid,
        journal: &[u8],
        class_of: impl Fn(u64) -> Class,
    ) -> Result<Self, HistoryError> {
        let mut ob = Self::new(node, start_s, table);
        let mut r = Reader::new(journal);
        while !r.is_empty() {
            let mut pending = Vec::new();
            let parsed = (|| -> Result<u64, HistoryError> {
                let k = r.u()?;
                let n = r.u()?;
                for _ in 0..n {
                    pending.push((r.u()?, r.i()?));
                }
                Ok(k)
            })();
            match parsed {
                Ok(k) if k < CELLS => {
                    for (i, v) in pending {
                        ob.set(k, i, v, class_of(i));
                    }
                }
                Ok(_) => return Err(HistoryError::Shape),
                Err(HistoryError::Truncated) => break,
                Err(e) => return Err(e),
            }
        }
        Ok(ob)
    }

    /// Seals the block: one value column per series.
    pub fn seal(&self) -> Block {
        Block {
            node: self.node,
            step_s: 1,
            start_s: self.start_s,
            table: self.table,
            cell_count: CELLS,
            columns: self
                .cells
                .iter()
                .map(|(&series, (class, cells))| Column {
                    series,
                    class: *class,
                    stat: Stat::Value,
                    cells: cells.clone(),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class_of(i: u64) -> Class {
        if i == 0 { Class::Counter } else { Class::Gauge }
    }

    #[test]
    fn journal_replays_to_the_same_block_and_drops_a_torn_tail() {
        let table = Cid::of_dag_cbor(b"\x80");
        let mut ob = OpenBlock::new([2; 32], 6_000, table);
        let mut journal = Vec::new();
        for t in 6_000..6_100u64 {
            let rec = ob
                .record(t, &[(0, t as i64 * 10), (1, (t % 3) as i64)], class_of)
                .unwrap();
            journal.extend_from_slice(&rec);
        }
        let back = OpenBlock::replay([2; 32], 6_000, table, &journal, class_of).unwrap();
        assert_eq!(back, ob);
        let torn = &journal[..journal.len() - 1];
        let partial = OpenBlock::replay([2; 32], 6_000, table, torn, class_of).unwrap();
        assert_eq!(partial.seal().columns[0].cells[99], None);
        assert_eq!(partial.seal().columns[0].cells[98], Some(60_980));
        let sealed = ob.seal();
        assert_eq!(Block::decode(&sealed.encode().unwrap()).unwrap(), sealed);
        assert!(ob.record(6_600, &[], class_of).is_err());
    }
}
