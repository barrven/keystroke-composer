//! Spreads work over the cores. Many small runs of a network, each on one core, take less time
//! than one after the other on all cores.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};

use rten::{RunOptions, ThreadPool};

use crate::Error;

/// Runs `work` for the numbers up to `count` and returns the results in order. `done` gets every
/// result on the calling thread as soon as it is there, and stops the work if it fails.
pub fn in_parallel<T: Send>(
    count: usize,
    work: impl Fn(usize, &RunOptions) -> Result<T, Error> + Sync,
    mut done: impl FnMut(usize) -> Result<(), Error>,
) -> Result<Vec<T>, Error> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (sender, receiver) = mpsc::channel();
    let mut results: Vec<Option<T>> = (0..count).map(|_| None).collect();
    std::thread::scope(|scope| {
        for _ in 0..cores.min(count) {
            let (sender, next, stop, work) = (sender.clone(), &next, &stop, &work);
            scope.spawn(move || {
                let one_core = Arc::new(ThreadPool::with_num_threads(1));
                let options = RunOptions::default().with_thread_pool(Some(one_core));
                while !stop.load(Ordering::Relaxed) {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= count || sender.send((index, work(index, &options))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        for (finished, (index, result)) in receiver.iter().enumerate() {
            match result.and_then(|result| done(finished + 1).map(|()| result)) {
                Ok(result) => results[index] = Some(result),
                Err(error) => {
                    stop.store(true, Ordering::Relaxed);
                    return Err(error);
                }
            }
        }
        Ok(())
    })?;
    let all: Option<Vec<T>> = results.into_iter().collect();
    all.ok_or_else(|| Error::Model("a part of the work failed".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_keep_their_order() {
        let results = in_parallel(50, |i, _| Ok(i * 2), |_| Ok(()));
        assert_eq!(results, Ok((0..50).map(|i| i * 2).collect()));
        assert_eq!(in_parallel(0, |i, _| Ok(i), |_| Ok(())), Ok(vec![]));
    }

    #[test]
    fn stops_when_canceled() {
        let done = |count| if count == 3 { Err(Error::Canceled) } else { Ok(()) };
        assert_eq!(in_parallel(50, |i, _| Ok(i), done), Err(Error::Canceled));
    }
}
