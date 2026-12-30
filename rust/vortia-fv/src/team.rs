//! Threads that go through one long calculation together.
//!
//! Handing each short loop to a pool costs more than the loop when it takes a few microseconds,
//! which is what the coarser levels of a multigrid take. A team enters the calculation once: every
//! member runs the same code, does its share of each loop and waits for the others where the next
//! one needs what they made. A number they all need ([`Member::sums`]) is added up from pieces of
//! fixed length by each of them, so they all hold the same bits and take the same turns, and the
//! result does not depend on how many they are.
//!
//! The vectors they write to are [`Shared`]: each number is read and written whole, and the waits
//! put the writes before the reads. Two members never write to the same place between two waits.

use std::cell::Cell;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::par;

/// Items in a piece of a sum.
const PIECE: usize = 1024;

/// Turns a member spins for the others before it lets another program have the processor.
const SPINS: usize = 500;

/// A vector several threads read and write.
#[derive(Debug, Default)]
pub(crate) struct Shared(Vec<AtomicU64>);

impl Shared {
    pub(crate) fn zeros(n: usize) -> Self {
        Self((0..n).map(|_| AtomicU64::new(0)).collect())
    }

    pub(crate) fn from(v: &[f64]) -> Self {
        Self(v.iter().map(|x| AtomicU64::new(x.to_bits())).collect())
    }

    pub(crate) fn copy_to(&self, out: &mut [f64]) {
        par::each(out, |i, x| *x = self.at(i));
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// The number at `i`, or none past the end.
    #[inline]
    pub(crate) fn get(&self, i: usize) -> Option<f64> {
        self.0.get(i).map(read)
    }

    #[inline]
    pub(crate) fn at(&self, i: usize) -> f64 {
        self.0.get(i).map_or(0.0, read)
    }

    #[inline]
    pub(crate) fn set(&self, i: usize, v: f64) {
        if let Some(x) = self.0.get(i) {
            write(x, v);
        }
    }

    #[inline]
    pub(crate) fn part(&self, range: Range<usize>) -> &[AtomicU64] {
        self.0.get(range).unwrap_or_default()
    }
}

#[inline]
pub(crate) fn read(x: &AtomicU64) -> f64 {
    f64::from_bits(x.load(Ordering::Relaxed))
}

#[inline]
pub(crate) fn write(x: &AtomicU64, v: f64) {
    x.store(v.to_bits(), Ordering::Relaxed);
}

/// `Σ aᵢ bᵢ` over one piece, in four sums side by side.
pub(crate) fn dot(a: &Shared, b: &Shared, range: Range<usize>) -> f64 {
    let (a, b) = (a.part(range.clone()), b.part(range));
    let (mut quads_a, mut quads_b) = (a.chunks_exact(4), b.chunks_exact(4));
    let mut four = [0.0; 4];
    for (a, b) in quads_a.by_ref().zip(quads_b.by_ref()) {
        for ((s, a), b) in four.iter_mut().zip(a).zip(b) {
            *s += read(a) * read(b);
        }
    }
    let [p, q, r, s] = four;
    let rest = quads_a.remainder().iter().zip(quads_b.remainder());
    rest.fold((p + q) + (r + s), |t, (a, b)| t + read(a) * read(b))
}

/// `Σ |aᵢ|` over one piece.
pub(crate) fn sum_mag(a: &Shared, range: Range<usize>) -> f64 {
    let mut quads = a.part(range).chunks_exact(4);
    let mut four = [0.0; 4];
    for a in quads.by_ref() {
        for (s, a) in four.iter_mut().zip(a) {
            *s += read(a).abs();
        }
    }
    let [p, q, r, s] = four;
    let rest = quads.remainder().iter();
    rest.fold((p + q) + (r + s), |t, a| t + read(a).abs())
}

/// A counter on a cache line of its own.
#[derive(Debug, Default)]
#[repr(align(128))]
struct Lone(AtomicUsize);

/// Where the members wait for each other.
#[derive(Debug, Default)]
struct Meeting {
    here: Lone,
    turn: Lone,
    broken: AtomicBool,
}

impl Meeting {
    fn wait(&self, members: usize) {
        let turn = self.turn.0.load(Ordering::Acquire);
        if self.here.0.fetch_add(1, Ordering::AcqRel) + 1 == members {
            self.here.0.store(0, Ordering::Relaxed);
            self.turn.0.store(turn.wrapping_add(1), Ordering::Release);
            return;
        }
        let mut spins = 0;
        while self.turn.0.load(Ordering::Acquire) == turn {
            if self.broken.load(Ordering::Relaxed) {
                // Another member panicked and will not come: leave as it did.
                std::panic::resume_unwind(Box::new("a thread of the calculation failed"));
            }
            spins += 1;
            if spins < SPINS {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
    }
}

/// Tells the others when its member leaves by a panic.
struct Leaving<'a>(&'a Meeting);

impl Drop for Leaving<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.broken.store(true, Ordering::Relaxed);
        }
    }
}

/// One thread of a team, or one on its own.
#[derive(Debug, Default)]
pub(crate) struct Member<'a> {
    index: usize,
    /// What it shares with the others; nothing when it is alone.
    team: Option<&'a Team>,
    /// Which half of the slots its next sum uses.
    half: Cell<usize>,
}

#[derive(Debug)]
struct Team {
    members: usize,
    meeting: Meeting,
    /// The pieces of a sum, in two halves used in turn: a member may start the next sum while
    /// another still reads this one.
    slots: Shared,
}

/// The most numbers one call of [`Member::sums`] adds up.
const SUMS: usize = 4;

/// Runs `work` on every thread of the pool this is called in, as a team, or on this thread alone
/// outside one, and gives what the first member returns. The longest vector has `n` items.
///
/// Not from inside a loop of [`par`](crate::par): the members wait for each other, so each needs
/// a thread that is free.
pub(crate) fn together<R: Send>(n: usize, work: impl Fn(&Member<'_>) -> R + Sync) -> R {
    if par::on() {
        let team = Team {
            members: rayon::current_num_threads(),
            meeting: Meeting::default(),
            slots: Shared::zeros(2 * SUMS * n.div_ceil(PIECE)),
        };
        let results = rayon::broadcast(|thread| {
            let _leaving = Leaving(&team.meeting);
            work(&Member {
                index: thread.index(),
                team: Some(&team),
                half: Cell::new(0),
            })
        });
        if let Some(first) = results.into_iter().next() {
            return first;
        }
    }
    work(&Member::default())
}

impl Member<'_> {
    /// Its share of `n` things: a run of consecutive ones.
    pub(crate) fn share(&self, n: usize) -> Range<usize> {
        let members = self.team.map_or(1, |t| t.members);
        n * self.index / members..n * (self.index + 1) / members
    }

    /// Its share of the ranges of `cut` that `n` items make: calls `f` with each range.
    pub(crate) fn ranges(&self, n: usize, cut: usize, mut f: impl FnMut(usize, Range<usize>)) {
        for k in self.share(n.div_ceil(cut)) {
            f(k, k * cut..((k + 1) * cut).min(n));
        }
    }

    /// Waits until every member is here. What they wrote before is there for all after it.
    pub(crate) fn wait(&self) {
        if let Some(team) = self.team {
            team.meeting.wait(team.members);
        }
    }

    /// Lets one member do `work` on its own while the others wait.
    pub(crate) fn one(&self, work: impl FnOnce(&Member<'_>)) {
        if self.index == 0 {
            work(&Member::default());
        }
        self.wait();
    }

    /// The sums over `0..n` of what `f` gives for each piece, the same for every member. Waits
    /// for them. A piece is not the ranges a member wrote: wait for those before.
    pub(crate) fn sums<const K: usize>(
        &self,
        n: usize,
        f: impl Fn(Range<usize>) -> [f64; K],
    ) -> [f64; K] {
        const { assert!(K <= SUMS) };
        let mut total = [0.0; K];
        let Some(team) = self.team else {
            self.ranges(n, PIECE, |_, range| {
                for (t, v) in total.iter_mut().zip(f(range)) {
                    *t += v;
                }
            });
            return total;
        };
        let half = self.half.get() * (team.slots.len() / 2);
        self.half.set(1 - self.half.get());
        self.ranges(n, PIECE, |k, range| {
            for (j, v) in f(range).into_iter().enumerate() {
                team.slots.set(half + k * K + j, v);
            }
        });
        self.wait();
        for k in 0..n.div_ceil(PIECE) {
            for (j, t) in total.iter_mut().enumerate() {
                *t += team.slots.at(half + k * K + j);
            }
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rounds of loops that need what the others made, sums and one member's own work.
    fn rounds(n: usize) -> (Vec<u64>, [f64; 2]) {
        let a = Shared::from(
            &(0..n)
                .map(|i| 0.5 + (i as f64 * 0.37).sin())
                .collect::<Vec<_>>(),
        );
        let b = Shared::zeros(n);
        let last = together(n, |me| {
            let mut sums = [0.0; 2];
            for _ in 0..200 {
                me.ranges(n, 100, |_, r| {
                    r.for_each(|i| b.set(i, a.at(i) + 0.5 * a.at(n - 1 - i)));
                });
                me.wait();
                sums = me.sums(n, |r| [dot(&a, &b, r.clone()), sum_mag(&b, r)]);
                me.ranges(n, 77, |_, r| {
                    r.for_each(|i| a.set(i, b.at(i) / (1.0 + sums[1] / n as f64)));
                });
                me.wait();
                me.one(|me| {
                    me.wait();
                    a.set(0, a.at(0) + sums[0] * 1e-3 / n as f64);
                });
            }
            sums
        });
        let mut out = vec![0.0; n];
        a.copy_to(&mut out);
        (out.iter().map(|x| x.to_bits()).collect(), last)
    }

    #[test]
    fn a_team_of_any_size_gives_the_same_bits() {
        for n in [1, 3, PIECE - 1, 5 * PIECE + 3] {
            let alone = rounds(n);
            assert!(alone.1[1] > 0.0, "{:?}", alone.1);
            for threads in [2, 3, 6] {
                let many = par::with_threads(threads, || rounds(n));
                assert!(many == alone, "{n} on {threads}");
            }
        }
        assert_eq!(rounds(0).1, [0.0; 2]);
    }

    /// The others do not wait for ever for one that failed.
    #[test]
    fn a_member_that_panics_takes_the_team_with_it() {
        let caught = std::panic::catch_unwind(|| {
            par::with_threads(3, || {
                together(10, |me| {
                    assert!(me.share(3) != (1..2), "the second one fails");
                    me.wait();
                });
            });
        });
        assert!(caught.is_err());
    }
}
