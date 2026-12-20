//! `Lapiz::Objects`: prefab redecoration and object state snapshots.

use std::ptr::NonNull;

use crate::{
    Result, callback,
    error::{check, check_ptr},
    lapiz_raw::{self as raw, Il2CppObject, Il2CppReflectionType, LapizDiContainer, LapizTransform},
};

/// A snapshot of a transform's children: `Lapiz::Objects::ObjectStateContainer`.
///
/// Records each descendant's active state, local pose, scale and parent, so
/// [`revert`](Self::revert) can restore them. Freed on drop.
#[derive(Debug)]
pub struct ObjectStateContainer(NonNull<raw::LapizObjectStateContainer>);

impl ObjectStateContainer {
    /// Snapshots every descendant of `main_parent`.
    ///
    /// Fails if `main_parent` is null or its Unity object was destroyed.
    ///
    /// # Safety
    /// `main_parent` must be null or a valid `UnityEngine.Transform*`.
    pub unsafe fn new(main_parent: *mut LapizTransform) -> Result<Self> {
        check_ptr(unsafe { raw::lapiz_object_state_container_new(main_parent) }).map(Self)
    }

    /// Restores every snapshotted object that still exists.
    pub fn revert(&mut self) -> Result<()> {
        check(unsafe { raw::lapiz_object_state_container_revert(self.0.as_ptr()) })
    }
}

impl Drop for ObjectStateContainer {
    fn drop(&mut self) {
        unsafe { raw::lapiz_object_state_container_free(self.0.as_ptr()) }
    }
}

/// A prefab redecorator: `Lapiz::Objects::TemplateRedecoratorRegistration`.
///
/// Before Zenject instantiates the prefab stored in field `contract` of the
/// container type, Lapiz passes it to your callback, and uses the object the
/// callback returns.
///
/// The registration is a managed il2cpp object. Bind it with
/// [`bind`](Self::bind) in the same install callback that created it, before
/// the garbage collector can reclaim it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RedecoratorRegistration(NonNull<raw::LapizRedecoratorRegistration>);

impl RedecoratorRegistration {
    /// Creates a registration.
    ///
    /// * `contract`: the prefab's field name on the container type, for example
    ///   `_normalBasicNotePrefab` on `BeatmapObjectsInstaller`.
    /// * `prefab_type`, `container_type`: `System.Type` objects for the prefab
    ///   and the type that holds it.
    /// * `priority`: higher runs first.
    /// * `chain`: whether lower-priority redecorators still run afterwards.
    ///
    /// # Safety
    /// `prefab_type` and `container_type` must be valid `System.Type*`.
    pub unsafe fn new<F>(
        contract: &str,
        prefab_type: *mut Il2CppReflectionType,
        container_type: *mut Il2CppReflectionType,
        priority: i32,
        chain: bool,
        redecorate: F,
    ) -> Result<Self>
    where
        F: Fn(*mut Il2CppObject) -> *mut Il2CppObject + Send + Sync + 'static,
    {
        check_ptr(unsafe {
            raw::lapiz_redecorator_registration_new(
                contract.as_ptr().cast(),
                contract.len(),
                prefab_type,
                container_type,
                priority,
                chain,
                callback::redecorate(redecorate),
            )
        })
        .map(Self)
    }

    /// Binds the registration into the first ancestor of `container`, as
    /// Lapiz's `RegisterRedecorator` does. Call it from an install callback.
    ///
    /// # Safety
    /// `container` must be a valid `Zenject.DiContainer*`, and `self` must not
    /// have been garbage collected.
    pub unsafe fn bind(self, container: *mut LapizDiContainer) -> Result<()> {
        check(unsafe { raw::lapiz_redecorator_registration_bind(self.as_ptr(), container) })
    }

    /// The underlying `TemplateRedecoratorRegistration*`.
    pub fn as_ptr(self) -> *mut raw::LapizRedecoratorRegistration {
        self.0.as_ptr()
    }
}
