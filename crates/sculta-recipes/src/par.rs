//! Data parallelism on scoped std threads, no external crate.
//!
//! A process-wide budget of helper threads (one less than the cores) is shared by every call: a
//! call borrows what is free, its caller works too, and the helpers go back when it returns. A
//! call nested in another gets only what the outer one left, so threads never outnumber cores.
//! Every helper has a large stack (see [`STACK`]); results keep the order of the input.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Stack of a worker: the evaluator recurses up to `parse::MAX_DEPTH` levels, more than the
/// default 2 MB stack of a thread holds in unoptimised builds.
const STACK: usize = 32 << 20;

thread_local! {
    /// The thread has a [`STACK`]-sized stack (a helper, or inside [`on_large_stack`]).
    static LARGE: Cell<bool> = const { Cell::new(false) };
}

fn free() -> &'static AtomicUsize {
    static FREE: OnceLock<AtomicUsize> = OnceLock::new();
    FREE.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(1, |n| n.get());
        AtomicUsize::new(n.saturating_sub(1))
    })
}

/// Takes up to `want` helpers from the budget.
fn borrow(want: usize) -> usize {
    let f = free();
    let mut cur = f.load(Ordering::Relaxed);
    loop {
        let k = cur.min(want);
        if k == 0 {
            return 0;
        }
        match f.compare_exchange_weak(cur, cur - k, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => return k,
            Err(now) => cur = now,
        }
    }
}

/// Runs `f` on a thread with a large stack: in place when already on one, and on targets
/// without threads (WebAssembly), where the caller's stack is all there is.
pub(crate) fn on_large_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    if LARGE.with(Cell::get) || cfg!(target_family = "wasm") {
        return f();
    }
    std::thread::scope(|s| {
        let h = std::thread::Builder::new()
            .name("sculta-tex".into())
            .stack_size(STACK)
            .spawn_scoped(s, || {
                LARGE.with(|l| l.set(true));
                f()
            });
        match h {
            Ok(h) => match h.join() {
                Ok(v) => v,
                Err(e) => std::panic::resume_unwind(e),
            },
            Err(_) => unreachable_spawn(),
        }
    })
}

/// The system refused a thread (out of memory or of thread handles): nothing sensible to do.
#[cold]
fn unreachable_spawn() -> ! {
    panic!("sculta-tex: cannot start a thread")
}

/// Calls `f` on each item, spread over the free helpers and the caller. Before each item the
/// caller takes the helpers that came free (an outer call finishing hands its threads to the
/// calls nested in its last items); a helper gives its thread back as soon as the queue is empty.
pub(crate) fn each<I: Send>(items: impl IntoIterator<Item = I>, f: impl Fn(I) + Sync) {
    let queue = Mutex::new(items.into_iter().collect::<Vec<I>>().into_iter());
    let next = || queue.lock().unwrap_or_else(|p| p.into_inner()).next();
    let left = || queue.lock().unwrap_or_else(|p| p.into_inner()).len();
    let helpers = AtomicUsize::new(0);
    let work = || {
        while let Some(i) = next() {
            f(i);
        }
    };
    std::thread::scope(|s| loop {
        // one more helper per item still queued beyond the ones already working
        let want = left().saturating_sub(1 + helpers.load(Ordering::Acquire));
        for _ in 0..borrow(want) {
            helpers.fetch_add(1, Ordering::AcqRel);
            let started = std::thread::Builder::new()
                .stack_size(STACK)
                .spawn_scoped(s, || {
                    LARGE.with(|l| l.set(true));
                    work();
                    helpers.fetch_sub(1, Ordering::AcqRel);
                    free().fetch_add(1, Ordering::AcqRel);
                });
            if started.is_err() {
                helpers.fetch_sub(1, Ordering::AcqRel);
                free().fetch_add(1, Ordering::AcqRel);
            }
        }
        match next() {
            Some(i) => f(i),
            None => break,
        }
    });
}

/// `[f(&mut state, i) for i in 0..n]`, `state` made by `init` once per block of indices.
pub(crate) fn map_init<S, T: Send>(
    n: usize,
    init: impl Fn() -> S + Sync,
    f: impl Fn(&mut S, usize) -> T + Sync,
) -> Vec<T> {
    let threads = free().load(Ordering::Relaxed) + 1;
    let block = n.div_ceil(threads * 4).max(1);
    let mut out: Vec<Option<T>> = std::iter::repeat_with(|| None).take(n).collect();
    each(out.chunks_mut(block).enumerate(), |(b, slots)| {
        let mut s = init();
        for (k, o) in slots.iter_mut().enumerate() {
            *o = Some(f(&mut s, b * block + k));
        }
    });
    out.into_iter().flatten().collect()
}

/// `[f(i) for i in 0..n]`, in parallel.
pub(crate) fn map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    map_init(n, || (), |_, i| f(i))
}

/// Calls `f(index, chunk)` on each `len`-long chunk of `buf` (rows of an image), in parallel.
pub(crate) fn rows<T: Send>(buf: &mut [T], len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    each(buf.chunks_mut(len.max(1)).enumerate(), |(i, r)| f(i, r));
}

#[cfg(test)]
mod tests {
    use super::{each, map, map_init, on_large_stack, rows};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn keeps_input_order_and_visits_each_item_once() {
        assert_eq!(
            map(1000, |i| i * 2),
            (0..1000).map(|i| i * 2).collect::<Vec<_>>()
        );
        assert!(map(0, |i| i).is_empty());
        let v = map_init(
            100,
            || 0,
            |s, i| {
                *s += 1;
                (i, *s > 0)
            },
        );
        assert_eq!(v, (0..100).map(|i| (i, true)).collect::<Vec<_>>());
        let mut buf = vec![0usize; 64 * 7];
        rows(&mut buf, 64, |y, r| r.iter_mut().for_each(|p| *p = y));
        assert!(buf
            .chunks(64)
            .enumerate()
            .all(|(y, r)| r.iter().all(|&p| p == y)));
        let n = AtomicUsize::new(0);
        each(0..500, |_| {
            n.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(n.into_inner(), 500);
    }

    #[test]
    fn nests_without_running_out_of_threads() {
        let v = map(8, |i| map(50, |j| i * j).iter().sum::<usize>());
        assert_eq!(v, (0..8).map(|i| i * 1225).collect::<Vec<_>>());
        assert_eq!(on_large_stack(|| on_large_stack(|| 7)), 7);
    }
}
