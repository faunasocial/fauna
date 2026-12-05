//! A block: fixed-grid integer columns with no timestamp stored
//! (`collective.md` § The history, *Block*).
//!
//! `FCH1`; the version byte 1; the node (32 bytes); the step in seconds, the
//! start in Unix seconds and the cell count as unsigned varints; the address of
//! the series table (36 bytes); the column count; the columns, by series index
//! then statistic; then the BLAKE3-256 digest of everything before it.

use fauna_cbor::Cid;

use super::HistoryError;
use super::column::Column;
use super::varint::{Reader, put_u};

pub const MAGIC: &[u8; 4] = b"FCH1";
pub const VERSION: u8 = 1;
/// Cells in a block, at every tier.
pub const CELLS: u64 = 600;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub node: [u8; 32],
    pub step_s: u64,
    pub start_s: u64,
    pub table: Cid,
    /// Sorted by series index then statistic; every column holds
    /// `cell_count` cells.
    pub columns: Vec<Column>,
    pub cell_count: u64,
}

impl Block {
    /// The time of cell `k`: the block's start plus its index times the step.
    pub fn cell_time(&self, k: u64) -> u64 {
        self.start_s.saturating_add(k.saturating_mul(self.step_s))
    }

    pub fn encode(&self) -> Result<Vec<u8>, HistoryError> {
        self.check_shape()?;
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        out.extend_from_slice(&self.node);
        put_u(&mut out, self.step_s);
        put_u(&mut out, self.start_s);
        put_u(&mut out, self.cell_count);
        out.extend_from_slice(self.table.as_bytes());
        put_u(&mut out, self.columns.len() as u64);
        for c in &self.columns {
            c.encode(&mut out);
        }
        let digest = blake3::hash(&out);
        out.extend_from_slice(digest.as_bytes());
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, HistoryError> {
        if bytes.len() < 32 {
            return Err(HistoryError::Truncated);
        }
        let (body, digest) = bytes.split_at(bytes.len() - 32);
        if blake3::hash(body).as_bytes() != digest {
            return Err(HistoryError::Digest);
        }
        let mut r = Reader::new(body);
        if r.take(4)? != MAGIC {
            return Err(HistoryError::Magic);
        }
        if r.byte()? != VERSION {
            return Err(HistoryError::Version);
        }
        let node: [u8; 32] = r.take(32)?.try_into().expect("32 bytes");
        let step_s = r.u()?;
        let start_s = r.u()?;
        let cell_count = r.u()?;
        if cell_count > CELLS {
            return Err(HistoryError::Shape);
        }
        let table_bytes: [u8; 36] = r.take(36)?.try_into().expect("36 bytes");
        let table = Cid::from_bytes(table_bytes).map_err(|_| HistoryError::Table)?;
        let n = r.u()?;
        let mut columns = Vec::new();
        for _ in 0..n {
            columns.push(Column::decode(&mut r, cell_count as usize)?);
        }
        if !r.is_empty() {
            return Err(HistoryError::Trailing);
        }
        let block = Block {
            node,
            step_s,
            start_s,
            table,
            columns,
            cell_count,
        };
        block.check_shape()?;
        Ok(block)
    }

    fn check_shape(&self) -> Result<(), HistoryError> {
        if self.step_s == 0 || self.cell_count > CELLS {
            return Err(HistoryError::Shape);
        }
        for c in &self.columns {
            if c.cells.len() as u64 != self.cell_count {
                return Err(HistoryError::Shape);
            }
        }
        for w in self.columns.windows(2) {
            if (w[0].series, w[0].stat) >= (w[1].series, w[1].stat) {
                return Err(HistoryError::Order);
            }
        }
        Ok(())
    }

    /// The column of `series` holding `stat`, if any.
    pub fn column(&self, series: u64, stat: super::Stat) -> Option<&Column> {
        self.columns
            .iter()
            .find(|c| c.series == series && c.stat == stat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Stat;
    use crate::measure::Class;

    fn sample() -> Block {
        Block {
            node: [7; 32],
            step_s: 1,
            start_s: 1_790_000_400,
            table: Cid::of_dag_cbor(b"\x80"),
            cell_count: CELLS,
            columns: vec![
                Column {
                    series: 0,
                    class: Class::Counter,
                    stat: Stat::Value,
                    cells: (0..600).map(|k| Some(k * 1000)).collect(),
                },
                Column {
                    series: 1,
                    class: Class::Gauge,
                    stat: Stat::Value,
                    cells: (0..600).map(|k| (k % 7 != 0).then_some(k % 13)).collect(),
                },
            ],
        }
    }

    #[test]
    fn round_trips_and_lays_out_the_header() {
        let b = sample();
        let bytes = b.encode().unwrap();
        assert_eq!(&bytes[..4], b"FCH1");
        assert_eq!(bytes[4], 1);
        assert_eq!(&bytes[5..37], &[7; 32]);
        assert_eq!(Block::decode(&bytes).unwrap(), b);
        assert_eq!(b.cell_time(599), 1_790_000_400 + 599);
    }

    #[test]
    fn refused_whole_on_digest_version_or_flag() {
        let bytes = sample().encode().unwrap();
        let mut flipped = bytes.clone();
        flipped[40] ^= 1;
        assert_eq!(Block::decode(&flipped), Err(HistoryError::Digest));

        let reseal = |mut body: Vec<u8>| {
            body.truncate(body.len() - 32);
            let d = blake3::hash(&body);
            body.extend_from_slice(d.as_bytes());
            body
        };
        let mut v2 = bytes.clone();
        v2[4] = 2;
        assert_eq!(Block::decode(&reseal(v2)), Err(HistoryError::Version));
    }

    #[test]
    fn refuses_unsorted_columns() {
        let mut b = sample();
        b.columns.swap(0, 1);
        assert_eq!(b.encode(), Err(HistoryError::Order));
    }
}
