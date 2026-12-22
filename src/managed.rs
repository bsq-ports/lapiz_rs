//! Support for the il2cpp types that lapiz_rs declares with merge-rs's
//! `merge_type!`, next to the code that uses them:
//!
//! | Type | Declared in | Used for |
//! | --- | --- | --- |
//! | `MainThreadExecutor` | `task::executor` | the installer runtime, ticked by Zenject |
//! | `FutureEnumerator` | `coroutine::enumerator` | Rust futures as Unity coroutines |
//! | `Callback` | here | delegates (`Action`, player-loop steps) that call Rust |
//!
//! ```text
//!  build time                                       game start (Merge qmod)
//!  merge_type! ── mergegen ──> lapiz_rs.json
//!       build.rs renames ──> mymod.lapiz_rs.json ──> LapizRs.mymod.MainThreadExecutor
//!                                    (shipped by the mod)    LapizRs.mymod.FutureEnumerator
//!                                                            LapizRs.mymod.Callback
//! ```
//!
//! Every mod links its own copy of lapiz_rs, so each mod's types live in their
//! own namespace, named after the `.so` given as `LAPIZ_RS_CODE_FILE`
//! ([`namespace`]). Merge points their
//! methods at the `extern "C"` functions that `merge_type!` generates, in that
//! `.so`, which call the methods with the object as `self`.
//!
//! `merge_type!` also implements libil2cpp's `Type` for them, so
//! `T::class().instantiate::<T>()` makes one. Their manifest namespace is
//! rewritten per mod, so each declares `runtime_namespace =
//! crate::managed::namespace` for its class lookup.
//!
//! Their Rust state is in `#[merge(native)]` fields, which the GC does not
//! scan, and which the finalizer that `merge_type!` generates drops.

use std::sync::OnceLock;

use bs_cordl::{
    System::{Action, IntPtr, Type as SystemType},
    UnityEngine::LowLevel::PlayerLoopSystem_UpdateFunction,
};
use libil2cpp::{Gc, Il2CppObject, MethodInfo, NonNullGc, Type};
use merge_rs_macros::merge_type;

use crate::Result;

/// A C# `Action` that calls `f`, on whichever thread invokes it.
pub(crate) fn action(f: impl Fn() + Send + Sync + 'static) -> Result<Gc<Action>> {
    let (target, method) = Callback::delegate(f);
    Ok(Action::New(target, method)?)
}

/// A player-loop step's delegate that calls `f`.
pub(crate) fn update_function(f: impl Fn() + Send + Sync + 'static) -> Result<Gc<PlayerLoopSystem_UpdateFunction>> {
    let (target, method) = Callback::delegate(f);
    Ok(PlayerLoopSystem_UpdateFunction::New(target, method)?)
}

/// The `System.Type` of `T`.
pub(crate) fn system_type<T: Type>() -> Gc<SystemType> {
    let object = Gc::<Il2CppObject>::from_ref(T::class().ty().reflection_object());
    object.cast().expect("a reflection type is a System.Type")
}

/// The namespace of this mod's types: `LapizRs.mymod` when built with
/// `LAPIZ_RS_CODE_FILE=libmymod.so`. build.rs writes it into the manifest too.
pub(crate) fn namespace() -> &'static str {
    env!("LAPIZ_RS_NAMESPACE")
}

merge_type! {
    /// The target of a delegate that calls a Rust closure.
    #[merge(namespace = "LapizRs", runtime_namespace = crate::managed::namespace)]
    pub class Callback : bs_cordl::System::Object {
        /// Set by `delegate`, the only maker of these objects.
        #[merge(native)]
        closure: Option<Box<Closure>>,
    }

    export impl Callback {
        #[allow(non_snake_case)]
        pub fn Invoke(&self) {
            if let Some(closure) = &self.closure {
                closure();
            }
        }
    }
}

impl Callback {
    /// What a delegate that calls `f` is made from: a new `Callback`, and its
    /// `Invoke` method.
    fn delegate(f: impl Fn() + Send + Sync + 'static) -> (Gc<Il2CppObject>, IntPtr) {
        static INVOKE: OnceLock<&'static MethodInfo> = OnceLock::new();
        let invoke = INVOKE.get_or_init(|| {
            Self::class().find_method_unchecked("Invoke", 0).expect("merge_type! exports Callback.Invoke")
        });
        let target = Self::class().instantiate::<Self>();
        target.closure = Some(Box::new(Box::new(f)));
        // C#'s `new Action(target.Invoke)` passes the `MethodInfo*` as the
        // IntPtr, which bs_cordl declares as an object pointer.
        let method = IntPtr { m_value: Gc::new(std::ptr::from_ref(*invoke).cast::<Il2CppObject>().cast_mut()) };
        (NonNullGc::from_mut(target).type_cast::<Il2CppObject>().into(), method)
    }
}

// ---- details -------------------------------------------------------------------

/// A boxed closure, boxed again: a native field must be valid when zeroed,
/// which `Option<Box<T>>` is (as `None`) only for a sized `T`.
type Closure = Box<dyn Fn() + Send + Sync>;
