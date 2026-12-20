use std::sync::LazyLock;

use lapiz_rs::{Location, Zenjector, affinity::HookTarget};
use scotland2_rs::{ModInfo, scotland2_raw::CModInfo};

static MOD_INFO: LazyLock<ModInfo> = LazyLock::new(|| ModInfo {
    id: "lapiz-example".to_string(),
    version: "0.1.0".to_string(),
    version_long: 1,
});

/// A native function to hook, as Lapiz's own GameCore hook test does. The nops
/// leave room for flamingo's jump, which overwrites the first instructions.
#[inline(never)]
extern "C" fn probe(value: i32) -> i32 {
    unsafe { std::arch::asm!("nop", "nop", "nop", "nop", options(nomem, nostack)) };
    value + 1
}

/// Calls `probe` through a pointer the optimizer cannot see through, so the
/// call always reaches the (possibly hooked) function.
fn call_probe(value: i32) -> i32 {
    let target = std::hint::black_box(probe as extern "C" fn(i32) -> i32);
    target(value)
}

lapiz_rs::affinity_hook! {
    /// Adds 10 to `probe`'s result, but only while a level is loaded.
    fn probe_hook(value: i32) -> i32 {
        unsafe { original(value) + 10 }
    }
}

#[unsafe(no_mangle)]
extern "C" fn setup(mod_info: &mut CModInfo) {
    *mod_info = MOD_INFO.clone().into();
}

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    if let Err(e) = install() {
        eprintln!("lapiz-example: {e}");
    }
}

fn install() -> lapiz_rs::Result<()> {
    let zenjector = Zenjector::get(&MOD_INFO.id, &MOD_INFO.version, MOD_INFO.version_long as u64)?;

    zenjector.install(Location::MENU | Location::PLAYER, |container| {
        println!("lapiz-example: installing into container {container:p}");
    })?;

    // The hook is installed when GameCore's container is ready and removed
    // when the level ends.
    zenjector.install(Location::GAME_CORE, |container| {
        let target = HookTarget::Address(probe as *mut _);
        // SAFETY: probe_hook has exactly probe's signature.
        let result = unsafe { probe_hook::builder(&MOD_INFO.id, target) }
            .version(&MOD_INFO.version, MOD_INFO.version_long as u64)
            .install(container);
        match result {
            Ok(_) => println!("lapiz-example: probe hook bound; call_probe(7) = {}", call_probe(7)),
            Err(e) => eprintln!("lapiz-example: probe hook failed: {e}"),
        }
    })
}
