//! Loops over cells and faces that run on several threads and give the bits one thread gives.
//!
//! The engine enters a pool of threads once, when a run starts ([`with_threads`]), and the loops
//! here use it when they are inside one ([`on`]) and long enough to be worth it. Outside a pool
//! everything runs on the caller's thread.
//!
//! What a loop gives never depends on how many threads ran it. A loop that writes one value per
//! face or cell is the same on any of them. A sum over the faces into the cells ([`scatter`])
//! adds to each cell in the order one loop would. A sum to a single number ([`dot`],
//! [`sum_mag`], [`sum`]) is made of pieces of fixed length, on one thread too.

use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, mpsc};
use std::time::{Duration, Instant};

use rayon::ThreadPoolBuilder;
use rayon::prelude::*;
use vortia_mesh::addressing::BLOCK;
use vortia_mesh::{Addressing, CellBlock, PolyMesh};

/// Items in a piece of a sum, and the fewest a thread is given of a loop.
const PIECE: usize = 4096;

/// A sum of fewer terms is one piece, added up in order as OpenFOAM does.
const LONG: usize = 4 * PIECE;

/// The stack of each thread: a run entered from the app's own thread has as much.
const STACK: usize = 64 * 1024 * 1024;

/// How long a thread without work keeps looking for it before it rests, and its longest rest.
const READY: Duration = Duration::from_millis(2);
/// How long it looks without a pause, before it lets others have the processor between looks.
const ALERT: Duration = Duration::from_micros(30);
const REST: Duration = Duration::from_millis(5);

/// Whether loops run on several threads here.
pub fn on() -> bool {
    rayon::current_thread_index().is_some() && rayon::current_num_threads() > 1
}

/// Runs `work` in a pool of `threads`, or right here when there is one or no pool can be made.
pub fn with_threads<T: Send>(threads: usize, work: impl FnOnce() -> T + Send) -> T {
    match Crew::new(threads) {
        Some(crew) => crew.run(work),
        None => work(),
    }
}

/// Runs `work` in a pool of `threads` while the caller's thread serves what it says: each line
/// `work` hands to its argument reaches `tell` before `work` goes on, so `tell` may be tied to
/// the caller's thread. The argument answers `false` once nobody listens, which only a `tell`
/// that panicked can bring about.
pub fn with_threads_telling<T: Send>(
    threads: usize,
    mut tell: impl FnMut(&str),
    work: impl FnOnce(&mut dyn FnMut(&str) -> bool) -> T + Send,
) -> T {
    let Some(crew) = Crew::new(threads) else {
        return work(&mut |line| {
            tell(line);
            true
        });
    };
    let (say, said) = mpsc::sync_channel::<String>(0);
    let (heard, hearing) = mpsc::sync_channel::<()>(0);
    std::thread::scope(|scope| {
        let run = scope.spawn(move || {
            crew.run(move || {
                work(&mut |line| say.send(line.to_owned()).is_ok() && hearing.recv().is_ok())
            })
        });
        // Dropped with this closure, also by a panic: the run hears that nobody listens.
        let (said, heard) = (said, heard);
        while let Ok(line) = said.recv() {
            tell(&line);
            if heard.send(()).is_err() {
                break;
            }
        }
        match run.join() {
            Ok(done) => done,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    })
}

/// Threads for a run, kept ready while it lasts.
struct Crew {
    pool: rayon::ThreadPool,
    done: Arc<AtomicBool>,
}

impl Crew {
    /// A crew of `threads`, or none when one is enough or the system refuses it.
    fn new(threads: usize) -> Option<Self> {
        if threads < 2 {
            return None;
        }
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .stack_size(STACK)
            .thread_name(|i| format!("vortia-{i}"))
            .build()
            .ok()?;
        let done = Arc::new(AtomicBool::new(false));
        // More threads than processors would only take turns at waiting.
        if std::thread::available_parallelism().is_ok_and(|n| threads <= n.get()) {
            // Everyone is at their post before there is work, so none finds this among it.
            let posts = Arc::new(Barrier::new(threads + 1));
            let (started, over) = (posts.clone(), done.clone());
            pool.spawn_broadcast(move |_| {
                started.wait();
                attend(&over);
            });
            posts.wait();
        }
        Some(Self { pool, done })
    }

    fn run<T: Send>(&self, work: impl FnOnce() -> T + Send) -> T {
        self.pool.install(work)
    }
}

impl Drop for Crew {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

/// Takes the pool's work as it comes until the run is over.
///
/// A pool puts a thread to sleep after a few microseconds without work, and waking it takes
/// longer than most loops of a solver, which come one after another with a little in between. So
/// each thread keeps looking for a while, and only then rests between looks.
fn attend(over: &AtomicBool) {
    let mut idle: Option<Instant> = None;
    while !over.load(Ordering::Relaxed) {
        if rayon::yield_now() == Some(rayon::Yield::Executed) {
            idle = None;
            continue;
        }
        let since = idle.get_or_insert_with(Instant::now).elapsed();
        if since < ALERT {
            (0..16).for_each(|_| std::hint::spin_loop());
        } else if since < READY {
            // Another program may need the processor, or another thread of this one.
            std::thread::yield_now();
        } else {
            std::thread::sleep((since / 16).min(REST));
        }
    }
}

/// Whether a loop over `n` items is shared out.
fn shared(n: usize) -> bool {
    n >= 2 * PIECE && on()
}

/// `f(0), f(1), … f(n − 1)`.
pub fn map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    if shared(n) {
        (0..n)
            .into_par_iter()
            .with_min_len(PIECE / 4)
            .map(f)
            .collect()
    } else {
        (0..n).map(f).collect()
    }
}

/// `f` of every item of `a`.
pub fn of<A: Sync, T: Send>(a: &[A], f: impl Fn(&A) -> T + Sync + Send) -> Vec<T> {
    if shared(a.len()) {
        a.par_iter().with_min_len(PIECE / 4).map(f).collect()
    } else {
        a.iter().map(f).collect()
    }
}

/// `f` of every item of `a` with its like of `b`, as far as the shorter goes.
pub fn of2<A: Sync, B: Sync, T: Send>(
    a: &[A],
    b: &[B],
    f: impl Fn(&A, &B) -> T + Sync + Send,
) -> Vec<T> {
    if shared(a.len().min(b.len())) {
        let pairs = a.par_iter().with_min_len(PIECE / 4).zip(b);
        pairs.map(|(a, b)| f(a, b)).collect()
    } else {
        a.iter().zip(b).map(|(a, b)| f(a, b)).collect()
    }
}

/// [`of2`] with a third.
pub fn of3<A: Sync, B: Sync, C: Sync, T: Send>(
    a: &[A],
    b: &[B],
    c: &[C],
    f: impl Fn(&A, &B, &C) -> T + Sync + Send,
) -> Vec<T> {
    if shared(a.len().min(b.len()).min(c.len())) {
        let all = a.par_iter().with_min_len(PIECE / 4).zip(b).zip(c);
        all.map(|((a, b), c)| f(a, b, c)).collect()
    } else {
        let all = a.iter().zip(b).zip(c);
        all.map(|((a, b), c)| f(a, b, c)).collect()
    }
}

/// Calls `f(i, x[i])` for every item.
pub fn each<T: Send>(x: &mut [T], f: impl Fn(usize, &mut T) + Sync + Send) {
    if shared(x.len()) {
        x.par_iter_mut()
            .with_min_len(PIECE / 4)
            .enumerate()
            .for_each(|(i, x)| f(i, x));
    } else {
        for (i, x) in x.iter_mut().enumerate() {
            f(i, x);
        }
    }
}

/// Calls `f(i, x[i], y[i])` for every item both have.
pub fn each2<T: Send, U: Send>(
    x: &mut [T],
    y: &mut [U],
    f: impl Fn(usize, &mut T, &mut U) + Sync + Send,
) {
    if shared(x.len()) {
        x.par_iter_mut()
            .with_min_len(PIECE / 4)
            .zip(y)
            .enumerate()
            .for_each(|(i, (x, y))| f(i, x, y));
    } else {
        for (i, (x, y)) in x.iter_mut().zip(y).enumerate() {
            f(i, x, y);
        }
    }
}

/// Calls `f` on every item of `work`, each on a thread of its own.
pub fn tasks<T: Send, R: Send>(work: Vec<T>, f: impl Fn(T) -> R + Sync + Send) -> Vec<R> {
    if work.len() > 1 && on() {
        work.into_par_iter().with_max_len(1).map(f).collect()
    } else {
        work.into_iter().map(f).collect()
    }
}

/// `x` cut into consecutive slices of the given lengths; what they leave over is not given out.
pub fn split<T>(mut x: &mut [T], lengths: impl Iterator<Item = usize>) -> Vec<&mut [T]> {
    let mut parts = Vec::new();
    for n in lengths {
        let at = n.min(x.len());
        let (head, tail) = std::mem::take(&mut x).split_at_mut(at);
        parts.push(head);
        x = tail;
    }
    parts
}

/// `f(face, owner, neighbour)` for every internal face.
pub fn inner<T: Send>(
    mesh: &PolyMesh,
    f: impl Fn(usize, usize, usize) -> T + Sync + Send,
) -> Vec<T> {
    let (own, nei) = (mesh.owner(), mesh.neighbour());
    let cell = |c: Option<&usize>| c.copied().unwrap_or(usize::MAX);
    map(nei.len(), |k| f(k, cell(own.get(k)), cell(nei.get(k))))
}

/// Where a boundary face is: its patch, its place there, the face and the cell behind it.
#[derive(Debug, Clone, Copy)]
pub struct Edge {
    pub patch: usize,
    pub i: usize,
    pub face: usize,
    pub cell: usize,
}

fn fill_edges<T: Send>(
    mesh: &PolyMesh,
    out: &mut [T],
    from: usize,
    f: impl Fn(Edge) -> T + Sync + Send,
) {
    let own = mesh.owner();
    for (patch, p) in mesh.patches().iter().enumerate() {
        let faces = p.start.saturating_sub(from)..(p.start + p.size).saturating_sub(from);
        each(out.get_mut(faces).unwrap_or_default(), |i, x| {
            let face = p.start + i;
            let cell = own.get(face).copied().unwrap_or(usize::MAX);
            *x = f(Edge {
                patch,
                i,
                face,
                cell,
            });
        });
    }
}

/// `f` of every boundary face, in patch order, up to the last that carries something
/// ([`Addressing::edges`]).
pub fn edges<T: Send + Default>(mesh: &PolyMesh, f: impl Fn(Edge) -> T + Sync + Send) -> Vec<T> {
    let from = mesh.n_internal_faces();
    let mut out = Vec::new();
    out.resize_with(mesh.addressing().edges(), T::default);
    fill_edges(mesh, &mut out, from, f);
    out
}

/// Sets the pair `(a, b)` of every boundary face to what `f` gives for it, if anything.
pub fn set_edges<T: Send>(
    mesh: &PolyMesh,
    a: &mut [T],
    b: &mut [T],
    f: impl Fn(Edge) -> Option<(T, T)> + Sync + Send,
) {
    let (own, from) = (mesh.owner(), mesh.n_internal_faces());
    for (patch, p) in mesh.patches().iter().enumerate() {
        let k = p.start.saturating_sub(from);
        let (Some(a), Some(b)) = (a.get_mut(k..k + p.size), b.get_mut(k..k + p.size)) else {
            continue;
        };
        each2(a, b, |i, a, b| {
            let face = p.start + i;
            let cell = own.get(face).copied().unwrap_or(usize::MAX);
            let edge = Edge {
                patch,
                i,
                face,
                cell,
            };
            if let Some(pair) = f(edge) {
                (*a, *b) = pair;
            }
        });
    }
}

/// A value on every face: `f(face, owner, neighbour)` inside, then `edge` of every boundary face.
pub fn faces<T: Send + Default>(
    mesh: &PolyMesh,
    f: impl Fn(usize, usize, usize) -> T + Sync + Send,
    edge: impl Fn(Edge) -> T + Sync + Send,
) -> Vec<T> {
    let mut out = live_faces(mesh, f, edge);
    out.resize_with(mesh.n_faces(), T::default);
    out
}

/// [`faces`] up to the last that carries something.
pub fn live_faces<T: Send + Default>(
    mesh: &PolyMesh,
    f: impl Fn(usize, usize, usize) -> T + Sync + Send,
    edge: impl Fn(Edge) -> T + Sync + Send,
) -> Vec<T> {
    let (own, nei) = (mesh.owner(), mesh.neighbour());
    let n = mesh.n_internal_faces() + mesh.addressing().edges();
    let mut out = map(n, |k| match (own.get(k), nei.get(k)) {
        (Some(&o), Some(&n)) => f(k, o, n),
        _ => T::default(),
    });
    fill_edges(mesh, &mut out, 0, edge);
    out
}

/// A vector of `n` defaults.
pub fn blank<T: Send + Default>(n: usize) -> Vec<T> {
    map(n, |_| T::default())
}

/// `f` of each fixed piece of `0..n`, added up in order.
pub fn sum(n: usize, f: impl Fn(Range<usize>) -> f64 + Sync + Send) -> f64 {
    if n < LONG {
        return f(0..n);
    }
    let piece = |k: usize| f(k * PIECE..((k + 1) * PIECE).min(n));
    let pieces = n.div_ceil(PIECE);
    if shared(n) {
        let parts: Vec<f64> = (0..pieces).into_par_iter().map(piece).collect();
        parts.iter().sum()
    } else {
        (0..pieces).map(piece).sum()
    }
}

/// `Σ aᵢ bᵢ`.
pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len().min(b.len());
    sum(n, |r| {
        let (a, b) = (a.get(r.clone()), b.get(r));
        fold(a.unwrap_or_default(), b.unwrap_or_default(), n, |a, b| {
            a * b
        })
    })
}

/// `Σ |aᵢ|`.
pub fn sum_mag(a: &[f64]) -> f64 {
    sum(a.len(), |r| {
        let part = a.get(r).unwrap_or_default();
        fold(part, part, a.len(), |a, _| a.abs())
    })
}

/// `Σ f(aᵢ, bᵢ)` over one piece of a sum of `n`: one term after another in a sum of a single
/// piece, and in four sums side by side in a longer one, which the processor does at once.
fn fold(a: &[f64], b: &[f64], n: usize, f: impl Fn(f64, f64) -> f64) -> f64 {
    let mut total = 0.0;
    let (mut quads_a, mut quads_b) = (a.chunks_exact(4), b.chunks_exact(4));
    if n >= LONG {
        let mut four = [0.0; 4];
        for (a, b) in quads_a.by_ref().zip(quads_b.by_ref()) {
            for ((s, &a), &b) in four.iter_mut().zip(a).zip(b) {
                *s += f(a, b);
            }
        }
        let [p, q, r, s] = four;
        total = (p + q) + (r + s);
        for (&a, &b) in quads_a.remainder().iter().zip(quads_b.remainder()) {
            total += f(a, b);
        }
        return total;
    }
    for (&a, &b) in a.iter().zip(b) {
        total += f(a, b);
    }
    total
}

/// Which side of a face a cell is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Owner,
    Neighbour,
}

/// A sum over the faces into the cells they join.
///
/// Each cell `c` gets `start(c, x)`, then `add(x, d, side)` for every internal face it touches,
/// ascending, with `d = face(f, owner, neighbour)`, then `edge(x, k)` for every boundary face `k`
/// of its own but those of empty patches (counted from the first boundary face), and last
/// `finish(c, x)`.
pub fn scatter<T: Send, D>(
    a: &Addressing,
    out: &mut [T],
    start: impl Fn(usize, &mut T) + Sync + Send,
    face: impl Fn(usize, usize, usize) -> D + Sync + Send,
    add: impl Fn(&mut T, &D, Side) + Sync + Send,
    edge: Option<impl Fn(&mut T, usize) + Sync + Send>,
    finish: impl Fn(usize, &mut T) + Sync + Send,
) {
    let (l, u) = (a.owner(), a.neighbour());
    // The cells from `first` on, given the faces that come in and those that are theirs.
    let part = |first: usize,
                out: &mut [T],
                incoming: &[usize],
                faces: Range<usize>,
                boundary: &[(usize, usize)]| {
        for (i, x) in out.iter_mut().enumerate() {
            start(first + i, x);
        }
        for &f in incoming {
            let (Some(&o), Some(&n)) = (l.get(f), u.get(f)) else {
                continue;
            };
            if let Some(x) = out.get_mut(n - first) {
                add(x, &face(f, o, n), Side::Neighbour);
            }
        }
        let cells = l
            .get(faces.clone())
            .unwrap_or_default()
            .iter()
            .zip(u.get(faces.clone()).unwrap_or_default());
        for (f, (&o, &n)) in faces.zip(cells) {
            let d = face(f, o, n);
            if let Some(x) = out.get_mut(o - first) {
                add(x, &d, Side::Owner);
            }
            if let Some(x) = out.get_mut(n - first) {
                add(x, &d, Side::Neighbour);
            }
        }
        if let Some(edge) = &edge {
            for &(k, c) in boundary {
                if let Some(x) = out.get_mut(c - first) {
                    edge(x, k);
                }
            }
        }
        for (i, x) in out.iter_mut().enumerate() {
            finish(first + i, x);
        }
    };
    let cut = a.blocks().last().is_some_and(|b| b.cells.end == out.len());
    if cut && a.blocks().len() > 1 && on() {
        out.par_chunks_mut(BLOCK)
            .zip(a.blocks())
            .for_each(|(out, b)| {
                part(
                    b.cells.start,
                    out,
                    &b.incoming,
                    b.faces.clone(),
                    &b.boundary,
                );
            });
    } else {
        part(0, out, &[], 0..l.len(), a.boundary());
    }
}

/// `f` of each range of cells ([`Addressing::blocks`]) with its part of `out`; `false` and nothing
/// done when the cells cannot be cut or `out` is not one value for each.
pub fn blocks<T: Send>(
    a: &Addressing,
    out: &mut [T],
    f: impl Fn(&CellBlock, &mut [T]) + Sync + Send,
) -> bool {
    if a.blocks().last().is_none_or(|b| b.cells.end != out.len()) {
        return false;
    }
    if a.blocks().len() > 1 && on() {
        out.par_chunks_mut(BLOCK)
            .zip(a.blocks())
            .for_each(|(out, b)| f(b, out));
    } else {
        for (out, b) in out.chunks_mut(BLOCK).zip(a.blocks()) {
            f(b, out);
        }
    }
    true
}

/// Adds `edge(x, k)` to the cell behind every boundary face `k` but those of empty patches.
pub fn scatter_edges<T: Send>(
    a: &Addressing,
    out: &mut [T],
    edge: impl Fn(&mut T, usize) + Sync + Send,
) {
    let part = |first: usize, out: &mut [T], boundary: &[(usize, usize)]| {
        for &(k, c) in boundary {
            if let Some(x) = out.get_mut(c - first) {
                edge(x, k);
            }
        }
    };
    let cut = a.blocks().last().is_some_and(|b| b.cells.end == out.len());
    if cut && shared(a.boundary().len()) {
        out.par_chunks_mut(BLOCK)
            .zip(a.blocks())
            .for_each(|(out, b)| part(b.cells.start, out, &b.boundary));
    } else {
        part(0, out, a.boundary());
    }
}

/// No boundary faces, for a [`scatter`] over the internal ones only.
pub fn no_edges<T>() -> Option<fn(&mut T, usize)> {
    None
}

/// Does nothing to a cell: the start or the end of a [`scatter`] that needs none.
pub fn leave<T>(_: usize, _: &mut T) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(n: usize) -> Vec<f64> {
        (0..n)
            .map(|i| ((i * 7919 % 1009) as f64 - 500.0) * 1.000_1_f64.powi((i % 777) as i32))
            .collect()
    }

    /// The same bits on one thread and on several, whatever the length.
    #[test]
    fn a_sum_does_not_depend_on_the_threads() {
        for n in [0, 1, 7, PIECE + 3, LONG - 1, LONG, 5 * PIECE + 1, 100_003] {
            let (a, b) = (numbers(n), numbers(n));
            let alone = (dot(&a, &b), sum_mag(&a));
            for threads in [2, 3, 5] {
                let many = with_threads(threads, || {
                    assert!(on());
                    (dot(&a, &b), sum_mag(&a))
                });
                assert_eq!(alone, many, "{n} on {threads}");
            }
            let plain: f64 = a.iter().map(|v| v.abs()).sum();
            assert!((alone.1 - plain).abs() <= 1e-12 * plain);
        }
        assert!(!on());
    }

    #[test]
    fn what_a_run_says_is_heard_in_order_before_it_goes_on() {
        for threads in [1, 3] {
            let steps = std::sync::atomic::AtomicUsize::new(0);
            let mut heard = Vec::new();
            let here = std::thread::current().id();
            let tell = |line: &str| {
                assert_eq!(std::thread::current().id(), here);
                heard.push((
                    line.to_owned(),
                    steps.load(std::sync::atomic::Ordering::SeqCst),
                ));
            };
            let done = with_threads_telling(threads, tell, |say| {
                assert_eq!(on(), threads > 1);
                for i in 0..20 {
                    steps.store(i, std::sync::atomic::Ordering::SeqCst);
                    assert!(say(&format!("step {i}")));
                }
                "done"
            });
            assert_eq!(done, "done");
            let want: Vec<_> = (0..20).map(|i| (format!("step {i}"), i)).collect();
            assert_eq!(heard, want);
        }
    }

    /// A panic on either side comes out as one, and nothing hangs.
    #[test]
    fn a_panic_ends_the_run_and_reaches_the_caller() {
        let caught = std::panic::catch_unwind(|| {
            with_threads_telling(2, |_| {}, |_| panic!("inside"));
        });
        assert!(caught.is_err());
        let told = std::sync::atomic::AtomicBool::new(false);
        let caught = std::panic::catch_unwind(|| {
            with_threads_telling(
                2,
                |_| panic!("nobody listens"),
                |say| {
                    while say("line") {}
                    told.store(true, std::sync::atomic::Ordering::SeqCst);
                },
            );
        });
        assert!(caught.is_err());
        assert!(told.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn a_loop_gives_every_item_its_own_value() {
        let run = || {
            let mut a = map(30_000, |i| i as f64);
            let mut b = vec![0usize; 30_000];
            each(&mut a, |i, x| *x += i as f64);
            each2(&mut a, &mut b, |i, x, y| {
                *x *= 0.5;
                *y = i;
            });
            (a, b)
        };
        let (a, b) = with_threads(4, run);
        assert_eq!((a, b), run());
        assert_eq!(run().0.get(29_999), Some(&29_999.0));
    }

    /// Cells that touch others a long way off, so most ranges have faces with most others.
    #[test]
    fn a_sum_over_faces_does_not_depend_on_the_threads() {
        let n = 3 * BLOCK + 17;
        let mut faces = Vec::new();
        for c in 0..n {
            for step in [1, 45, 1717, 4001] {
                if c + step < n {
                    faces.push((c, c + step));
                }
            }
        }
        let (l, u): (Vec<_>, Vec<_>) = faces.into_iter().unzip();
        let edge_cells = (0..n).step_by(13).chain((0..n).step_by(29));
        let a = Addressing::new(n, l, u, edge_cells.enumerate().collect());
        let v = numbers(a.owner().len());
        let run = || {
            let mut out = vec![1.0; n];
            scatter(
                &a,
                &mut out,
                |c, x| *x += c as f64 * 1e-3,
                |f, o, n| v.get(f).copied().unwrap_or(0.0) * (1.0 + (n - o) as f64),
                |x, d, side| match side {
                    Side::Owner => *x += d,
                    Side::Neighbour => *x -= d,
                },
                Some(|x: &mut f64, k: usize| *x += v[k]),
                |_, x| *x /= 3.0,
            );
            scatter_edges(&a, &mut out, |x, k| *x += v[k + 1]);
            out
        };
        let alone = run();
        for threads in [2, 4, 7] {
            assert_eq!(with_threads(threads, run), alone);
        }
        assert!(alone.iter().any(|&x| x != alone[0]));
    }
}
