//! The installer runtime: a run queue owned by a Zenject container, which
//! empties it once per frame.
//!
//! ```text
//!  Zenjector::install ── UnityExecutor::install ──> MainThreadExecutor (il2cpp object,
//!                                                   bound into the container)
//!  every frame:   TickableManager ── ITickable.Tick ──> polls the ready tasks
//!  container end: Dispose ──> cancels the tasks
//! ```
//!
//! For a runtime that needs no container, see
//! [`PlayerLoopExecutor`](super::PlayerLoopExecutor).

use std::{future::Future, sync::Arc};

use bs_cordl::Zenject::DiContainer;
use libil2cpp::{Gc, Il2CppObject, NonNullGc, Type};
use merge_rs_macros::merge_type;

use super::{
    JoinHandle,
    queue::{Queue, cancelled, start},
};
use crate::Result;

/// Runs futures on the Unity main thread, for as long as the Zenject container
/// it was installed into lives.
///
/// This is a handle: clones share one executor, and any thread may use them.
/// Get one from [`install`](Self::install), from [`resolve`](Self::resolve), or
/// by injecting a [`MainThreadExecutor`] into an affinity hook.
/// 
/// Note that while technically this only runs if the installed container is alive, in practice the container lives as long as the game, so this executor does too.
/// Except in a soft shutdown, where the container is disposed and the executor stops running tasks. In that case, any tasks that are still running will be cancelled.
///
/// For tasks that must outlive containers, such as saving data during a soft
/// shutdown, use the [`PlayerLoopExecutor`](super::PlayerLoopExecutor), which
/// runs outside of Zenject.
#[derive(Debug, Clone)]
pub struct UnityExecutor(Arc<Queue>);

impl UnityExecutor {
    /// Binds an executor into `container`. Call this from a
    /// [`Zenjector::install`](crate::Zenjector::install) callback.
    ///
    /// If this mod already has one in `container` or a parent of it, that one
    /// is returned instead.
    ///
    /// When the container is disposed, unfinished tasks are cancelled: at once
    /// if they are ready to run, otherwise when they next wake.
    pub fn install(container: &mut DiContainer) -> Result<Self> {
        if let Some(existing) = Self::resolve(container)? {
            return Ok(existing);
        }
        let executor = Self(Arc::default());
        let object = MainThreadExecutor::new(Arc::clone(&executor.0));
        // Ticked and disposed with the container.
        container
            .BindInterfacesAndSelfTo_0::<Gc<MainThreadExecutor>>()?
            .FromInstance(object.type_cast::<Il2CppObject>().into())?
            .AsCached()?
            .NonLazy()?;
        Ok(executor)
    }

    /// This mod's executor in `container` or its closest parent that has one.
    pub fn resolve(container: &mut DiContainer) -> Result<Option<Self>> {
        let object = container.TryResolve_0::<Gc<MainThreadExecutor>>()?;
        Ok(object.as_ref().map(MainThreadExecutor::executor))
    }

    /// Starts `future` on the main thread. It is first polled on the next frame.
    ///
    /// A panic inside the future aborts the game.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        JoinHandle(Some(start(&self.0, future)))
    }

    /// Runs `future` on the main thread and returns its output to the caller,
    /// which may be on any runtime. Fails if the container is disposed first.
    ///
    /// Unlike with [`spawn`](Self::spawn), dropping the returned future cancels
    /// the work.
    pub async fn run<F>(&self, future: F) -> Result<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        start(&self.0, future).await.ok_or_else(cancelled)
    }
}

merge_type! {
    /// The il2cpp object that an [`UnityExecutor`] is bound as. Inject it to use the
    /// executor in an affinity hook:
    ///
    /// ```no_run
    /// # use lapiz_rs::libil2cpp::{Il2CppObject, unsafe_impl_reference_type};
    /// # #[repr(C)]
    /// # pub struct PauseController { object: Il2CppObject }
    /// # unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for PauseController.object => PauseController);
    /// use lapiz_rs::{affinity_hook, task::MainThreadExecutor};
    ///
    /// #[affinity_hook("", "PauseController", "Pause")]
    /// #[inject(MainThreadExecutor)]
    /// fn pause(this: &mut PauseController) {
    ///     pause.injected().executor().spawn(async { /* ... */ });
    ///     pause.original(this)
    /// }
    /// # fn main() {}
    /// ```
    ///
    /// Zenject ticks it every frame and disposes it with the container.
    #[merge(namespace = "LapizRs", runtime_namespace = crate::managed::namespace)]
    pub class MainThreadExecutor : bs_cordl::System::Object, bs_cordl::Zenject::ITickable, bs_cordl::System::IDisposable {
        /// Set by `new`, the only maker of these objects.
        #[merge(native)]
        queue: Option<Arc<Queue>>,
    }

    trait impl ITickable for MainThreadExecutor {
        fn Tick(&self) {
            self.queue().run();
        }
    }

    trait impl IDisposable for MainThreadExecutor {
        fn Dispose(&self) {
            self.queue().close();
        }
    }
}

impl MainThreadExecutor {
    /// The executor, which can outlive this object and move between threads.
    pub fn executor(&self) -> UnityExecutor {
        UnityExecutor(Arc::clone(self.queue()))
    }

    fn new(queue: Arc<Queue>) -> NonNullGc<Self> {
        let object = Self::class().instantiate::<Self>();
        object.queue = Some(queue);
        object.into()
    }

    fn queue(&self) -> &Arc<Queue> {
        self.queue.as_ref().expect("MainThreadExecutor::new sets the queue")
    }
}

/// `Zenject.ITickable`, for the `trait impl` above: bs_cordl has no traits.
#[allow(non_snake_case)]
pub trait ITickable {
    fn Tick(&self);
}

/// `System.IDisposable`, for the `trait impl` above.
#[allow(non_snake_case)]
pub trait IDisposable {
    fn Dispose(&self);
}

#[cfg(test)]
mod tests {
    use std::{
        future::{Future, pending},
        pin::pin,
        task::{Context, Poll, Waker},
    };

    use super::UnityExecutor;
    use crate::coroutine::yield_now;

    impl UnityExecutor {
        pub(crate) fn for_test() -> Self {
            Self(Default::default())
        }

        pub(crate) fn run_frame(&self) {
            self.0.run();
        }

        /// Runs frames until `future`, which is polled here, finishes.
        pub(crate) fn run_until<F: Future>(&self, future: F) -> F::Output {
            let mut future = pin!(future);
            let mut cx = Context::from_waker(Waker::noop());
            loop {
                if let Poll::Ready(output) = future.as_mut().poll(&mut cx) {
                    return output;
                }
                self.0.run();
                std::thread::yield_now();
            }
        }
    }

    #[test]
    fn spawned_task_resumes_on_the_next_frame() {
        let executor = UnityExecutor::for_test();
        let handle = executor.spawn(yield_now());
        executor.0.run();
        assert!(!handle.is_finished());
        executor.0.run();
        assert!(handle.is_finished());
    }

    #[test]
    fn run_returns_the_output() {
        let executor = UnityExecutor::for_test();
        assert_eq!(executor.run_until(executor.run(async { 42 })), Ok(42));
    }

    #[test]
    fn closing_cancels_ready_and_new_tasks() {
        let executor = UnityExecutor::for_test();
        let ready = executor.spawn(pending::<()>());
        executor.0.close();
        let new = executor.spawn(async {});
        assert!(executor.run_until(ready).is_err());
        assert!(executor.run_until(new).is_err());
    }
}
