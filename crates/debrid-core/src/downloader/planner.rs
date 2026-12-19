//! Dynamic segmentation & work-stealing planner inspired by Mister Download Manager (MDM) / IDM.
//!
//! Pure in-memory byte-interval scheduler (no I/O):
//! - Maintains contiguous half-open byte intervals `[start, end)` strictly tiling `[0, size)`.
//! - Tracks `cursor` (bytes durably written to disk) separately from `reserved` (bytes claimed
//!   by an active worker for writing) so dynamic splits NEVER cut into in-flight writes.
//! - On fresh start or resume with more connections, `spread(n)` distributes remaining unclaimed
//!   bytes across `n` 4096-byte-aligned pieces.
//! - When a worker finishes early, `assign` grabs any unassigned unfinished segment first, or
//!   dynamically splits the largest active remaining segment in half so speed stays maxed out.

use serde::{Deserialize, Serialize};

use crate::models::SegmentProgress;

pub type WorkerId = u32;

/// Split points are aligned down to 4 KiB boundaries whenever possible.
const ALIGN: u64 = 4096;

/// Persisted half-open byte interval `[start, end)` where `[start, cursor)` is durably on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSegment {
    pub start: u64,
    pub cursor: u64,
    pub end: u64,
}

impl SavedSegment {
    pub fn downloaded(&self) -> u64 {
        self.cursor.saturating_sub(self.start)
    }

    pub fn total(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: u64,
    /// `[start, cursor)` has been written to disk.
    pub cursor: u64,
    /// `[cursor, reserved)` is claimed by the owning worker and being written.
    pub reserved: u64,
    /// Exclusive upper bound; shrinks downward if split by work-stealing.
    pub end: u64,
    pub worker: Option<WorkerId>,
}

impl Segment {
    pub fn unclaimed(&self) -> u64 {
        self.end.saturating_sub(self.reserved)
    }
}

/// Work assignment `[from, to)` for a worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assignment {
    pub from: u64,
    pub to: u64,
    /// Number of bytes already on disk immediately before `from` (used for MDM-style overlap check).
    pub written: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Claim {
    /// Worker may write `n` bytes starting at `pos` (`0` means the segment's end shrank to `pos`).
    Granted(u64),
    /// Worker no longer owns this position.
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidState;

#[derive(Clone, Debug)]
pub struct Planner {
    size: u64,
    min_split: u64,
    segs: Vec<Segment>,
}

impl Planner {
    /// Creates a fresh planner covering `[0, size)`.
    pub fn new(size: u64, min_split: u64) -> Self {
        let segs = if size == 0 {
            Vec::new()
        } else {
            vec![fresh(0, size, None)]
        };
        Self {
            size,
            min_split: min_split.max(1),
            segs,
        }
    }

    /// Restores a planner from saved segments. Fails if segments don't strictly tile `[0, size)`.
    pub fn resume(size: u64, min_split: u64, saved: &[SavedSegment]) -> Result<Self, InvalidState> {
        if size == 0 {
            return if saved.is_empty() {
                Ok(Self::new(0, min_split))
            } else {
                Err(InvalidState)
            };
        }
        let mut expect = 0u64;
        for s in saved {
            if s.start != expect || s.cursor < s.start || s.cursor > s.end || s.end <= s.start {
                return Err(InvalidState);
            }
            expect = s.end;
        }
        if expect != size {
            return Err(InvalidState);
        }

        let segs = saved
            .iter()
            .map(|s| Segment {
                start: s.start,
                cursor: s.cursor,
                reserved: s.cursor,
                end: s.end,
                worker: None,
            })
            .collect();

        Ok(Self {
            size,
            min_split: min_split.max(1),
            segs,
        })
    }

    /// Distributes unclaimed byte ranges across up to `n` proportional pieces up front
    /// (both on fresh starts and on resume when fewer open segments exist than connections).
    pub fn spread(&mut self, n: usize) {
        let n = n.max(1) as u64;
        if self.segs.iter().filter(|s| s.worker.is_some()).count() > 1 {
            return;
        }
        let mut pieces: Vec<u64> = self
            .segs
            .iter()
            .map(|s| u64::from(s.unclaimed() > 0))
            .collect();
        let mut given: u64 = pieces.iter().sum();
        if given == 0 || given >= n {
            return;
        }

        while given < n {
            let next = self
                .segs
                .iter()
                .zip(&pieces)
                .enumerate()
                .filter(|(_, (_, k))| **k > 0)
                .map(|(i, (s, k))| (i, s.unclaimed() / (k + 1)))
                .max_by_key(|&(i, piece)| (piece, std::cmp::Reverse(i)));

            match next {
                Some((i, piece)) if piece >= self.min_split => pieces[i] += 1,
                _ => break,
            }
            given += 1;
        }

        let mut out = Vec::with_capacity(self.segs.len() + given as usize);
        for (s, &k) in self.segs.iter().zip(&pieces) {
            let split_points = cuts(s.reserved, s.end, k);
            let Some(&first_end) = split_points.first() else {
                out.push(*s);
                continue;
            };
            out.push(Segment {
                end: first_end,
                ..*s
            });
            for (j, &start) in split_points.iter().enumerate() {
                let end = split_points.get(j + 1).copied().unwrap_or(s.end);
                out.push(fresh(start, end, None));
            }
        }
        self.segs = out;
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn downloaded(&self) -> u64 {
        self.segs
            .iter()
            .map(|s| s.cursor.saturating_sub(s.start))
            .sum()
    }

    pub fn is_complete(&self) -> bool {
        self.segs.iter().all(|s| s.cursor == s.end)
    }

    pub fn active_workers(&self) -> usize {
        self.segs.iter().filter(|s| s.worker.is_some()).count()
    }

    /// Exports only durably committed byte positions (`cursor`), safe to write to disk after `sync_data()`.
    pub fn save(&self) -> Vec<SavedSegment> {
        self.segs
            .iter()
            .map(|s| SavedSegment {
                start: s.start,
                cursor: s.cursor,
                end: s.end,
            })
            .collect()
    }

    /// Converts current planner state into UI-friendly inclusive `SegmentProgress` entries.
    pub fn to_segment_progress(&self) -> Vec<SegmentProgress> {
        self.segs
            .iter()
            .enumerate()
            .filter(|(_, s)| s.end > s.start)
            .map(|(idx, s)| SegmentProgress {
                index: idx,
                start: s.start,
                end: s.end - 1,
                downloaded: s.cursor.saturating_sub(s.start),
                done: s.cursor >= s.end,
            })
            .collect()
    }

    /// Assigns work to `worker`:
    /// 1. First picks an unassigned unfinished segment (preferring the one continuing from `after`).
    /// 2. Otherwise steals the upper half of the largest remaining active segment if `half >= min_split`.
    pub fn assign(&mut self, worker: WorkerId, after: Option<u64>) -> Option<Assignment> {
        self.release(worker);

        let is_open = |s: &Segment| s.worker.is_none() && s.unclaimed() > 0;
        let pick = self
            .segs
            .iter()
            .position(|s| is_open(s) && Some(s.start) == after)
            .or_else(|| self.segs.iter().position(is_open));

        if let Some(i) = pick {
            return Some(self.give(i, worker));
        }

        // Dynamic work-stealing: split largest remaining active segment in half
        let (i, seg) = self
            .segs
            .iter()
            .enumerate()
            .filter(|(_, s)| s.unclaimed() >= self.min_split.saturating_mul(2))
            .max_by_key(|(i, s)| (s.unclaimed(), std::cmp::Reverse(*i)))?;

        let half = seg.unclaimed() / 2;
        if half < self.min_split {
            return None;
        }
        let mut mid = seg.reserved + half;
        let aligned = mid - (mid % ALIGN);
        if aligned >= seg.reserved + self.min_split && aligned < seg.end {
            mid = aligned;
        }
        Some(self.split_at(i, mid, worker))
    }

    /// Claims up to `len` bytes starting at `pos` before writing them to disk.
    pub fn claim(&mut self, worker: WorkerId, pos: u64, len: u64) -> Claim {
        let Some(s) = self.segs.iter_mut().find(|s| s.worker == Some(worker)) else {
            return Claim::Lost;
        };
        if pos != s.reserved {
            return Claim::Lost;
        }
        let n = len.min(s.unclaimed());
        s.reserved += n;
        Claim::Granted(n)
    }

    /// Marks bytes up to `upto` as written to disk. Returns `Some(end)` if the segment is complete.
    pub fn commit(&mut self, worker: WorkerId, upto: u64) -> Option<u64> {
        let s = self.segs.iter_mut().find(|s| s.worker == Some(worker))?;
        s.cursor = upto.clamp(s.cursor, s.reserved);
        if s.cursor < s.end {
            return None;
        }
        s.worker = None;
        Some(s.end)
    }

    /// Releases a worker's segment, dropping any uncommitted `reserved` bytes so they will be re-fetched.
    pub fn release(&mut self, worker: WorkerId) {
        if let Some(s) = self.segs.iter_mut().find(|s| s.worker == Some(worker)) {
            s.worker = None;
            s.reserved = s.cursor;
        }
    }

    fn give(&mut self, i: usize, worker: WorkerId) -> Assignment {
        let s = &mut self.segs[i];
        s.worker = Some(worker);
        s.reserved = s.cursor;
        Assignment {
            from: s.cursor,
            to: s.end,
            written: s.cursor.saturating_sub(s.start),
        }
    }

    fn split_at(&mut self, i: usize, mid: u64, worker: WorkerId) -> Assignment {
        let end = self.segs[i].end;
        self.segs[i].end = mid;
        self.segs.insert(i + 1, fresh(mid, end, Some(worker)));
        Assignment {
            from: mid,
            to: end,
            written: 0,
        }
    }
}

fn fresh(start: u64, end: u64, worker: Option<WorkerId>) -> Segment {
    Segment {
        start,
        cursor: start,
        reserved: start,
        end,
        worker,
    }
}

fn cuts(from: u64, end: u64, k: u64) -> Vec<u64> {
    if k < 2 || end <= from {
        return Vec::new();
    }
    let piece = (end - from) / k;
    if piece == 0 {
        return Vec::new();
    }
    let mut points: Vec<u64> = (1..k)
        .map(|i| {
            let at = from + i * piece;
            let aligned = at - (at % ALIGN);
            if aligned > from + (i - 1) * piece && aligned < end {
                aligned
            } else {
                at
            }
        })
        .collect();
    points.dedup();
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_and_work_stealing_tile_exact_file() {
        let size = 4 * 1024 * 1024;
        let mut p = Planner::new(size, 256 * 1024);
        p.spread(4);
        assert_eq!(p.save().len(), 4);

        let a0 = p.assign(0, None).unwrap();
        let _a1 = p.assign(1, None).unwrap();
        let _a2 = p.assign(2, None).unwrap();
        let a3 = p.assign(3, None).unwrap();
        assert_eq!(a0.from, 0);
        assert_eq!(a3.to, size);

        // Worker 0 finishes its entire segment quickly
        assert_eq!(p.claim(0, a0.from, a0.to - a0.from), Claim::Granted(a0.to - a0.from));
        assert_eq!(p.commit(0, a0.to), Some(a0.to));

        // Worker 0 now steals half of one of the slow workers!
        let stolen = p.assign(0, Some(a0.to)).unwrap();
        assert!(stolen.to > stolen.from);
        assert_eq!(stolen.written, 0);

        // Saving and resuming preserves exact downloaded bytes & tiling
        let saved = p.save();
        let resumed = Planner::resume(size, 256 * 1024, &saved).unwrap();
        assert_eq!(resumed.downloaded(), a0.to - a0.from);
        assert!(!resumed.is_complete());
    }

    #[test]
    fn uncommitted_claims_revert_on_release() {
        let mut p = Planner::new(1024 * 1024, 64 * 1024);
        let a = p.assign(1, None).unwrap();
        assert_eq!(p.claim(1, 0, 8192), Claim::Granted(8192));
        assert_eq!(p.commit(1, 4096), None);
        // Worker 1 aborts before committing the second 4096 bytes
        p.release(1);
        assert_eq!(p.downloaded(), 4096);
        let a2 = p.assign(2, None).unwrap();
        assert_eq!(a2.from, 4096);
        assert_eq!(a2.to, a.to);
        assert_eq!(a2.written, 4096);
    }

    #[test]
    fn resume_rejects_broken_tiling() {
        let bad = vec![
            SavedSegment { start: 0, cursor: 50, end: 100 },
            SavedSegment { start: 120, cursor: 120, end: 200 },
        ];
        assert!(Planner::resume(200, 16, &bad).is_err());
    }
}
