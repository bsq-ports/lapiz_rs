//! Turns Rust closures into the `{invoke, user_data, drop}` structs that the C
//! shim expects.
//!
//! The closure is boxed and leaked into `user_data`; the shim calls `drop` once
//! the last C++ copy of the callback is destroyed, which frees the box. Lapiz
//! may run the callback from any thread and from inside itself, so closures
//! must be `Fn + Send + Sync`. A panic inside a callback aborts the process,
//! because a panic cannot unwind out of an `extern "C"` function.

use std::ffi::c_void;

use crate::lapiz_raw::{
    Il2CppObject, LapizDiContainer, LapizInjectContext, LapizInstallCallback,
    LapizInstantiatedCallback, LapizMutateCallback, LapizRedecorateCallback,
    LapizSaberModelController, LapizSaberModelFactory, LapizSceneDecoratorContext,
};

fn into_user_data<F>(f: F) -> *mut c_void {
    Box::into_raw(Box::new(f)).cast()
}

unsafe extern "C" fn drop_box<F>(user_data: *mut c_void) {
    // SAFETY: user_data came from into_user_data::<F>, and the shim drops once.
    drop(unsafe { Box::from_raw(user_data.cast::<F>()) });
}

/// # Safety
/// `user_data` must come from [`into_user_data::<F>`] and not be dropped yet.
unsafe fn closure<'a, F>(user_data: *mut c_void) -> &'a F {
    unsafe { &*user_data.cast::<F>() }
}

pub(crate) fn install<F>(f: F) -> LapizInstallCallback
where
    F: Fn(*mut LapizDiContainer) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<F: Fn(*mut LapizDiContainer)>(ud: *mut c_void, container: *mut LapizDiContainer) {
        let f = unsafe { closure::<F>(ud) };
        f(container)
    }
    LapizInstallCallback {
        invoke: Some(invoke::<F>),
        user_data: into_user_data(f),
        drop: Some(drop_box::<F>),
    }
}

pub(crate) fn mutate<F>(f: F) -> LapizMutateCallback
where
    F: Fn(*mut LapizSceneDecoratorContext, *mut Il2CppObject) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<F: Fn(*mut LapizSceneDecoratorContext, *mut Il2CppObject)>(
        ud: *mut c_void,
        context: *mut LapizSceneDecoratorContext,
        instance: *mut Il2CppObject,
    ) {
        let f = unsafe { closure::<F>(ud) };
        f(context, instance)
    }
    LapizMutateCallback {
        invoke: Some(invoke::<F>),
        user_data: into_user_data(f),
        drop: Some(drop_box::<F>),
    }
}

pub(crate) fn instantiated<F>(f: F) -> LapizInstantiatedCallback
where
    F: Fn(*mut LapizInjectContext, *mut Il2CppObject) + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<F: Fn(*mut LapizInjectContext, *mut Il2CppObject)>(
        ud: *mut c_void,
        context: *mut LapizInjectContext,
        instance: *mut Il2CppObject,
    ) {
        let f = unsafe { closure::<F>(ud) };
        f(context, instance)
    }
    LapizInstantiatedCallback {
        invoke: Some(invoke::<F>),
        user_data: into_user_data(f),
        drop: Some(drop_box::<F>),
    }
}

pub(crate) fn no_instantiated() -> LapizInstantiatedCallback {
    LapizInstantiatedCallback { invoke: None, user_data: std::ptr::null_mut(), drop: None }
}

pub(crate) fn saber_factory<F>(f: F) -> LapizSaberModelFactory
where
    F: Fn() -> *mut LapizSaberModelController + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<F: Fn() -> *mut LapizSaberModelController>(
        ud: *mut c_void,
    ) -> *mut LapizSaberModelController {
        let f = unsafe { closure::<F>(ud) };
        f()
    }
    LapizSaberModelFactory {
        invoke: Some(invoke::<F>),
        user_data: into_user_data(f),
        drop: Some(drop_box::<F>),
    }
}

pub(crate) fn no_saber_factory() -> LapizSaberModelFactory {
    LapizSaberModelFactory { invoke: None, user_data: std::ptr::null_mut(), drop: None }
}

pub(crate) fn redecorate<F>(f: F) -> LapizRedecorateCallback
where
    F: Fn(*mut Il2CppObject) -> *mut Il2CppObject + Send + Sync + 'static,
{
    unsafe extern "C" fn invoke<F: Fn(*mut Il2CppObject) -> *mut Il2CppObject>(
        ud: *mut c_void,
        prefab: *mut Il2CppObject,
    ) -> *mut Il2CppObject {
        let f = unsafe { closure::<F>(ud) };
        f(prefab)
    }
    LapizRedecorateCallback {
        invoke: Some(invoke::<F>),
        user_data: into_user_data(f),
        drop: Some(drop_box::<F>),
    }
}
