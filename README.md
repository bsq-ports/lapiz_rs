# lapiz_rs

Rust bindings for [Lapiz](https://github.com/raineaeternal/lapiz), the Zenject utility library for Beat Saber on Quest. Laid out like [scotland2_rs](https://github.com/QuestPackageManager/scotland2_rs).

## How it works

Lapiz's API is C++: its exported functions take `std::function`, `std::string` and cordl types, which Rust cannot build. So this crate has three layers:

1. **`cshim/`**: a C header (`lapiz_c.h`) and a C++ file (`lapiz_c.cpp`) that implements it against Lapiz's own headers. The shim wraps callbacks in `std::function` and catches C++ exceptions, so none cross into Rust.
2. **`lapiz_rs::lapiz_raw`**: bindgen output for `lapiz_c.h`.
3. **The crate root**: safe wrappers (`Zenjector`, `Location`, `SaberModelRegistration`, `RedecoratorRegistration`, `ObjectStateContainer`, `extensions`).

`build.rs` runs `qpm2 restore` (through `quest_build_helper`), generates the bindings, and, when building for Android, compiles the shim with the flags from qpm's `toolchain.json` and links `liblapiz.so`, `libbeatsaber-hook.so`, `libcustom-types.so` and `libpaper2_scotland2.so`. On other targets it only generates bindings, so `cargo check`, `cargo doc` and the unit tests work on a desktop.

## Requirements

- `qpm2` on `PATH`, or set `QPM2_PATH`
- the Android NDK in `ANDROID_NDK_HOME` (`qpm2 ndk resolve` installs the pinned one)
- [`cargo-ndk`](https://github.com/bbqsrc/cargo-ndk) and the `aarch64-linux-android` Rust target
- `libclang` for bindgen

```sh
cargo ndk -t arm64-v8a build --release   # or: qpm2 s build
```

To reuse an existing restore instead of running `qpm2 restore`, set `LAPIZ_QPM_DIR` to the directory that holds its `toolchain.json` and `extern/`.

## Usage

```rust
use lapiz_rs::{Location, Zenjector};

#[unsafe(no_mangle)]
extern "C" fn late_load() {
    let zenjector = Zenjector::get("my-mod", "0.1.0", 0).unwrap();
    zenjector
        .install(Location::MENU, |container| {
            // Bind your menu types into `container`.
        })
        .unwrap();
}
```

See `example/` for a complete mod that also uses scotland2_rs for `setup`.

- il2cpp objects are opaque pointers (`*mut lapiz_raw::Il2CppClass`, `*mut lapiz_raw::LapizDiContainer`, …). Cast pointers from your il2cpp crate (for example quest-hook-rs's `libil2cpp`). Functions that take them are `unsafe`.
- Callbacks must be `Fn + Send + Sync + 'static`: Lapiz keeps them for the life of the process. A panic inside one aborts the game.
- Saber and redecorator registrations are managed objects; bind them in the same install callback that creates them.

## Not covered

- `MainThreadScheduler::Schedule`: not exported from `liblapiz.so`.
- The affinity hook macros (`MAKE_AFFINITY_HOOK…`): compile-time C++ templates with no runtime entry point.
- Template-only helpers such as `Zenjector::Install<T>()`. Use the `Il2CppClass*` methods instead.
