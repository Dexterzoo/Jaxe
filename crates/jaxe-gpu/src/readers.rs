//! What every recording thread touches at once, kept off one shared line of memory.
//!
//! A `RwLock` counts its readers in one word: each look writes that word twice, and its line of
//! memory travels between the processors that read. In a [`Table`] a reader counts itself at a
//! place of its own thread's, and a writer takes every place, in order: the rule of a `RwLock`,
//! with cheap reads and dear writes. A [`Tally`] is a count kept the same way.

use std::cell::{Cell, UnsafeCell};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::descriptor::stage::Apart;

/// Threads past this many share places, which costs time only.
const PLACES: usize = 32;

/// The calling thread's place.
fn place() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    thread_local!(static PLACE: Cell<usize> = const { Cell::new(usize::MAX) });
    PLACE.with(|p| {
        if p.get() == usize::MAX {
            p.set(NEXT.fetch_add(1, Relaxed) % PLACES);
        }
        p.get()
    })
}

/// A value many threads read and few change.
pub(crate) struct Table<T> {
    places: [Apart<RwLock<()>>; PLACES],
    value: UnsafeCell<T>,
}

// SAFETY: as for `RwLock<T>`: the value is lent shared under the read lock of
// a place, and alone under the write locks of all of them.
unsafe impl<T: Send + Sync> Sync for Table<T> {}

pub(crate) struct Read<'a, T> {
    table: &'a Table<T>,
    _place: RwLockReadGuard<'a, ()>,
}

pub(crate) struct Write<'a, T> {
    table: &'a Table<T>,
    _places: [RwLockWriteGuard<'a, ()>; PLACES],
}

impl<T> Table<T> {
    pub(crate) const fn new(value: T) -> Self {
        Self {
            places: [const { Apart(RwLock::new(())) }; PLACES],
            value: UnsafeCell::new(value),
        }
    }

    pub(crate) fn read(&self) -> Read<'_, T> {
        let place = self.places[place()].read();
        Read {
            table: self,
            _place: place.unwrap_or_else(|e| e.into_inner()),
        }
    }

    pub(crate) fn write(&self) -> Write<'_, T> {
        let places = std::array::from_fn(|i| {
            let place = self.places[i].write();
            place.unwrap_or_else(|e| e.into_inner())
        });
        Write {
            table: self,
            _places: places,
        }
    }
}

impl<T> Deref for Read<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: a writer needs this guard's place too.
        unsafe { &*self.table.value.get() }
    }
}

impl<T> Deref for Write<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: every place is held: nobody else has the value.
        unsafe { &*self.table.value.get() }
    }
}

impl<T> DerefMut for Write<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as above.
        unsafe { &mut *self.table.value.get() }
    }
}

/// A count many threads add to and few read.
pub(crate) struct Tally([Apart<AtomicU64>; PLACES]);

impl Tally {
    pub(crate) const fn new() -> Self {
        Self([const { Apart(AtomicU64::new(0)) }; PLACES])
    }

    pub(crate) fn add(&self, n: u64) {
        self.0[place()].fetch_add(n, Relaxed);
    }

    pub(crate) fn get(&self) -> u64 {
        self.0.iter().map(|n| n.load(Relaxed)).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// More threads than places: a reader never sees a change half made, and
    /// no write and no count is lost.
    #[test]
    fn readers_see_whole_writes_and_none_is_lost() {
        static TABLE: Table<(u64, u64)> = Table::new((0, 0));
        static COUNT: Tally = Tally::new();
        const THREADS: u64 = PLACES as u64 + 8;
        std::thread::scope(|s| {
            for t in 0..THREADS {
                s.spawn(move || {
                    for i in 0..500 {
                        if (i + t) % 10 == 0 {
                            let mut pair = TABLE.write();
                            pair.0 += 1;
                            std::hint::spin_loop();
                            pair.1 += 1;
                        }
                        let pair = TABLE.read();
                        assert_eq!(pair.0, pair.1);
                        COUNT.add(1);
                    }
                });
            }
        });
        assert_eq!(*TABLE.read(), (THREADS * 50, THREADS * 50));
        assert_eq!(COUNT.get(), THREADS * 500);
    }
}
