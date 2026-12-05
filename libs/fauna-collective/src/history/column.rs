//! One column of a block (`collective.md` § The history, *Column*).
//!
//! The series index; a flags byte (bit 0 the class, bit 1 a presence map
//! follows, bits 2 to 4 the statistic, bits 5 to 7 zero); the payload length;
//! the presence map as alternating present/absent run lengths beginning with
//! present; then the values of the present cells: the first a signed varint,
//! the second its delta from the first, each later one the difference between
//! its delta and the delta before. A zero in that stream of differences is the
//! byte 0 followed by an unsigned varint of how many FURTHER zeros follow it.
//!
//! The zero run is read here as applying to every item after the first —
//! the second value's delta included — so that a value that never moves costs
//! its first varint and two bytes for the whole run, as the doc states.
//! Differences use wrapping 64-bit arithmetic, so every `i64` sequence round-
//! trips exactly.

use super::HistoryError;
use super::varint::{Reader, put_i, put_u};
use crate::measure::Class;

/// What a column's cells hold (bits 2 to 4 of the flags byte).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stat {
    /// The value at each cell (tier 0; a counter at every tier, its value at
    /// the cell's end).
    Value = 0,
    Min = 1,
    Max = 2,
    Sum = 3,
    /// The count of present seconds.
    Count = 4,
}

impl Stat {
    fn from_bits(b: u8) -> Result<Self, HistoryError> {
        Ok(match b {
            0 => Stat::Value,
            1 => Stat::Min,
            2 => Stat::Max,
            3 => Stat::Sum,
            4 => Stat::Count,
            _ => return Err(HistoryError::UnknownFlag),
        })
    }
}

/// One series' statistic over every cell of a block; `None` is absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub series: u64,
    pub class: Class,
    pub stat: Stat,
    pub cells: Vec<Option<i64>>,
}

impl Column {
    pub fn encode(&self, out: &mut Vec<u8>) {
        put_u(out, self.series);
        let any_absent = self.cells.iter().any(Option::is_none);
        let mut flags = (self.stat as u8) << 2;
        if self.class == Class::Counter {
            flags |= 1;
        }
        if any_absent {
            flags |= 2;
        }
        out.push(flags);
        let mut payload = Vec::new();
        if any_absent {
            let mut present = true;
            let mut run: u64 = 0;
            for c in &self.cells {
                if c.is_some() == present {
                    run += 1;
                } else {
                    put_u(&mut payload, run);
                    present = !present;
                    run = 1;
                }
            }
            put_u(&mut payload, run);
        }
        let values: Vec<i64> = self.cells.iter().flatten().copied().collect();
        encode_values(&values, &mut payload);
        put_u(out, payload.len() as u64);
        out.extend_from_slice(&payload);
    }

    pub fn decode(r: &mut Reader<'_>, cell_count: usize) -> Result<Self, HistoryError> {
        let series = r.u()?;
        let flags = r.byte()?;
        if flags & 0xe0 != 0 {
            return Err(HistoryError::UnknownFlag);
        }
        let class = if flags & 1 == 1 {
            Class::Counter
        } else {
            Class::Gauge
        };
        let stat = Stat::from_bits((flags >> 2) & 0x7)?;
        let len = usize::try_from(r.u()?).map_err(|_| HistoryError::Truncated)?;
        let mut p = Reader::new(r.take(len)?);
        let mut presence = vec![true; cell_count];
        if flags & 2 == 2 {
            let mut at = 0usize;
            let mut present = true;
            while at < cell_count {
                let run = usize::try_from(p.u()?).map_err(|_| HistoryError::Presence)?;
                let end = at.checked_add(run).ok_or(HistoryError::Presence)?;
                if end > cell_count {
                    return Err(HistoryError::Presence);
                }
                for slot in &mut presence[at..end] {
                    *slot = present;
                }
                at = end;
                present = !present;
            }
        }
        let n = presence.iter().filter(|p| **p).count();
        let values = decode_values(&mut p, n)?;
        if !p.is_empty() {
            return Err(HistoryError::Trailing);
        }
        let mut vi = values.into_iter();
        let cells = presence
            .into_iter()
            .map(|p| if p { vi.next() } else { None })
            .collect();
        Ok(Column {
            series,
            class,
            stat,
            cells,
        })
    }
}

fn encode_values(values: &[i64], out: &mut Vec<u8>) {
    let Some(&first) = values.first() else {
        return;
    };
    put_i(out, first);
    let mut items = Vec::with_capacity(values.len());
    let mut prev_delta = 0i64;
    for k in 1..values.len() {
        let delta = values[k].wrapping_sub(values[k - 1]);
        items.push(if k == 1 {
            delta
        } else {
            delta.wrapping_sub(prev_delta)
        });
        prev_delta = delta;
    }
    let mut k = 0;
    while k < items.len() {
        if items[k] == 0 {
            let mut further = 0u64;
            while k + 1 + (further as usize) < items.len() && items[k + 1 + further as usize] == 0 {
                further += 1;
            }
            out.push(0);
            put_u(out, further);
            k += 1 + further as usize;
        } else {
            put_i(out, items[k]);
            k += 1;
        }
    }
}

fn decode_values(r: &mut Reader<'_>, n: usize) -> Result<Vec<i64>, HistoryError> {
    let mut values = Vec::with_capacity(n);
    if n == 0 {
        return Ok(values);
    }
    values.push(r.i()?);
    let mut prev_delta = 0i64;
    let mut push = |item: i64, values: &mut Vec<i64>| {
        let delta = if values.len() == 1 {
            item
        } else {
            prev_delta.wrapping_add(item)
        };
        let last = *values.last().expect("first pushed");
        values.push(last.wrapping_add(delta));
        prev_delta = delta;
    };
    while values.len() < n {
        let u = r.u()?;
        if u == 0 {
            let further = r.u()?;
            let total = further.checked_add(1).ok_or(HistoryError::ZeroRun)?;
            if total > (n - values.len()) as u64 {
                return Err(HistoryError::ZeroRun);
            }
            for _ in 0..total {
                push(0, &mut values);
            }
        } else {
            push(super::varint::unzigzag(u), &mut values);
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn round(c: &Column) -> Column {
        let mut out = Vec::new();
        c.encode(&mut out);
        let mut r = Reader::new(&out);
        let back = Column::decode(&mut r, c.cells.len()).unwrap();
        assert!(r.is_empty());
        back
    }

    fn encoded_len(c: &Column) -> usize {
        let mut out = Vec::new();
        c.encode(&mut out);
        out.len()
    }

    #[test]
    fn a_still_value_costs_two_bytes_for_the_whole_run() {
        let c = Column {
            series: 3,
            class: Class::Gauge,
            stat: Stat::Value,
            cells: vec![Some(1_000); 600],
        };
        // index, flags, length, first value (2 bytes), zero byte, run count (2 bytes)
        let mut out = Vec::new();
        c.encode(&mut out);
        let mut values = Vec::new();
        encode_values(&vec![1_000i64; 600], &mut values);
        assert_eq!(values.len(), 2 + 1 + 2);
        assert_eq!(round(&c), c);
    }

    #[test]
    fn a_steady_rate_costs_two_bytes_after_its_first_delta() {
        let vals: Vec<i64> = (0..600).map(|k| 5_000 + 37 * k).collect();
        let mut out = Vec::new();
        encode_values(&vals, &mut out);
        // first (2 bytes) + delta 37 (1 byte) + zero byte + run 598 (2 bytes)
        assert_eq!(out.len(), 2 + 1 + 1 + 2);
    }

    #[test]
    fn presence_runs_begin_with_present() {
        let mut cells = vec![None; 10];
        cells[3] = Some(7);
        cells[4] = Some(8);
        let c = Column {
            series: 0,
            class: Class::Counter,
            stat: Stat::Value,
            cells,
        };
        assert_eq!(round(&c), c);
        let all_absent = Column {
            cells: vec![None; 600],
            ..c.clone()
        };
        assert_eq!(round(&all_absent), all_absent);
        assert!(encoded_len(&all_absent) <= 6);
    }

    #[test]
    fn refuses_unknown_flag_bits_and_overrun_zero_runs() {
        let c = Column {
            series: 1,
            class: Class::Gauge,
            stat: Stat::Value,
            cells: vec![Some(1); 4],
        };
        let mut out = Vec::new();
        c.encode(&mut out);
        let mut bad = out.clone();
        bad[1] |= 0x20;
        assert_eq!(
            Column::decode(&mut Reader::new(&bad), 4),
            Err(HistoryError::UnknownFlag)
        );
        let mut bad_stat = out.clone();
        bad_stat[1] |= 5 << 2;
        assert!(Column::decode(&mut Reader::new(&bad_stat), 4).is_err());
        // Read with fewer cells than written: the zero run overruns.
        assert!(Column::decode(&mut Reader::new(&out), 2).is_err());
    }

    proptest! {
        #[test]
        fn any_column_round_trips(
            cells in proptest::collection::vec(proptest::option::of(any::<i64>()), 0..700),
            series in any::<u64>(),
            counter in any::<bool>(),
            stat in 0u8..5,
        ) {
            let c = Column {
                series,
                class: if counter { Class::Counter } else { Class::Gauge },
                stat: Stat::from_bits(stat).unwrap(),
                cells,
            };
            prop_assert_eq!(round(&c), c);
        }

        #[test]
        fn small_nonzero_second_differences_cost_one_byte(
            start in -1_000_000i64..1_000_000,
            diffs in proptest::collection::vec((1i64..=63).prop_union(-63i64..=-1), 599),
        ) {
            let mut vals = vec![start];
            let mut delta = 0i64;
            for (k, d) in diffs.iter().enumerate() {
                delta = if k == 0 { *d } else { delta + d };
                vals.push(vals.last().unwrap() + delta);
            }
            let mut out = Vec::new();
            encode_values(&vals, &mut out);
            // first value at most 3 bytes; each later item one byte.
            prop_assert!(out.len() <= 3 + 599);
        }
    }

    /// The format's own cost of a LONE zero second difference: the byte 0 and
    /// a run count of 0, two bytes — so a series alternating a zero and a
    /// small non-zero second difference costs 1.5 bytes a value, above the
    /// one byte the doc's per-day ceiling assumes.
    #[test]
    fn a_lone_zero_difference_costs_two_bytes() {
        let mut vals = vec![0i64, 5];
        let mut delta = 5i64;
        for k in 0..598 {
            delta += if k % 2 == 0 { 0 } else { 1 };
            vals.push(vals.last().unwrap() + delta);
        }
        let mut out = Vec::new();
        encode_values(&vals, &mut out);
        assert_eq!(out.len(), 1 + 1 + 299 * 2 + 299);
    }
}
