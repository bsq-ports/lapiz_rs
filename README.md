# lapiz_rs

Rust bindings for [Lapiz](https://github.com/raineaeternal/lapiz), the Zenject utility library for Beat Saber on Quest. Laid out like [scotland2_rs](https://github.com/QuestPackageManager/scotland2_rs).

## How it works

Lapiz's API is C++: its exported functions take `std::function`, `std::string` and cordl types, which Rust cannot build. So this crate has three layers:

1. **`cshim/`**: a C header (`lapiz_c.h`) and a C++ file (`lapiz_c.cpp`) that implements it against Lapiz's own headers. The shim wraps callbacks in `std::function` and catches C++ exceptions, so none cross into Rust.
2. **`lapiz_rs::lapiz_raw`**: bindgen output for `lapiz_c.h`.
3. **The crate root**: typed wrappers (`Zenjector`, `Location`, `SaberModelRegistration`, `RedecoratorRegistration`, `ObjectStateContainer`, `extensions`, `affinity`) built on quest-hook-rs's [`libil2cpp`](https://github.com/QuestPackageManager/quest-hook-rs), which the crate re-exports as `lapiz_rs::libil2cpp`. Where Lapiz's C++ API takes a template parameter, the Rust API takes a `libil2cpp::Type`, and Lapiz's compile-time constraints (such as "is a `Zenject.IInstaller`") become runtime checks that return `Err`. The Zenject types Lapiz passes around (`zenject::DiContainer` and friends) are libil2cpp reference types, so you can call their C# methods through libil2cpp.

`build.rs` runs `qpm2 restore` (through `quest_build_helper`), generates the bindings, and, when building for Android, compiles the shim with the flags from qpm's `toolchain.json` and links `liblapiz.so`, `libbeatsaber-hook.so`, `libcustom-types.so`, `libpaper2_scotland2.so` and `libflamingo.so`. On other targets it only generates bindings, so `cargo check`, `cargo doc` and the unit tests work on a desktop.

## Requirements

- `qpm2` on `PATH`, or set `QPM2_PATH`
- the Android NDK in `ANDROID_NDK_HOME` (`qpm2 ndk resolve` installs the pinned one)
- [`cargo-ndk`](https://github.com/bbqsrc/cargo-ndk) and the `aarch64-linux-android` Rust target
- nightly Rust: `rust-toolchain.toml` pins the same nightly as quest-hook-rs, whose `libil2cpp` uses unstable features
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
            // `container` is a `&mut zenject::DiContainer`.
        })
        .unwrap();

    // C++: zenjector->Install<MyInstaller*>(Location::Menu);
    zenjector.install_installer::<MyInstaller>(Location::MENU, None).unwrap();

    // C++: zenjector->Mutate<SomeView*>("contract", ...);
    zenjector
        .mutate::<SomeView, _>("contract", |_context, view| {
            // `view` is a `&mut SomeView`.
        })
        .unwrap();
}
```

`MyInstaller` and `SomeView` are your own libil2cpp types, declared with `unsafe_impl_reference_type!`. Saber and redecorator registrations take the container they bind into, so they are created and bound in one call:

```rust
zenjector.install(Location::PLAYER, |container| {
    SaberModelRegistration::from_type::<MySaberModel>(container, 10).unwrap();
})?;
```

## Examples

Each file in `examples/` is a complete mod that uses scotland2_rs for `setup` and logs to logcat (`adb logcat -s <mod id>`):

| Example | Shows |
| --- | --- |
| [`zenjector`](examples/zenjector.rs) | Install callbacks at a `Location` and next to a game installer, `expose` and `mutate` on the gameplay HUD, and calling C# methods on the container through libil2cpp |
| [`affinity`](examples/affinity.rs) | Two hooks on `PauseController.Pause` that exist only during a level: one with `#[inject(T)]`, one ordered with `final_hook` |
| [`redecorate`](examples/redecorate.rs) | Lapiz's `BasicNoteRegistration` in Rust: shrink every normal note's prefab, passing a `Vector3` to C# |

```sh
cargo ndk -t arm64-v8a build --release --examples
# target/aarch64-linux-android/release/examples/lib<name>.so
```

The examples only build for Android.

### Affinity hooks

Affinity hooks install when their container is ready and uninstall when it is disposed, and order themselves against other mods' hooks through flamingo. `affinity_hook!` is the Rust form of `MAKE_AFFINITY_HOOK`:

```rust
use lapiz_rs::{affinity::HookTarget, libil2cpp::Il2CppObject};

lapiz_rs::affinity_hook! {
    #[inject(GameplayCoreSceneSetupData)] // optional: MAKE_AFFINITY_HOOK_INJECTED
    fn on_destroy(this: *mut Il2CppObject) {
        let setup = injected(); // Gc<GameplayCoreSceneSetupData>
        unsafe { original(this) }
    }
}

zenjector.install(Location::GAME_CORE, move |container| {
    // SAFETY: on_destroy has exactly the target method's signature.
    unsafe { on_destroy::builder("my-mod", HookTarget::Method(method_info)) }
        .after("other-mod")
        .install(container)
        .unwrap();
})?;
```

- Invoke the macro at module level, and put `#[inject(T)]` before any other attribute.
- Nothing checks the hook's signature against the target, unlike `MAKE_AFFINITY_HOOK_MATCH`, which is why `builder` is `unsafe`.
- Write the C# signature: `this` first for instance methods, then the parameters. The macro adds il2cpp's trailing `const MethodInfo*` to the native hook and passes it on to `original`.
- Get the `&'static MethodInfo` from libil2cpp, for example `Il2CppClass::find_method`.
- If flamingo refuses the hook when Zenject installs it, Lapiz aborts the game.
- quest-hook-rs hooks share flamingo's ordering with affinity hooks when quest-hook-rs uses its `flamingo` backend.

### Callbacks

- Callbacks must be `Fn + Send + Sync + 'static`: Lapiz keeps them for the life of the process. A panic inside one aborts the game.
- Callbacks receive references (`&mut DiContainer`, `&mut T`) or `libil2cpp::Gc<T>` for values they hand back, never raw pointers.

## Not covered

- `MainThreadScheduler::Schedule`: not exported from `liblapiz.so`.
