//! `Lapiz::Affinity`: hooks whose lifetime follows a Zenject container.
//!
//! An affinity hook is installed when its container's bindings are ready and
//! uninstalled when the container is disposed, so a hook installed at
//! [`Location::GAME_CORE`](crate::Location::GAME_CORE) only runs during a level.
//! Ordering against other mods' hooks on the same method is set with
//! [`HookBuilder::before`], [`HookBuilder::after`] and
//! [`HookBuilder::final_hook`], and is enforced by flamingo.
//!
//! Declare hooks with [`affinity_hook!`](crate::affinity_hook), then install
//! them from a [`Zenjector::install`](crate::Zenjector::install) callback:
//!
//! ```no_run
//! use lapiz_rs::{Location, Zenjector, affinity::HookTarget};
//! use lapiz_rs::libil2cpp::{Il2CppObject, MethodInfo};
//!
//! lapiz_rs::affinity_hook! {
//!     fn game_core_on_destroy(this: *mut Il2CppObject) {
//!         // Runs only while a level is loaded.
//!         unsafe { original(this) }
//!     }
//! }
//!
//! # fn find_method() -> &'static MethodInfo { unimplemented!() }
//! fn late_load() -> lapiz_rs::Result<()> {
//!     let target = HookTarget::Method(find_method()); // e.g. Il2CppClass::find_method
//!     Zenjector::get("my-mod", "0.1.0", 0)?.install(Location::GAME_CORE, move |container| {
//!         unsafe { game_core_on_destroy::builder("my-mod", target) }
//!             .after("other-mod")
//!             .install(container)
//!             .expect("hook target not found");
//!     })
//! }
//! # fn main() { let _ = late_load; }
//! ```
//!
//! A hook's signature is the C# method's: `this` first for instance methods,
//! then the method's parameters. il2cpp's native functions also take a
//! trailing `const MethodInfo*`; the macro adds and forwards it for you.
//!
//! Unlike Lapiz's `MAKE_AFFINITY_HOOK_MATCH`, nothing checks the hook's
//! signature against the target method: a mismatch builds fine and crashes in
//! game.

use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::atomic::AtomicPtr,
};

use libil2cpp::{Gc, Il2CppClass, Il2CppObject, MethodInfo, RefType};

use crate::{Result, class, error::check_ptr, lapiz_raw as raw, zenject::DiContainer};

/// What an affinity hook replaces.
#[derive(Debug, Clone, Copy)]
pub enum HookTarget {
    /// A native function address. It is called with the il2cpp convention:
    /// the hook's parameters plus a trailing `const MethodInfo*`.
    Address(*mut c_void),
    /// An il2cpp method; its `methodPointer` is hooked.
    Method(&'static MethodInfo),
}

// SAFETY: both variants refer to immutable, process-wide code or metadata;
// the enum never dereferences an address itself.
unsafe impl Send for HookTarget {}
unsafe impl Sync for HookTarget {}

/// A GC-safe slot that holds a hook's injected object while the hook is
/// installed. [`affinity_hook!`](crate::affinity_hook) makes one per
/// `#[inject(T)]` hook.
#[derive(Debug)]
pub struct InjectedSlot(NonNull<raw::LapizInjectedSlot>);

// SAFETY: the slot is a heap safe_ptr that is never freed. Lapiz writes it on
// the main thread when the hook installs; readers only load the pointer.
unsafe impl Send for InjectedSlot {}
unsafe impl Sync for InjectedSlot {}

impl InjectedSlot {
    /// Allocates an empty slot. It is never freed, so create slots in statics.
    pub fn new() -> Self {
        Self(NonNull::new(unsafe { raw::lapiz_injected_slot_new() }).expect("lapiz_injected_slot_new returned null"))
    }

    /// The injected object, or null while the hook is not installed.
    ///
    /// # Safety
    /// The slot must belong to a hook built with `inject::<T>`.
    pub unsafe fn get<T: RefType>(&self) -> Gc<T> {
        Gc::new(unsafe { raw::lapiz_injected_slot_get(self.0.as_ptr()) }.cast::<T>())
    }

    fn as_ptr(&self) -> *mut raw::LapizInjectedSlot {
        self.0.as_ptr()
    }
}

impl Default for InjectedSlot {
    fn default() -> Self {
        Self::new()
    }
}

/// Configures and installs one affinity hook: Lapiz's `AffinityHookBuilder`.
///
/// Usually made by the `builder` function that
/// [`affinity_hook!`](crate::affinity_hook) generates.
#[derive(Debug)]
#[must_use = "a hook does nothing until `install` is called"]
pub struct HookBuilder {
    name: &'static str,
    hook: *mut c_void,
    trampoline: &'static AtomicPtr<c_void>,
    target: HookTarget,
    mod_id: String,
    mod_version: String,
    mod_version_long: u64,
    before: Vec<String>,
    after: Vec<String>,
    is_final: bool,
    injected: Option<(*mut Il2CppClass, &'static InjectedSlot)>,
}

impl HookBuilder {
    /// Starts a hook named `name`, owned by the mod `mod_id`.
    ///
    /// # Safety
    /// `hook` must be an `extern "C"` function with exactly `target`'s
    /// signature, `target` must be valid, and `trampoline` must belong to this
    /// hook alone.
    pub unsafe fn new(
        name: &'static str,
        hook: *mut c_void,
        trampoline: &'static AtomicPtr<c_void>,
        mod_id: &str,
        target: HookTarget,
    ) -> Self {
        Self {
            name,
            hook,
            trampoline,
            target,
            mod_id: mod_id.to_owned(),
            mod_version: String::new(),
            mod_version_long: 0,
            before: Vec::new(),
            after: Vec::new(),
            is_final: false,
            injected: None,
        }
    }

    /// Sets the mod version Lapiz records on the hook handle.
    pub fn version(mut self, version: &str, version_long: u64) -> Self {
        self.mod_version = version.to_owned();
        self.mod_version_long = version_long;
        self
    }

    /// Runs this hook before (called earlier than) every hook of `mod_id`.
    pub fn before(mut self, mod_id: &str) -> Self {
        self.before.push(mod_id.to_owned());
        self
    }

    /// Runs this hook after (called later than) every hook of `mod_id`.
    pub fn after(mut self, mod_id: &str) -> Self {
        self.after.push(mod_id.to_owned());
        self
    }

    /// Makes this the final hook, closest to the original function. (`final`
    /// is a reserved word in Rust.)
    pub fn final_hook(mut self) -> Self {
        self.is_final = true;
        self
    }

    /// When the hook installs, resolves a `T` from the container and stores it
    /// in `slot`: Lapiz's `MAKE_AFFINITY_HOOK_INJECTED`. Hooks declared with
    /// `#[inject(T)]` call this for you.
    ///
    /// # Panics
    /// If `T`'s class cannot be found.
    pub fn inject<T: RefType>(mut self, slot: &'static InjectedSlot) -> Self {
        self.injected = Some((class::ptr_of::<T>(), slot));
        self
    }

    /// Binds the hook's `HookHandle` into `container`. Zenject installs the
    /// hook once the container's bindings are ready, and uninstalls it when
    /// the container is disposed.
    ///
    /// Fails if the target cannot be resolved. If flamingo later refuses the
    /// hook, Lapiz aborts the game.
    pub fn install(self, container: &mut DiContainer) -> Result<HookHandle> {
        fn s(value: &str) -> raw::LapizStr {
            raw::LapizStr { data: value.as_ptr().cast(), len: value.len() }
        }
        let before: Vec<raw::LapizStr> = self.before.iter().map(|m| s(m)).collect();
        let after: Vec<raw::LapizStr> = self.after.iter().map(|m| s(m)).collect();
        let (target, method) = match self.target {
            HookTarget::Address(addr) => (addr, ptr::null()),
            HookTarget::Method(method) => (ptr::null_mut(), ptr::from_ref(method)),
        };
        let (injected_class, injected) = self
            .injected
            .map_or((ptr::null_mut(), ptr::null_mut()), |(class, slot)| (class, slot.as_ptr()));

        let desc = raw::LapizAffinityHook {
            mod_id: s(&self.mod_id),
            mod_version: s(&self.mod_version),
            mod_version_long: self.mod_version_long,
            name: s(self.name),
            target,
            method,
            hook: self.hook,
            trampoline: self.trampoline.as_ptr(),
            before: before.as_ptr(),
            before_len: before.len(),
            after: after.as_ptr(),
            after_len: after.len(),
            is_final: self.is_final,
            injected_class,
            injected,
        };
        check_ptr(unsafe { raw::lapiz_affinity_hook_install(&desc, container) }).map(HookHandle)
    }
}

/// An installed hook's `Lapiz::Affinity::HookHandle`.
///
/// It is a managed object kept alive by the container it was bound into, and
/// can also be resolved from that container by id `"mod_id:hook_name"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HookHandle(NonNull<raw::LapizHookHandle>);

impl HookHandle {
    /// Wraps a `HookHandle*`, for example one resolved from a container.
    ///
    /// # Safety
    /// `ptr` must be a valid `Lapiz.Affinity.HookHandle*`.
    pub unsafe fn from_ptr(ptr: NonNull<raw::LapizHookHandle>) -> Self {
        Self(ptr)
    }

    /// The underlying `HookHandle*`.
    pub fn as_ptr(self) -> *mut raw::LapizHookHandle {
        self.0.as_ptr()
    }

    /// The handle as an il2cpp object.
    ///
    /// # Safety
    /// The container it was bound into must still be alive.
    pub unsafe fn as_object<'a>(self) -> &'a mut Il2CppObject {
        unsafe { &mut *self.as_ptr().cast() }
    }

    /// Whether the hook is currently installed.
    ///
    /// # Safety
    /// The container it was bound into must still be alive.
    pub unsafe fn is_installed(self) -> bool {
        unsafe { raw::lapiz_hook_handle_is_installed(self.as_ptr()) }
    }

    /// Uninstalls the hook before its container is disposed. Returns false if
    /// it was not installed or flamingo could not remove it.
    ///
    /// # Safety
    /// The container it was bound into must still be alive.
    pub unsafe fn uninstall(self) -> bool {
        unsafe { raw::lapiz_hook_handle_uninstall(self.as_ptr()) }
    }
}

/// Support code for [`affinity_hook!`]. Not part of the public API.
#[doc(hidden)]
pub mod __private {
    use std::cell::Cell;

    use libil2cpp::MethodInfo;

    thread_local! {
        static CURRENT_METHOD: Cell<*const MethodInfo> = const { Cell::new(std::ptr::null()) };
    }

    /// Records the `MethodInfo` a hook was called with until the guard drops.
    pub struct MethodScope {
        previous: *const MethodInfo,
    }

    impl Drop for MethodScope {
        fn drop(&mut self) {
            CURRENT_METHOD.with(|current| current.set(self.previous));
        }
    }

    pub fn enter(method: *const MethodInfo) -> MethodScope {
        MethodScope {
            previous: CURRENT_METHOD.with(|current| current.replace(method)),
        }
    }

    /// The `MethodInfo` of the innermost running hook on this thread, or null.
    pub fn current_method() -> *const MethodInfo {
        CURRENT_METHOD.with(Cell::get)
    }
}

/// Declares an affinity hook: Lapiz's `MAKE_AFFINITY_HOOK`, or with
/// `#[inject(T)]`, `MAKE_AFFINITY_HOOK_INJECTED`.
///
/// Write the C# method's signature: `this` first for instance methods, then
/// its parameters. il2cpp passes native methods a trailing `const MethodInfo*`;
/// the generated `hook` takes it, and `original` passes it on, so it never
/// appears in your code.
///
/// ```no_run
/// use lapiz_rs::libil2cpp::{Il2CppObject, unsafe_impl_reference_type};
///
/// #[repr(C)]
/// pub struct PauseController { object: Il2CppObject }
/// unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for PauseController.object => PauseController);
///
/// #[repr(C)]
/// pub struct GameplayCoreSceneSetupData { object: Il2CppObject }
/// unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for GameplayCoreSceneSetupData.object => GameplayCoreSceneSetupData);
///
/// lapiz_rs::affinity_hook! {
///     #[inject(GameplayCoreSceneSetupData)] // optional; must come first
///     /// Other attributes and docs.
///     pub fn pause(this: &mut PauseController) {
///         // `injected()` returns the injected `Gc<T>` (only with #[inject]).
///         let _setup = injected();
///         // `original(args...)` calls the next hook or the original function.
///         unsafe { original(this) }
///     }
/// }
/// # fn main() {}
/// ```
///
/// See `examples/affinity.rs` for installing it.
///
/// This expands to a module `name` with:
///
/// * `hook`: the `extern "C"` replacement function, containing the body. It
///   takes your parameters plus il2cpp's trailing `*const MethodInfo`.
/// * `unsafe fn original(...)`: calls the trampoline with your arguments and
///   the `MethodInfo` this hook received (null when called outside the hook).
///   Panics if the hook is not installed.
/// * `TRAMPOLINE`: where flamingo stores the next function in the chain.
/// * `fn injected() -> Gc<T>`: with `#[inject(T)]`, the injected object, or
///   null while the hook is not installed.
/// * `unsafe fn builder(mod_id, target) -> HookBuilder`.
///
/// The body is inside that module, which glob-imports its parent, so it can
/// use the parent's names. Invoke the macro at module level: inside a function,
/// the parent is the enclosing module, so the function's own `use` items are
/// not visible to the body or the signature.
#[macro_export]
macro_rules! affinity_hook {
    (
        #[inject($inject:ty)]
        $(#[$meta:meta])*
        $vis:vis fn $name:ident ( $($arg:ident : $ty:ty),* $(,)? ) $(-> $ret:ty)? $body:block
    ) => {
        $crate::affinity_hook! {
            @impl [$inject] $(#[$meta])* $vis fn $name($($arg: $ty),*) $(-> $ret)? $body
        }
    };
    (
        @impl [$($inject:ty)?]
        $(#[$meta:meta])*
        $vis:vis fn $name:ident ( $($arg:ident : $ty:ty),* ) $(-> $ret:ty)? $body:block
    ) => {
        $(#[$meta])*
        #[allow(dead_code)]
        $vis mod $name {
            #[allow(unused_imports)]
            use super::*;

            /// Where flamingo stores the next function in the hook chain.
            /// Null while the hook is not installed.
            pub static TRAMPOLINE: ::std::sync::atomic::AtomicPtr<::std::ffi::c_void> =
                ::std::sync::atomic::AtomicPtr::new(::std::ptr::null_mut());

            /// The replacement function flamingo installs.
            pub extern "C" fn hook(
                $($arg: $ty,)*
                method: *const $crate::libil2cpp::MethodInfo,
            ) $(-> $ret)? {
                let _method_scope = $crate::affinity::__private::enter(method);
                $body
            }

            /// Calls the next hook in the chain, or the original function.
            ///
            /// # Safety
            /// The arguments must be valid for the hooked method.
            ///
            /// # Panics
            /// If the hook is not installed.
            pub unsafe fn original($($arg: $ty),*) $(-> $ret)? {
                let ptr = TRAMPOLINE.load(::std::sync::atomic::Ordering::Acquire);
                assert!(
                    !ptr.is_null(),
                    concat!("affinity hook `", stringify!($name), "` called original() while not installed"),
                );
                // SAFETY: flamingo stored the address of a function with this
                // signature, since `hook` has it and both share a target.
                let original: unsafe extern "C" fn(
                    $($ty,)*
                    *const $crate::libil2cpp::MethodInfo,
                ) $(-> $ret)? =
                    unsafe { ::std::mem::transmute::<*mut ::std::ffi::c_void, _>(ptr) };
                unsafe { original($($arg,)* $crate::affinity::__private::current_method()) }
            }

            $(
                static INJECTED: ::std::sync::LazyLock<$crate::affinity::InjectedSlot> =
                    ::std::sync::LazyLock::new($crate::affinity::InjectedSlot::new);

                /// The injected object, or null while the hook is not installed.
                pub fn injected() -> $crate::libil2cpp::Gc<$inject> {
                    // SAFETY: `builder` registers INJECTED for this type only.
                    unsafe { INJECTED.get::<$inject>() }
                }
            )?

            /// Starts installing this hook for the mod `mod_id`.
            ///
            /// # Safety
            /// `target` must be valid, take this hook's parameters, and use
            /// il2cpp's convention (a trailing `const MethodInfo*`).
            pub unsafe fn builder(mod_id: &str, target: $crate::affinity::HookTarget) -> $crate::affinity::HookBuilder {
                let hook_fn: extern "C" fn(
                    $($ty,)*
                    *const $crate::libil2cpp::MethodInfo,
                ) $(-> $ret)? = hook;
                let builder = unsafe {
                    $crate::affinity::HookBuilder::new(
                        stringify!($name),
                        hook_fn as *mut ::std::ffi::c_void,
                        &TRAMPOLINE,
                        mod_id,
                        target,
                    )
                };
                $( let builder = builder.inject::<$inject>(&INJECTED); )?
                builder
            }
        }
    };
    (
        $(#[$meta:meta])*
        $vis:vis fn $name:ident ( $($arg:ident : $ty:ty),* $(,)? ) $(-> $ret:ty)? $body:block
    ) => {
        $crate::affinity_hook! {
            @impl [] $(#[$meta])* $vis fn $name($($arg: $ty),*) $(-> $ret)? $body
        }
    };
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use libil2cpp::MethodInfo;

    crate::affinity_hook! {
        fn add_then_double(x: i32) -> i32 {
            unsafe { original(x + 1) }
        }
    }

    crate::affinity_hook! {
        fn unit_return(_x: u8) {}
    }

    crate::affinity_hook! {
        #[inject(libil2cpp::Il2CppObject)]
        /// Doc comments after #[inject] are kept.
        fn injected_hook(x: i32) -> i32 {
            x
        }
    }

    crate::affinity_hook! {
        fn forwards_method(x: usize) -> usize {
            unsafe { original(x) }
        }
    }

    extern "C" fn double(x: i32, _method: *const MethodInfo) -> i32 {
        x * 2
    }

    /// Returns the `MethodInfo` pointer it was given, as an address.
    extern "C" fn method_address(_x: usize, method: *const MethodInfo) -> usize {
        method as usize
    }

    #[test]
    fn hook_calls_original_through_trampoline() {
        // Stand in for flamingo writing the trampoline on install.
        add_then_double::TRAMPOLINE.store(double as *mut _, Ordering::Release);
        assert_eq!(add_then_double::hook(4, std::ptr::null()), 10);
        assert_eq!(unsafe { add_then_double::original(4) }, 8);
    }

    #[test]
    fn original_forwards_the_hooks_method_info() {
        forwards_method::TRAMPOLINE.store(method_address as *mut _, Ordering::Release);
        let method = 0x1234 as *const MethodInfo;
        assert_eq!(forwards_method::hook(0, method), 0x1234);
        // Outside the hook there is no MethodInfo to forward.
        assert_eq!(unsafe { forwards_method::original(0) }, 0);
    }

    #[test]
    fn method_scopes_nest() {
        let outer = 0x10 as *const MethodInfo;
        let inner = 0x20 as *const MethodInfo;
        let _outer = super::__private::enter(outer);
        {
            let _inner = super::__private::enter(inner);
            assert_eq!(super::__private::current_method(), inner);
        }
        assert_eq!(super::__private::current_method(), outer);
    }

    #[test]
    #[should_panic(expected = "called original() while not installed")]
    fn original_panics_when_not_installed() {
        unsafe { unit_return::original(1) }
    }

    /// Never called: pins the signatures the `#[inject]` form generates. (Calling
    /// them needs the Android-only shim.)
    #[allow(dead_code)]
    fn inject_form_signatures() {
        let _: fn() -> libil2cpp::Gc<libil2cpp::Il2CppObject> = injected_hook::injected;
        let _: unsafe fn(&str, super::HookTarget) -> super::HookBuilder = injected_hook::builder;
    }

    #[test]
    fn inject_form_keeps_the_body() {
        assert_eq!(injected_hook::hook(3, std::ptr::null()), 3);
    }
}
