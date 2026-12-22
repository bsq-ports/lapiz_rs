//! The player-loop runtime: futures polled from steps that it adds to Unity's
//! player loop, with no Zenject container. C#'s UniTask works the same way.
//!
//! ```text
//!  ├─ physics ─┬─ update ───────┬─ render ─┬─ present ─┤ next frame
//!              │                │          │
//!     fixed_update            update     end_of_frame
//!   wait_for_fixed_update   spawned     wait_for_end_of_frame
//!   continues               tasks run   continues
//! ```
//!
//! The steps are typed with this mod's `LapizRs.<mod>.Callback` class, which is
//! how [`PlayerLoopExecutor::install`] finds them again. The player loop belongs
//! to the whole game, so if another mod replaces it, call `install` again.

use std::{
    future::{Future, poll_fn},
    mem, ptr,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use bs_cordl::{
    System::{IntPtr, Type as SystemType},
    UnityEngine::{
        LowLevel::{PlayerLoop, PlayerLoopSystem},
        PlayerLoop::{
            FixedUpdate_ScriptRunDelayedFixedFrameRate, PostLateUpdate_PlayerSendFrameComplete,
            Update_ScriptRunBehaviourUpdate,
        },
    },
};
use libil2cpp::{Gc, Il2CppArray, Type, write_barrier};

use super::{
    JoinHandle,
    queue::{self, Queue},
};
use crate::{
    Error, Result,
    managed::{self, system_type},
    signal::Signal,
};

/// Runs futures on the Unity main thread, from the player loop, for as long as
/// the game runs: the runtime that needs no Zenject container.
///
/// This is a handle: clones share one executor per mod, and any thread may use
/// them. [`install`](Self::install) it in your mod's scotland2 `load`, then
/// [`get`](Self::get) it from anywhere.
///
/// Installing it also sets up [`wait_for_end_of_frame`] and
/// [`wait_for_fixed_update`].
///
/// ```no_run
/// use lapiz_rs::task::{self, PlayerLoopExecutor};
///
/// // In scotland2's `load`.
/// let main = PlayerLoopExecutor::install()?;
/// main.spawn(async {
///     task::wait_for_end_of_frame().await?;
///     // The frame is rendered: read the screen here.
///     Ok::<_, lapiz_rs::Error>(())
/// });
/// # Ok::<_, lapiz_rs::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct PlayerLoopExecutor(Arc<Queue>);

impl PlayerLoopExecutor {
    /// Adds this mod's steps to the player loop, unless they are there already,
    /// and returns the executor. Call it in your mod's scotland2 `load`, or later
    /// on the Unity main thread. The steps run from the next frame on.
    pub fn install() -> Result<Self> {
        insert_steps()?;
        INSTALLED.store(true, Ordering::Release);
        Ok(Self(Arc::clone(&QUEUE)))
    }

    /// The executor, once [`install`](Self::install) has succeeded. Any thread.
    pub fn get() -> Option<Self> {
        INSTALLED.load(Ordering::Acquire).then(|| Self(Arc::clone(&QUEUE)))
    }

    /// Starts `future` on the main thread. It is first polled in the next update
    /// step.
    ///
    /// A panic inside the future aborts the game.
    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        JoinHandle(Some(queue::start(&self.0, future)))
    }

    /// Runs `future` on the main thread and returns its output to the caller,
    /// which may be on any runtime.
    ///
    /// Unlike with [`spawn`](Self::spawn), dropping the returned future cancels
    /// the work.
    pub async fn run<F>(&self, future: F) -> Result<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        queue::start(&self.0, future).await.ok_or_else(queue::cancelled)
    }
}

/// Waits until Unity has rendered the current frame, just before it is shown. Use
/// it to read the screen.
///
/// A task of either executor continues at that moment, not on the next frame,
/// so it can do what a coroutine does after C#'s
/// `yield return new WaitForEndOfFrame()`. It needs no game object, and any number
/// of these waits can run at once. If the task awaits something else, such as a
/// join handle whose task waits for this, it continues on the next frame.
///
/// On another runtime this works too, but the frame does not wait for it.
///
/// Fails unless [`PlayerLoopExecutor::install`] has succeeded. In a coroutine,
/// use [`coroutine::wait_for_end_of_frame`](crate::coroutine::wait_for_end_of_frame).
pub async fn wait_for_end_of_frame() -> Result<()> {
    require_installed()?;
    END_OF_FRAME.wait().await;
    Ok(())
}

/// Waits until the next physics step has run, like C#'s
/// `yield return new WaitForFixedUpdate()`.
///
/// Otherwise the same as [`wait_for_end_of_frame`]. A frame can have several
/// physics steps or none, and there are none while `Time.timeScale` is 0.
pub async fn wait_for_fixed_update() -> Result<()> {
    require_installed()?;
    FIXED_UPDATE.wait().await;
    Ok(())
}

/// Whether [`PlayerLoopExecutor::install`] has succeeded.
static INSTALLED: AtomicBool = AtomicBool::new(false);

/// The tasks of this mod's `PlayerLoopExecutor`.
static QUEUE: LazyLock<Arc<Queue>> = LazyLock::new(Arc::default);

static FIXED_UPDATE: Step = Step::new();
static END_OF_FRAME: Step = Step::new();

fn require_installed() -> Result<()> {
    match INSTALLED.load(Ordering::Acquire) {
        true => Ok(()),
        false => Err(Error::new("waiting for a moment in the frame needs `PlayerLoopExecutor::install`")),
    }
}

/// Adds the missing steps to a copy of the player loop, and makes Unity use it.
fn insert_steps() -> Result<()> {
    let own = system_type::<managed::Callback>();
    let mut root = PlayerLoop::GetCurrentPlayerLoop()?;
    insert_after::<FixedUpdate_ScriptRunDelayedFixedFrameRate>(&mut root, own, || FIXED_UPDATE.run())?;
    insert_after::<Update_ScriptRunBehaviourUpdate>(&mut root, own, || QUEUE.run())?;
    insert_after::<PostLateUpdate_PlayerSendFrameComplete>(&mut root, own, || END_OF_FRAME.run())?;
    PlayerLoop::SetPlayerLoop(root).map_err(Error::from)
}

/// Inserts a step of type `own` that calls `step` right after `Anchor`, unless
/// `Anchor`'s phase has one already.
fn insert_after<Anchor: Type>(root: &mut PlayerLoopSystem, own: Gc<SystemType>, step: fn()) -> Result<()> {
    let anchor = system_type::<Anchor>();
    let phases = root.subSystemList.as_mut().ok_or_else(|| Error::new("the player loop is empty"))?;
    for phase in phases.as_mut_slice() {
        let Some(systems) = phase.subSystemList.as_ref().map(|list| list.as_slice()) else { continue };
        let Some(i) = systems.iter().position(|system| is(system, anchor)) else { continue };
        if systems.iter().any(|system| is(system, own)) {
            return Ok(());
        }

        // A GC root until the array holds it.
        let function = managed::update_function(step)?.into_safe_ptr();
        let null = || IntPtr { m_value: Gc::null() };
        // The new array stores the copies with write barriers.
        let mut longer = systems.to_vec();
        longer.insert(i + 1, PlayerLoopSystem {
            _cordl_type: own,
            subSystemList: Gc::null(),
            updateDelegate: function.as_gc(),
            // Unity calls these if they are not null.
            updateFunction: null(),
            loopConditionFunction: null(),
        });
        phase.subSystemList = Il2CppArray::new(longer);
        // `phase` is itself an element of a managed array.
        write_barrier(phase);
        return Ok(());
    }
    Err(Error::new(format!("the player loop has no {}", Anchor::class())))
}

fn is(system: &PlayerLoopSystem, ty: Gc<SystemType>) -> bool {
    // IL2CPP has one `System.Type` object per type.
    ptr::eq(system._cordl_type.get_pointer(), ty.get_pointer())
}

/// A moment in the frame, and who waits for it.
struct Step(Mutex<Vec<Arc<Signal>>>);

impl Step {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    async fn wait(&self) {
        let signal = Arc::new(Signal::default());
        self.0.lock().unwrap().push(Arc::clone(&signal));
        poll_fn(|cx| signal.poll(cx)).await;
    }

    /// Runs the tasks that were waiting. If they wait again, that is for the next
    /// time.
    fn run(&self) {
        let waiting = mem::take(&mut *self.0.lock().unwrap());
        if !waiting.is_empty() {
            queue::run_woken(|| waiting.iter().for_each(|signal| signal.finish()));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::Step;
    use crate::{coroutine::yield_now, task::UnityExecutor};

    #[test]
    fn tasks_continue_inside_the_step() {
        static STEP: Step = Step::new();
        let executor = UnityExecutor::for_test();
        let progress = Arc::new(AtomicUsize::new(0));
        let counter = progress.clone();
        drop(executor.spawn(async move {
            STEP.wait().await;
            counter.store(1, Ordering::Relaxed);
            STEP.wait().await;
            counter.store(2, Ordering::Relaxed);
            yield_now().await;
            counter.store(3, Ordering::Relaxed);
        }));
        let progress = || progress.load(Ordering::Relaxed);

        executor.run_frame();
        assert_eq!(progress(), 0);
        STEP.run();
        assert_eq!(progress(), 1, "must not wait for the next frame, or run twice");
        executor.run_frame();
        assert_eq!(progress(), 1);
        STEP.run();
        assert_eq!(progress(), 2, "other waits are for the next frame");
        executor.run_frame();
        assert_eq!(progress(), 3);
    }

    #[test]
    fn a_step_leaves_other_tasks_for_the_next_frame() {
        static STEP: Step = Step::new();
        let executor = UnityExecutor::for_test();
        let waiting = executor.spawn(STEP.wait());
        executor.run_frame();
        let other = executor.spawn(async {});
        STEP.run();
        assert!(waiting.is_finished());
        assert!(!other.is_finished());
        executor.run_frame();
        assert!(other.is_finished());
    }

    #[test]
    fn cancelled_waits_are_dropped() {
        static STEP: Step = Step::new();
        let executor = UnityExecutor::for_test();
        let handle = executor.spawn(STEP.wait());
        executor.run_frame();
        handle.cancel();
        STEP.run();
        assert!(STEP.0.lock().unwrap().is_empty());
        executor.run_frame();
    }
}
