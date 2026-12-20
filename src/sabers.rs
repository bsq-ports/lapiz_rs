//! `Lapiz::Sabers`: custom saber models.

use std::ptr::{self, NonNull};

use crate::{
    Result, callback,
    error::{check, check_ptr},
    lapiz_raw::{self as raw, Il2CppClass, LapizDiContainer, LapizSaberModelController},
};

/// A saber model registration: Lapiz's `SaberModelRegistrationWrapper`.
///
/// Lapiz's `SaberModelProvider` picks the bound registration with the highest
/// priority and uses it for new saber models. Every constructor validates its
/// input the way Lapiz does and returns its error on failure.
///
/// The registration is a managed il2cpp object. Bind it with
/// [`bind`](Self::bind) in the same install callback that created it (usually
/// at [`Location::PLAYER`](crate::Location::PLAYER)), before the garbage
/// collector can reclaim it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SaberModelRegistration(NonNull<raw::LapizSaberModelRegistrationWrapper>);

impl SaberModelRegistration {
    /// Instantiates `ty`, a `SaberModelController` subclass, for both hands.
    ///
    /// # Safety
    /// `ty` must be a valid `Il2CppClass*`.
    pub unsafe fn from_type(ty: *const Il2CppClass, priority: i32) -> Result<Self> {
        unsafe { Self::from_types(ty, ptr::null(), priority) }
    }

    /// Instantiates `left` for the left hand and `right` for the right. A null
    /// `right` uses `left` for both.
    ///
    /// # Safety
    /// `left` must be a valid `Il2CppClass*`, `right` null or valid.
    pub unsafe fn from_types(left: *const Il2CppClass, right: *const Il2CppClass, priority: i32) -> Result<Self> {
        check_ptr(unsafe { raw::lapiz_saber_model_registration_from_type(left, right, priority) }).map(Self)
    }

    /// Clones `prefab` for both hands.
    ///
    /// # Safety
    /// `prefab` must be a valid `SaberModelController*`.
    pub unsafe fn from_prefab(prefab: *mut LapizSaberModelController, priority: i32) -> Result<Self> {
        unsafe { Self::from_prefabs(prefab, ptr::null_mut(), priority) }
    }

    /// Clones `left` for the left hand and `right` for the right. A null
    /// `right` uses `left` for both.
    ///
    /// # Safety
    /// `left` must be a valid `SaberModelController*`, `right` null or valid.
    pub unsafe fn from_prefabs(
        left: *mut LapizSaberModelController,
        right: *mut LapizSaberModelController,
        priority: i32,
    ) -> Result<Self> {
        check_ptr(unsafe { raw::lapiz_saber_model_registration_from_prefab(left, right, priority) }).map(Self)
    }

    /// Calls `factory` to build the model for both hands.
    pub fn from_factory<F>(factory: F, priority: i32) -> Result<Self>
    where
        F: Fn() -> *mut LapizSaberModelController + Send + Sync + 'static,
    {
        check_ptr(unsafe {
            raw::lapiz_saber_model_registration_from_factory(
                callback::saber_factory(factory),
                callback::no_saber_factory(),
                priority,
            )
        })
        .map(Self)
    }

    /// Calls `left` and `right` to build each hand's model.
    pub fn from_factories<L, R>(left: L, right: R, priority: i32) -> Result<Self>
    where
        L: Fn() -> *mut LapizSaberModelController + Send + Sync + 'static,
        R: Fn() -> *mut LapizSaberModelController + Send + Sync + 'static,
    {
        check_ptr(unsafe {
            raw::lapiz_saber_model_registration_from_factory(
                callback::saber_factory(left),
                callback::saber_factory(right),
                priority,
            )
        })
        .map(Self)
    }

    /// Binds the registration into `container` so `SaberModelProvider` sees it.
    ///
    /// # Safety
    /// `container` must be a valid `Zenject.DiContainer*`, and `self` must not
    /// have been garbage collected.
    pub unsafe fn bind(self, container: *mut LapizDiContainer) -> Result<()> {
        check(unsafe { raw::lapiz_saber_model_registration_bind(self.as_ptr(), container) })
    }

    /// The underlying `SaberModelRegistrationWrapper*`.
    pub fn as_ptr(self) -> *mut raw::LapizSaberModelRegistrationWrapper {
        self.0.as_ptr()
    }
}
