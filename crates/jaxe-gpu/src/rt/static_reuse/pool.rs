//! A lease can pin its entire 4 MiB slab. Bound both the number of slabs
//! and the number of ranges, independently of recipe complexity.
use super::*;
use std::collections::VecDeque;

type Source = (u64, u64, u64);
const SLOTS: usize = u64::BITS as usize;
const MAX_SLABS: usize = 16;

pub(super) fn budget(room: Option<u64>) -> usize {
    match room {
        None => 1,
        // Charge a whole slab even if another live structure shares it.
        // Leave at least 15/16 of available headroom to other allocators.
        Some(n) => (n / (16 * SLAB)).min(MAX_SLABS as u64) as usize,
    }
}

struct Row<T> {
    key: Source,
    slab: u64,
    value: T,
}

// No allocations for a single eviction. Lease and position destructors
// may acquire locks, so the caller owns this until after unlocking.
pub(super) struct Removed<T> {
    pub first: Option<T>,
    pub more: Vec<T>,
}

impl<T> Removed<T> {
    pub fn new() -> Self {
        Self { first: None, more: Vec::new() }
    }

    fn push(&mut self, value: T) {
        if self.first.is_none() {
            self.first = Some(value);
        } else {
            self.more.push(value);
        }
    }

    pub fn len(&self) -> usize {
        usize::from(self.first.is_some()) + self.more.len()
    }
}

// Stable slot numbers let one input index multiple different recipes. The
// mask is only a shortlist. A match always needs the full safety checks.
pub(super) struct Pool<T> {
    rows: Vec<Option<Row<T>>>,
    free: u64,
    order: VecDeque<usize>,
    keys: HashMap<Source, u64>,
    slabs: VecDeque<(u64, u64)>,
}

impl<T> Pool<T> {
    pub fn slabs(&self) -> usize {
        self.slabs.len()
    }

    pub fn new() -> Self {
        Self {
            rows: std::iter::repeat_with(|| None).take(SLOTS).collect(),
            free: u64::MAX,
            order: VecDeque::with_capacity(SLOTS),
            keys: HashMap::with_capacity(SLOTS),
            slabs: VecDeque::with_capacity(MAX_SLABS),
        }
    }

    fn remove(&mut self, i: usize) -> T {
        let row = self.rows[i].take().unwrap();
        let bit = 1u64 << i;
        self.free |= bit;
        self.order.remove(self.order.iter().position(|&slot| slot == i).unwrap());
        let keys = self.keys.get_mut(&row.key).unwrap();
        *keys &= !bit;
        if *keys == 0 {
            self.keys.remove(&row.key);
        }
        let j = self.slabs.iter().position(|s| s.0 == row.slab).unwrap();
        self.slabs[j].1 &= !bit;
        if self.slabs[j].1 == 0 {
            self.slabs.remove(j);
        }
        row.value
    }

    pub fn trim(&mut self, limit: usize, out: &mut Removed<T>) {
        while self.slabs.len() > limit {
            let mut mask = self.slabs[0].1;
            while mask != 0 {
                out.push(self.remove(mask.trailing_zeros() as usize));
                mask &= mask - 1;
            }
        }
    }

    // Least recently admitted slab first. Refresh a returning slab before
    // trimming so the new row never evicts its own siblings.
    pub fn insert(&mut self, key: Source, slab: u64, value: T, limit: usize, out: &mut Removed<T>) -> usize {
        debug_assert!((1..=MAX_SLABS).contains(&limit));
        if let Some(i) = self.slabs.iter().position(|s| s.0 == slab) {
            let group = self.slabs.remove(i).unwrap();
            self.slabs.push_back(group);
            self.trim(limit, out);
        } else {
            self.trim(limit - 1, out);
        }
        let slab_evictions = out.len();
        if self.free == 0 {
            out.push(self.remove(self.order[0]));
        }
        let slot = self.free.trailing_zeros() as usize;
        let bit = 1u64 << slot;
        self.free &= !bit;
        self.rows[slot] = Some(Row { key, slab, value });
        self.order.push_back(slot);
        *self.keys.entry(key).or_default() |= bit;
        if let Some(last) = self.slabs.back_mut().filter(|s| s.0 == slab) {
            last.1 |= bit;
        } else {
            self.slabs.push_back((slab, bit));
        }
        slab_evictions
    }

    pub fn take(&mut self, key: Source, mut accepts: impl FnMut(&mut T) -> bool) -> Option<T> {
        let mut mask = *self.keys.get(&key)?;
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            if accepts(&mut self.rows[i].as_mut().unwrap().value) {
                return Some(self.remove(i));
            }
            mask &= mask - 1;
        }
        None
    }
}

#[test]
fn memory_limits_charge_whole_slabs_and_release_every_pin_under_pressure() {
    assert_eq!(budget(None), 1);
    assert_eq!(budget(Some(63 << 20)), 0);
    assert_eq!(budget(Some(64 << 20)), 1);
    assert_eq!(budget(Some(256 << 20)), 4);
    assert_eq!(budget(Some(u64::MAX)), MAX_SLABS);
    let mut pool = Pool::new();
    let mut gone = Removed::new();
    for (i, slab) in [5, 6, 5, 7].into_iter().enumerate() {
        pool.insert((1, 0, 4), slab, i, 2, &mut gone);
    }
    assert_eq!(gone.first, Some(1));
    assert_eq!(gone.len(), 1);
    assert_eq!(pool.take((1, 0, 4), |x| *x == 2), Some(2));
    assert_eq!(pool.take((1, 0, 4), |x| *x == 1), None);
    pool.trim(0, &mut gone);
    assert_eq!(gone.len(), 3);
    assert_eq!(pool.free, u64::MAX);
    assert!(pool.order.is_empty() && pool.slabs.is_empty() && pool.keys.is_empty());
}

#[test]
fn slot_recycling_keeps_storage_and_never_matches_an_evicted_id() {
    let mut pool = Pool::new();
    let storage = pool.rows.as_ptr();
    for id in 0..256 {
        let mut removed = Removed::new();
        pool.insert((id, 0, 1), id % 4, id, 4, &mut removed);
        assert_eq!(removed.first, id.checked_sub(SLOTS as u64));
        assert_eq!(pool.rows.as_ptr(), storage);
        assert!(removed.more.is_empty());
    }
    assert_eq!(pool.take((1, 0, 1), |_| true), None);
    for id in 192..256 {
        assert_eq!(pool.take((id, 0, 1), |_| true), Some(id));
    }
    assert!(pool.keys.is_empty() && pool.order.is_empty() && pool.slabs.is_empty());
}
