//! The scan's worker pool: one shared queue of work items (folders to read)
//! drained by several threads, each with its own state, merged by the caller
//! at the end. Standard library only: a `Mutex` and a `Condvar` inside
//! `std::thread::scope`.
//!
//! The scan spends nearly all its time in system calls (one `lstat` per
//! entry), so several threads reading folders at once finish sooner. See #32
//! for the measurements.

use std::cell::Cell;
use std::num::NonZero;
use std::panic;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::progress;

/// The most threads a pool uses: #32 found almost nothing to gain past 8.
const MAX_THREADS: usize = 8;

/// The scan's thread count: the CPUs available, at most [`MAX_THREADS`].
pub(crate) fn threads() -> usize {
    thread::available_parallelism()
        .map_or(1, NonZero::get)
        .min(MAX_THREADS)
}

thread_local! {
    /// Whether this thread is a pool worker. A pool started from inside one
    /// runs on that worker alone, so pools never multiply their threads.
    static IN_POOL: Cell<bool> = const { Cell::new(false) };
}

/// The shared queue: items waiting, and how many workers hold one.
struct Queue<T> {
    items: Vec<T>,
    busy: usize,
}

/// Runs `work` on every item in `seeds`, and on every item `work` pushes onto
/// its third argument, on `threads` threads. Each thread starts with its own
/// state from `init`; the states come back, one per thread, for the caller to
/// merge. The order items run in is not fixed, so the merge must not depend
/// on it.
///
/// With one thread, or when called from inside a pool worker, it runs on the
/// calling thread. The workers report progress to the calling thread's sink.
pub(crate) fn run<T, S>(
    threads: usize,
    seeds: Vec<T>,
    init: impl Fn() -> S + Sync,
    work: impl Fn(T, &mut S, &mut Vec<T>) + Sync,
) -> Vec<S>
where
    T: Send,
    S: Send,
{
    if threads <= 1 || IN_POOL.get() {
        let mut state = init();
        let mut stack = seeds;
        while let Some(item) = stack.pop() {
            work(item, &mut state, &mut stack);
        }
        return vec![state];
    }
    let queue = Mutex::new(Queue {
        items: seeds,
        busy: 0,
    });
    let changed = Condvar::new();
    let sink = progress::shared();
    thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let _worker = Worker::start(sink.clone());
                    let mut state = init();
                    while let Some(item) = take(&queue, &changed) {
                        let mut handback = Handback {
                            queue: &queue,
                            changed: &changed,
                            found: Vec::new(),
                        };
                        work(item, &mut state, &mut handback.found);
                    }
                    state
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|w| w.join().unwrap_or_else(|e| panic::resume_unwind(e)))
            .collect()
    })
}

/// Locks `queue`, even if a worker panicked holding it (the queue is still
/// consistent: every change is a single push, pop, or count).
fn lock<T>(queue: &Mutex<Queue<T>>) -> MutexGuard<'_, Queue<T>> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The next item to work on, or `None` once the queue is empty and no worker
/// holds an item (so none can arrive).
fn take<T>(queue: &Mutex<Queue<T>>, changed: &Condvar) -> Option<T> {
    let mut q = lock(queue);
    loop {
        if let Some(item) = q.items.pop() {
            q.busy += 1;
            return Some(item);
        }
        if q.busy == 0 {
            return None;
        }
        q = changed.wait(q).unwrap_or_else(PoisonError::into_inner);
    }
}

/// Hands one item's finds back to the queue when the item is done, even if
/// `work` panicked, so the other workers never wait forever.
struct Handback<'a, T> {
    queue: &'a Mutex<Queue<T>>,
    changed: &'a Condvar,
    found: Vec<T>,
}

impl<T> Drop for Handback<'_, T> {
    fn drop(&mut self) {
        let mut q = lock(self.queue);
        let wake = !self.found.is_empty();
        q.items.append(&mut self.found);
        q.busy -= 1;
        if wake || q.busy == 0 {
            self.changed.notify_all();
        }
    }
}

/// Marks this thread a pool worker reporting to `sink` until dropped.
struct Worker;

impl Worker {
    fn start(sink: Option<progress::Shared>) -> Self {
        IN_POOL.set(true);
        progress::install(sink);
        Self
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Let go of the sink before the thread ends, so the caller's sink
        // is dropped (and a terminal's line cleared) when its scope ends.
        progress::install(None);
        IN_POOL.set(false);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::thread::ThreadId;

    use super::*;

    /// A tree of numbers: item `n` below `limit` pushes `2n` and `2n + 1`.
    fn tree(threads: usize, limit: u64) -> Vec<(Vec<u64>, HashSet<ThreadId>)> {
        run(
            threads,
            vec![1],
            || (Vec::new(), HashSet::new()),
            |n, (seen, ids), more| {
                seen.push(n);
                ids.insert(thread::current().id());
                if n < limit {
                    more.extend([2 * n, 2 * n + 1]);
                }
                // Long enough that other workers pick up the pushed items.
                thread::sleep(std::time::Duration::from_micros(50));
            },
        )
    }

    #[test]
    fn every_item_runs_exactly_once_whatever_the_thread_count() {
        for threads in [1, 2, 8] {
            let states = tree(threads, 512);
            let mut all: Vec<u64> = states.iter().flat_map(|(s, _)| s.clone()).collect();
            all.sort_unstable();
            assert_eq!(all, (1..1024).collect::<Vec<_>>(), "{threads} threads");
        }
    }

    #[test]
    fn a_pool_of_eight_uses_several_threads_and_one_state_each() {
        let states = tree(8, 512);
        assert_eq!(states.len(), 8);
        let ids: HashSet<ThreadId> = states.iter().flat_map(|(_, i)| i.clone()).collect();
        assert!(ids.len() > 1, "only one thread worked");
        assert!(!ids.contains(&thread::current().id()));
    }

    #[test]
    fn a_pool_inside_a_worker_runs_on_that_worker() {
        let states = run(4, vec![(); 4], Vec::new, |(), inner: &mut Vec<usize>, _| {
            let me = thread::current().id();
            let nested = run(
                4,
                vec![1, 2, 3],
                || 0,
                |_, n, _| {
                    assert_eq!(thread::current().id(), me);
                    *n += 1;
                },
            );
            inner.push(nested.len());
        });
        let lens: Vec<usize> = states.into_iter().flatten().collect();
        assert_eq!(lens, vec![1; 4], "each nested pool ran as one state");
    }

    #[test]
    fn no_seeds_means_no_work() {
        let states = run(8, Vec::<u8>::new(), || 0_u32, |_, n, _| *n += 1);
        assert!(states.iter().all(|n| *n == 0));
    }

    #[test]
    #[should_panic(expected = "boom")]
    fn a_panicking_item_reaches_the_caller_instead_of_hanging() {
        let _ = run(
            4,
            (0..64).collect(),
            || (),
            |n: i32, (), _| {
                assert!(n != 7, "boom");
            },
        );
    }

    #[test]
    fn at_most_eight_threads() {
        assert!((1..=8).contains(&threads()));
    }
}
