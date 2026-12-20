use std::sync::LazyLock;

use lapiz_rs::{Location, Zenjector};
use scotland2_rs::{ModInfo, scotland2_raw::CModInfo};

static MOD_INFO: LazyLock<ModInfo> = LazyLock::new(|| ModInfo {
    id: "lapiz-example".to_string(),
    version: "0.1.0".to_string(),
    version_long: 1,
});

#[unsafe(no_mangle)]
extern "C" fn setup(mod_info: &mut CModInfo) {
    *mod_info = MOD_INFO.clone().into();
}

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    let zenjector = match Zenjector::get(&MOD_INFO.id, &MOD_INFO.version, MOD_INFO.version_long as u64) {
        Ok(zenjector) => zenjector,
        Err(e) => {
            eprintln!("lapiz-example: no zenjector: {e}");
            return;
        }
    };

    let result = zenjector.install(Location::MENU | Location::PLAYER, |container| {
        println!("lapiz-example: installing into container {container:p}");
    });
    if let Err(e) = result {
        eprintln!("lapiz-example: install failed: {e}");
    }
}
