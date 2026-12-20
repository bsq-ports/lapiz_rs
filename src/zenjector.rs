use std::ptr::{self, NonNull};

use crate::{
    Location, Result, callback,
    error::{check, check_ptr},
    lapiz_raw::{self as raw, Il2CppArray, Il2CppClass, Il2CppObject, LapizDiContainer, LapizSceneDecoratorContext},
};

/// A mod's handle for installing Zenject bindings: `Lapiz::Zenject::Zenjector`.
///
/// Lapiz keeps one zenjector per mod for the life of the process, so this is a
/// plain copyable pointer. It is neither `Send` nor `Sync`: use it from the
/// Unity main thread, as Lapiz does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Zenjector(NonNull<raw::LapizZenjector>);

impl Zenjector {
    /// Returns the zenjector for the mod `mod_id`, creating it on first use.
    ///
    /// Pass the same id and version your mod reports to scotland2 in `setup`.
    pub fn get(mod_id: &str, version: &str, version_long: u64) -> Result<Self> {
        let ptr = unsafe {
            raw::lapiz_zenjector_get(mod_id.as_ptr().cast(), mod_id.len(), version.as_ptr().cast(), version.len(), version_long)
        };
        check_ptr(ptr).map(Self)
    }

    /// The underlying `Lapiz::Zenject::Zenjector*`.
    pub fn as_ptr(self) -> *mut raw::LapizZenjector {
        self.0.as_ptr()
    }

    /// Calls `install` with the `DiContainer` of each installer at `location`,
    /// every time one of them installs its bindings.
    pub fn install<F>(self, location: Location, install: F) -> Result<()>
    where
        F: Fn(*mut LapizDiContainer) + Send + Sync + 'static,
    {
        check(unsafe { raw::lapiz_zenjector_install(self.as_ptr(), location.bits(), callback::install(install)) })
    }

    /// Calls `install` with the `DiContainer` whenever the installer type
    /// `base_installer` installs its bindings.
    ///
    /// # Safety
    /// `base_installer` must be a valid `Il2CppClass*` for a Zenject installer.
    pub unsafe fn install_with<F>(self, base_installer: *mut Il2CppClass, install: F) -> Result<()>
    where
        F: Fn(*mut LapizDiContainer) + Send + Sync + 'static,
    {
        check(unsafe { raw::lapiz_zenjector_install_with(self.as_ptr(), base_installer, callback::install(install)) })
    }

    /// Installs your own installer type at `location`.
    ///
    /// `parameters`, an `object[]` or null, replaces Zenject's constructor
    /// injection for the installer; the installer cannot be a `MonoInstaller`
    /// then.
    ///
    /// # Safety
    /// `installer` must be a valid `Il2CppClass*` for a Zenject installer, and
    /// `parameters` must be null or a valid `System.Object[]`.
    pub unsafe fn install_installer(
        self,
        installer: *mut Il2CppClass,
        location: Location,
        parameters: *mut Il2CppArray,
    ) -> Result<()> {
        check(unsafe { raw::lapiz_zenjector_install_installer(self.as_ptr(), installer, location.bits(), parameters) })
    }

    /// Installs your own installer type alongside the installer type
    /// `base_installer`. See [`Self::install_installer`] for `parameters`.
    ///
    /// # Safety
    /// `installer` and `base_installer` must be valid `Il2CppClass*` for Zenject
    /// installers, and `parameters` must be null or a valid `System.Object[]`.
    pub unsafe fn install_installer_with(
        self,
        installer: *mut Il2CppClass,
        base_installer: *mut Il2CppClass,
        parameters: *mut Il2CppArray,
    ) -> Result<()> {
        check(unsafe {
            raw::lapiz_zenjector_install_installer_with(self.as_ptr(), installer, base_installer, parameters)
        })
    }

    /// Finds the first instance of `ty` in the `SceneDecoratorContext` whose
    /// contract name is `contract`, and passes it to `mutate`.
    ///
    /// # Safety
    /// `ty` must be a valid `Il2CppClass*`.
    pub unsafe fn mutate<F>(self, ty: *mut Il2CppClass, contract: &str, mutate: F) -> Result<()>
    where
        F: Fn(*mut LapizSceneDecoratorContext, *mut Il2CppObject) + Send + Sync + 'static,
    {
        check(unsafe {
            raw::lapiz_zenjector_mutate(
                self.as_ptr(),
                ty,
                contract.as_ptr().cast(),
                contract.len(),
                callback::mutate(mutate),
            )
        })
    }

    /// Finds the first instance of `ty` in the `SceneDecoratorContext` whose
    /// contract name is `contract`, and binds it into the active container.
    ///
    /// # Safety
    /// `ty` must be a valid `Il2CppClass*`.
    pub unsafe fn expose(self, ty: *mut Il2CppClass, contract: &str) -> Result<()> {
        check(unsafe { raw::lapiz_zenjector_expose(self.as_ptr(), ty, contract.as_ptr().cast(), contract.len()) })
    }
}

/// Registers every pending Lapiz attribute registration:
/// `Lapiz::Attributes::AutoRegister`.
///
/// This symbol comes straight from liblapiz.so; the shim is not involved.
pub fn auto_register() {
    unsafe { raw::AutoRegister() }
}

/// A null `object[]` for the `parameters` argument of
/// [`Zenjector::install_installer`].
pub const NO_PARAMETERS: *mut Il2CppArray = ptr::null_mut();
