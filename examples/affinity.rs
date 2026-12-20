//! Affinity hooks: hooks that live only as long as a Zenject container.
//!
//! Both hooks here target `PauseController.Pause` and are installed at
//! [`Location::GAME_CORE`]. Zenject installs them when a level's GameCore
//! container is ready and removes them when the level ends, so they never run
//! in the menu, and nothing has to clean them up.
//!
//! * `log_pause` uses `#[inject(T)]` (Lapiz's `MAKE_AFFINITY_HOOK_INJECTED`)
//!   to receive the level's `GameplayCoreSceneSetupData` from the container.
//! * `count_pauses` shows ordering: it is the final hook, so it runs closest
//!   to the original method, after every other mod's hooks.
#![cfg(target_os = "android")]

mod common;

use std::sync::atomic::{AtomicU32, Ordering};

use lapiz_rs::{
    Location,
    affinity::HookTarget,
    libil2cpp::{Il2CppObject, MethodInfo, Type, unsafe_impl_reference_type},
};
use tracing::{error, info};

common::example_mod!("lapiz-example-affinity", "0.1.0");

/// Pauses and resumes a level.
#[repr(C)]
pub struct PauseController {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for PauseController.object => PauseController);

/// What the player picked: beatmap, modifiers, environment and so on. Bound
/// in every GameCore container.
#[repr(C)]
pub struct GameplayCoreSceneSetupData {
    object: Il2CppObject,
}
unsafe_impl_reference_type!(in lapiz_rs::libil2cpp for GameplayCoreSceneSetupData.object => GameplayCoreSceneSetupData);

static PAUSES: AtomicU32 = AtomicU32::new(0);

// An il2cpp instance method's native signature is (this, arguments...,
// const MethodInfo*). `Pause` takes no arguments.
lapiz_rs::affinity_hook! {
    #[inject(GameplayCoreSceneSetupData)]
    /// Logs each pause along with the level's setup data.
    fn log_pause(this: &mut PauseController, method: *const MethodInfo) {
        info!("paused; setup data at {:p}", injected().get_pointer());
        unsafe { original(this, method) }
    }
}

lapiz_rs::affinity_hook! {
    /// Counts pauses in the current level.
    fn count_pauses(this: &mut PauseController, method: *const MethodInfo) {
        let count = PAUSES.fetch_add(1, Ordering::Relaxed) + 1;
        info!("pause #{count} this level");
        unsafe { original(this, method) }
    }
}

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    if let Err(e) = install() {
        error!("installing hooks failed: {e}");
    }
}

fn install() -> lapiz_rs::Result<()> {
    zenjector()?.install(Location::GAME_CORE, |container| {
        // Looks the method up by name and checks it takes no arguments and
        // returns void, like the hooks above.
        let pause = match PauseController::class().find_method::<(), (), (), 0>("Pause") {
            Ok(method) => method,
            Err(e) => return error!("PauseController.Pause not found: {e:?}"),
        };
        PAUSES.store(0, Ordering::Relaxed);

        // SAFETY: both hooks have Pause's native signature.
        let log = unsafe { log_pause::builder(&MOD_INFO.id, HookTarget::Method(pause)) }
            // Let a hypothetical HUD mod see the pause first.
            .after("some-hud-mod")
            .install(container);
        let count = unsafe { count_pauses::builder(&MOD_INFO.id, HookTarget::Method(pause)) }
            .final_hook()
            .install(container);

        for result in [log, count] {
            if let Err(e) = result {
                error!("binding a hook failed: {e}");
            }
        }
    })
}
