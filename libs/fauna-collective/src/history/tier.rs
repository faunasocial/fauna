//! Tiers and the step-down (`collective.md` § The history, *Step-down*;
//! § The record's entries, the `tiers` parameter).
//!
//! A higher tier's block is built when the lower blocks under it are sealed;
//! a tier's step is a whole multiple of the one below. A counter keeps one
//! column, its value at the cell's end; a gauge keeps four: minimum, maximum,
//! sum and the count of present seconds. A lower block is deleted only when
//! its tier's keep has passed and the block above it exists.

use std::collections::BTreeMap;

use super::HistoryError;
use super::block::{Block, CELLS};
use super::column::{Column, Stat};
use crate::measure::Class;

/// One tier: its step and how long its blocks are kept, both in seconds; a
/// keep of 0 is for good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tier {
    pub step_s: u64,
    pub keep_s: u64,
}

/// The component's default tiers: one second for 7 days, ten seconds for 90,
/// a minute for good.
pub const DEFAULT_TIERS: [Tier; 3] = [
    Tier {
        step_s: 1,
        keep_s: 604_800,
    },
    Tier {
        step_s: 10,
        keep_s: 7_776_000,
    },
    Tier {
        step_s: 60,
        keep_s: 0,
    },
];

/// Refuses a tier list whose first step is not one second or whose steps are
/// not each a whole multiple of the one below.
pub fn check_tiers(tiers: &[Tier]) -> Result<(), HistoryError> {
    let Some(first) = tiers.first() else {
        return Err(HistoryError::Tiers);
    };
    if first.step_s != 1 {
        return Err(HistoryError::Tiers);
    }
    for w in tiers.windows(2) {
        if w[1].step_s <= w[0].step_s || !w[1].step_s.is_multiple_of(w[0].step_s) {
            return Err(HistoryError::Tiers);
        }
    }
    Ok(())
}

/// The start of the block of a tier with step `step_s` that holds second `t`.
pub fn block_start(step_s: u64, t: u64) -> u64 {
    let span = step_s.saturating_mul(CELLS);
    t - t % span
}

/// Whether a block of a tier with `keep_s` starting at `start_s` and spanning
/// `span_s` may be deleted at `now_s`, given whether the block above it exists.
pub fn may_delete(keep_s: u64, start_s: u64, span_s: u64, now_s: u64, above_exists: bool) -> bool {
    keep_s != 0 && above_exists && now_s >= start_s.saturating_add(span_s).saturating_add(keep_s)
}

/// Per series of a lower block, its statistics at one lower cell.
#[derive(Clone, Copy, Default)]
struct Acc {
    min: Option<i64>,
    max: Option<i64>,
    sum: i64,
    count: i64,
    last: Option<i64>,
}

/// Builds the block of step `step_s` starting at `start_s` from the sealed
/// lower blocks under it (all of one node and one table, of one lower step
/// that divides `step_s`). Cells no lower block covers are absent.
pub fn step_down(lower: &[Block], step_s: u64, start_s: u64) -> Result<Block, HistoryError> {
    let first = lower.first().ok_or(HistoryError::Shape)?;
    let low = first.step_s;
    if low == 0
        || !step_s.is_multiple_of(low)
        || step_s <= low
        || !start_s.is_multiple_of(step_s.saturating_mul(CELLS))
    {
        return Err(HistoryError::Tiers);
    }
    let mut classes: BTreeMap<u64, Class> = BTreeMap::new();
    // series -> per higher cell accumulation
    let mut acc: BTreeMap<u64, Vec<Acc>> = BTreeMap::new();
    for b in lower {
        if b.node != first.node || b.step_s != low || b.table != first.table {
            return Err(HistoryError::Shape);
        }
        let by_series = group(b);
        for (series, cols) in by_series {
            let class = cols.class;
            classes.insert(series, class);
            let cells = acc
                .entry(series)
                .or_insert_with(|| vec![Acc::default(); CELLS as usize]);
            for k in 0..b.cell_count {
                let t = b.cell_time(k);
                if t < start_s {
                    continue;
                }
                let hk = (t - start_s) / step_s;
                if hk >= CELLS {
                    continue;
                }
                let a = &mut cells[hk as usize];
                let k = k as usize;
                match class {
                    Class::Counter => {
                        if let Some(v) = cols.value.and_then(|c| c.cells[k]) {
                            a.last = Some(v);
                        }
                    }
                    Class::Gauge => {
                        let (mn, mx, sm, ct) = match cols.value {
                            Some(c) => match c.cells[k] {
                                Some(v) => (Some(v), Some(v), v, 1),
                                None => (None, None, 0, 0),
                            },
                            None => (
                                cols.min.and_then(|c| c.cells[k]),
                                cols.max.and_then(|c| c.cells[k]),
                                cols.sum.and_then(|c| c.cells[k]).unwrap_or(0),
                                cols.count.and_then(|c| c.cells[k]).unwrap_or(0),
                            ),
                        };
                        if ct > 0 {
                            if let Some(m) = mn {
                                a.min = Some(a.min.map_or(m, |x| x.min(m)));
                            }
                            if let Some(m) = mx {
                                a.max = Some(a.max.map_or(m, |x| x.max(m)));
                            }
                            a.sum = a.sum.saturating_add(sm);
                            a.count = a.count.saturating_add(ct);
                        }
                    }
                }
            }
        }
    }
    let mut columns = Vec::new();
    for (series, cells) in acc {
        let class = classes[&series];
        match class {
            Class::Counter => columns.push(Column {
                series,
                class,
                stat: Stat::Value,
                cells: cells.iter().map(|a| a.last).collect(),
            }),
            Class::Gauge => {
                let present = |a: &Acc| a.count > 0;
                columns.push(Column {
                    series,
                    class,
                    stat: Stat::Min,
                    cells: cells.iter().map(|a| a.min.filter(|_| present(a))).collect(),
                });
                columns.push(Column {
                    series,
                    class,
                    stat: Stat::Max,
                    cells: cells.iter().map(|a| a.max.filter(|_| present(a))).collect(),
                });
                columns.push(Column {
                    series,
                    class,
                    stat: Stat::Sum,
                    cells: cells.iter().map(|a| present(a).then_some(a.sum)).collect(),
                });
                columns.push(Column {
                    series,
                    class,
                    stat: Stat::Count,
                    cells: cells
                        .iter()
                        .map(|a| present(a).then_some(a.count))
                        .collect(),
                });
            }
        }
    }
    Ok(Block {
        node: first.node,
        step_s,
        start_s,
        table: first.table,
        columns,
        cell_count: CELLS,
    })
}

struct Cols<'a> {
    class: Class,
    value: Option<&'a Column>,
    min: Option<&'a Column>,
    max: Option<&'a Column>,
    sum: Option<&'a Column>,
    count: Option<&'a Column>,
}

fn group(b: &Block) -> BTreeMap<u64, Cols<'_>> {
    let mut out: BTreeMap<u64, Cols<'_>> = BTreeMap::new();
    for c in &b.columns {
        let e = out.entry(c.series).or_insert(Cols {
            class: c.class,
            value: None,
            min: None,
            max: None,
            sum: None,
            count: None,
        });
        match c.stat {
            Stat::Value => e.value = Some(c),
            Stat::Min => e.min = Some(c),
            Stat::Max => e.max = Some(c),
            Stat::Sum => e.sum = Some(c),
            Stat::Count => e.count = Some(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fauna_cbor::Cid;

    fn tier0(start: u64, f: impl Fn(u64) -> (Option<i64>, Option<i64>)) -> Block {
        let (c, g): (Vec<_>, Vec<_>) = (0..CELLS).map(|k| f(start + k)).unzip();
        Block {
            node: [1; 32],
            step_s: 1,
            start_s: start,
            table: Cid::of_dag_cbor(b"\x80"),
            cell_count: CELLS,
            columns: vec![
                Column {
                    series: 0,
                    class: Class::Counter,
                    stat: Stat::Value,
                    cells: c,
                },
                Column {
                    series: 1,
                    class: Class::Gauge,
                    stat: Stat::Value,
                    cells: g,
                },
            ],
        }
    }

    #[test]
    fn default_tiers_are_valid_and_steps_must_divide() {
        check_tiers(&DEFAULT_TIERS).unwrap();
        assert!(
            check_tiers(&[
                Tier {
                    step_s: 1,
                    keep_s: 1
                },
                Tier {
                    step_s: 15,
                    keep_s: 1
                },
                Tier {
                    step_s: 40,
                    keep_s: 0
                }
            ])
            .is_err()
        );
        assert_eq!(block_start(1, 1_200 + 17), 1_200);
        assert_eq!(block_start(10, 6_000 * 3 + 5), 18_000);
    }

    #[test]
    fn ten_one_second_blocks_step_down_to_one_ten_second_block() {
        let lower: Vec<Block> = (0..10)
            .map(|b| {
                tier0(b * 600, |t| {
                    let gauge = (t % 10 != 9).then_some((t % 10) as i64);
                    (Some(t as i64 * 3), gauge)
                })
            })
            .collect();
        let up = step_down(&lower, 10, 0).unwrap();
        assert_eq!(up.columns.len(), 1 + 4);
        let counter = up.column(0, Stat::Value).unwrap();
        // value at the cell's end: second 10k + 9
        assert_eq!(counter.cells[0], Some(27));
        assert_eq!(counter.cells[599], Some(5_999 * 3));
        assert_eq!(up.column(1, Stat::Min).unwrap().cells[5], Some(0));
        assert_eq!(up.column(1, Stat::Max).unwrap().cells[5], Some(8));
        assert_eq!(up.column(1, Stat::Sum).unwrap().cells[5], Some(36));
        assert_eq!(up.column(1, Stat::Count).unwrap().cells[5], Some(9));
        // The higher block encodes and decodes.
        assert_eq!(Block::decode(&up.encode().unwrap()).unwrap(), up);

        // And steps down again, from four-column gauges.
        let up60 = step_down(&[up], 60, 0).unwrap();
        assert_eq!(up60.column(1, Stat::Count).unwrap().cells[0], Some(54));
        assert_eq!(up60.column(1, Stat::Sum).unwrap().cells[0], Some(216));
        assert_eq!(up60.column(1, Stat::Max).unwrap().cells[0], Some(8));
        assert_eq!(up60.column(0, Stat::Value).unwrap().cells[0], Some(59 * 3));
        // Cells beyond the lower blocks (6 000 s = 100 minute cells) are absent.
        assert_eq!(
            up60.column(0, Stat::Value).unwrap().cells[99],
            Some(5_999 * 3)
        );
        assert_eq!(up60.column(0, Stat::Value).unwrap().cells[100], None);
    }

    #[test]
    fn a_lower_block_goes_only_after_its_keep_and_the_block_above() {
        assert!(!may_delete(604_800, 0, 600, 604_800 + 600, false));
        assert!(may_delete(604_800, 0, 600, 604_800 + 600, true));
        assert!(!may_delete(604_800, 0, 600, 604_800 + 599, true));
        assert!(!may_delete(0, 0, 600, u64::MAX, true));
    }
}
