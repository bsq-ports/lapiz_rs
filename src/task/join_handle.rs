//! The handle to a task of either executor.

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

use async_task::FallibleTask;

use super::queue::cancelled;
use crate::Result;

/// A task started by [`UnityExecutor::spawn`](super::UnityExecutor::spawn) or
/// [`PlayerLoopExecutor::spawn`](super::PlayerLoopExecutor::spawn). Await it,
/// from any runtime, for its output. Fails if the executor stops first, as an
/// [`UnityExecutor`](super::UnityExecutor) does when its container is disposed.
///
/// Dropping the handle detaches the task, which keeps running. Use
/// [`cancel`](Self::cancel) to stop it.
#[derive(Debug)]
pub struct JoinHandle<T>(pub(super) Option<FallibleTask<T>>);

impl<T> JoinHandle<T> {
    /// Stops the task. The main thread drops its future on the next frame.
    pub fn cancel(mut self) {
        drop(self.0.take());
    }

    /// Whether the task has finished or was cancelled.
    pub fn is_finished(&self) -> bool {
        self.0.as_ref().is_none_or(FallibleTask::is_finished)
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // Only `cancel` and `drop` empty the handle, and both consume it.
        let task = self.0.as_mut().expect("JoinHandle polled after it was consumed");
        Pin::new(task).poll(cx).map(|output| output.ok_or_else(cancelled))
    }
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.detach();
        }
    }
}
