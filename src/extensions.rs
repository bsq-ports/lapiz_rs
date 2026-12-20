//! `Lapiz::Zenject::ZenjectExtensions`: binder helpers.

use crate::{
    Result, callback,
    error::check_ptr,
    lapiz_raw::{
        self as raw, Il2CppObject, LapizFromBinder, LapizGameObjectCreationParameters, LapizInjectContext,
        LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder,
        LapizScopeConcreteIdArgConditionCopyNonLazyBinder,
    },
};
use std::ptr::NonNull;

/// Binds a view controller on a new inactive `GameObject` with a `Canvas`, and
/// swaps in a `VRGraphicRaycaster` once Zenject instantiates it.
///
/// `on_instantiated`, if given, runs after that with the inject context and the
/// new view controller.
///
/// # Safety
/// `binder` must be a valid `Zenject.FromBinder*`.
pub unsafe fn from_new_component_as_view_controller<F>(
    binder: *mut LapizFromBinder,
    on_instantiated: Option<F>,
) -> Result<NonNull<LapizScopeConcreteIdArgConditionCopyNonLazyBinder>>
where
    F: Fn(*mut LapizInjectContext, *mut Il2CppObject) + Send + Sync + 'static,
{
    let callback = on_instantiated.map_or_else(callback::no_instantiated, callback::instantiated);
    check_ptr(unsafe { raw::lapiz_from_new_component_as_view_controller(binder, callback) })
}

/// Binds a component on a new `GameObject`. Passing null for
/// `game_object_info` uses default `GameObjectCreationParameters`.
///
/// # Safety
/// `binder` must be a valid `Zenject.FromBinder*`, and `game_object_info` null
/// or a valid `Zenject.GameObjectCreationParameters*`.
pub unsafe fn from_new_component_on_new_game_object(
    binder: *mut LapizFromBinder,
    game_object_info: *mut LapizGameObjectCreationParameters,
) -> Result<NonNull<LapizNameTransformScopeConcreteIdArgConditionCopyNonLazyBinder>> {
    check_ptr(unsafe { raw::lapiz_from_new_component_on_new_game_object(binder, game_object_info) })
}
