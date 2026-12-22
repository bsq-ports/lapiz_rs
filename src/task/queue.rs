//! The run queue behind both executors: tasks that the main thread polls once
//! per frame.

use std::{
    cell::RefCell,
    future::Future,
    mem,
    sync::{Arc, Mutex},
};

use async_task::{FallibleTask, Runnable};

use crate::Error;

/// Starts `future` on the queue's executor and returns its task.
pub(super) fn start<F>(queue: &Arc<Queue>, future: F) -> FallibleTask<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let queue = Arc::clone(queue);
    let (runnable, task) = async_task::spawn(future, move |runnable| queue.push(runnable));
    runnable.schedule();
    task.fallible()
}

thread_local! {
    /// While [`run_woken`] wakes tasks, the ones it woke. `Queue::push` runs
    /// inside `Waker::wake`, which cannot pass this as an argument.
    static WOKEN: RefCell<Option<Vec<Runnable>>> = const { RefCell::new(None) };
}

/// Calls `wake`, then polls the executor tasks that it woke, instead of leaving
/// them for the next frame. Only call this on the main thread.
pub(super) fn run_woken(wake: impl FnOnce()) {
    WOKEN.set(Some(Vec::new()));
    wake();
    for runnable in WOKEN.take().into_iter().flatten() {
        runnable.run();
    }
}

/// Tasks to poll on the next frame, or `None` once closed.
#[derive(Debug)]
pub(crate) struct Queue(Mutex<Option<Vec<Runnable>>>);

impl Queue {
    fn push(&self, runnable: Runnable) {
        let rejected = match &mut *self.0.lock().unwrap() {
            Some(ready) => {
                WOKEN.with_borrow_mut(|woken| woken.as_mut().unwrap_or(ready).push(runnable));
                None
            }
            None => Some(runnable),
        };
        // Dropping a runnable cancels its task, which can wake other tasks and
        // so lock the queue again.
        drop(rejected);
    }

    /// Polls every task that was ready when the frame began. Tasks woken
    /// meanwhile wait for the next frame, so a task that wakes itself cannot
    /// stall the game.
    pub(crate) fn run(&self) {
        let ready = self.0.lock().unwrap().as_mut().map(mem::take);
        for runnable in ready.into_iter().flatten() {
            runnable.run();
        }
    }

    /// Cancels the ready tasks. The others are cancelled when they next wake.
    pub(crate) fn close(&self) {
        let ready = self.0.lock().unwrap().take();
        drop(ready);
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self(Mutex::new(Some(Vec::new())))
    }
}

pub(super) fn cancelled() -> Error {
    Error::new("the executor stopped before the task finished: its container was disposed")
}
