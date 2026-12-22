use quest_build_helper::qpm;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

/// Shared libraries the shim links against. `lapiz` provides the API; the
/// others satisfy inline code from the beatsaber-hook, custom-types, paper and
/// flamingo headers that the shim instantiates (`Bind<T>()`, `New_ctor`,
/// logging, and affinity's `HookHandle::Install`).
const LINKED_LIBS: &[&str] = &["lapiz", "beatsaber-hook", "custom-types", "paper2_scotland2", "flamingo"];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=LAPIZ_QPM_DIR");
    println!("cargo:rerun-if-env-changed=CARGO_NDK_SYSROOT_PATH");
    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-changed=cshim/lapiz_c.h");
    println!("cargo:rerun-if-changed=cshim/lapiz_c.cpp");

    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());

    // A directory that `qpm2 restore` ran in: it holds toolchain.json and extern/.
    let qpm_dir = match env::var_os("LAPIZ_QPM_DIR") {
        Some(path) => PathBuf::from(path),
        None => qpm::restore(&manifest, true)?,
    };

    generate_bindings(&manifest, &out)?;
    println!("cargo:rerun-if-env-changed=LAPIZ_RS_CODE_FILE");
    let code_file = env::var("LAPIZ_RS_CODE_FILE").ok();
    let namespace = code_file.as_deref().map_or_else(|| BASE_NAMESPACE.to_owned(), mod_namespace);
    println!("cargo:rustc-env=LAPIZ_RS_NAMESPACE={namespace}");
    if env::var_os("CARGO_FEATURE_ASYNC").is_some() {
        emit_merge_manifests(&manifest, &out, code_file.as_deref(), &namespace)?;
    }

    let is_android = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android");
    if cfg!(feature = "link") && is_android {
        let toolchain = Toolchain::load(&qpm_dir)?;
        compile_shim(&manifest, &toolchain)?;
        link(&toolchain)?;
    }
    Ok(())
}

/// The namespace that lapiz_rs's `merge_type!` blocks declare.
const BASE_NAMESPACE: &str = "LapizRs";

/// The namespace of lapiz_rs's types in the mod built as `library`:
/// `LapizRs.mymod` for `libmymod.so`.
fn mod_namespace(library: &str) -> String {
    format!("{BASE_NAMESPACE}.{}", stem(library))
}

/// `mymod` for `libmymod.so`.
fn stem(library: &str) -> &str {
    let name = library.strip_suffix(".so").unwrap_or(library);
    name.strip_prefix("lib").unwrap_or(name)
}

/// Files with `merge_type!` blocks. Only these rerun the build script, which
/// would otherwise recompile the shim after every edit.
const MERGE_SOURCES: &[&str] =
    &["src/managed.rs", "src/task/executor.rs", "src/coroutine/enumerator.rs"];

/// Examples that use `async`, and so need lapiz_rs's types at run time.
const ASYNC_EXAMPLES: &[&str] = &["async_tasks", "coroutines"];

/// Writes the manifest of lapiz_rs's `merge_type!`s (see src/managed.rs),
/// renamed for the mod named by `LAPIZ_RS_CODE_FILE`, and for the examples,
/// with the namespace that build.rs also gives the crate as
/// `LAPIZ_RS_NAMESPACE`.
///
/// ```text
///  merge_type! ── mergegen ──> merge/lapiz_rs.json                 namespace LapizRs
///                  rename ───> merge/mymod.lapiz_rs.json           namespace LapizRs.mymod
///                              (LAPIZ_RS_CODE_FILE=libmymod.so)    codeFile  libmymod.so
/// ```
///
/// Every mod links its own copy of lapiz_rs, and two mods cannot declare the
/// same type, so each gets its own namespace. The examples share one build of
/// lapiz_rs, and so one namespace: load one at a time. The mod's copy also goes to
/// `LAPIZ_RS_MANIFEST_DIR` if that is set, and its path reaches the mod's own
/// build script as `DEP_LAPIZ_MERGE_MANIFEST`.
fn emit_merge_manifests(
    manifest: &Path,
    out: &Path,
    code_file: Option<&str>,
    namespace: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    for file in MERGE_SOURCES {
        println!("cargo:rerun-if-changed={file}");
    }
    println!("cargo:rerun-if-env-changed=LAPIZ_RS_MANIFEST_DIR");
    let dir = out.join("merge");
    let emitted = mergegen::scan::emit(manifest, &dir, None).map_err(|errors| errors.join("\n"))?;
    for warning in &emitted.warnings {
        println!("cargo:warning=mergegen: {warning}");
    }
    let [generic] = emitted.files.as_slice() else {
        return Err(format!("mergegen wrote {} manifests, not one", emitted.files.len()).into());
    };
    let generic: serde_json::Value = serde_json::from_str(&fs::read_to_string(generic)?)?;

    if let Some(code_file) = code_file {
        let path = write_mod_manifest(&generic, code_file, namespace, &dir)?;
        println!("cargo:merge_manifest={}", path.display());
        if let Some(copy_to) = env::var_os("LAPIZ_RS_MANIFEST_DIR") {
            write_mod_manifest(&generic, code_file, namespace, Path::new(&copy_to))?;
        }
    }
    let examples = dir.join("examples");
    for example in ASYNC_EXAMPLES {
        write_mod_manifest(&generic, &format!("lib{example}.so"), namespace, &examples)?;
    }
    Ok(())
}

/// Writes `generic`, moved into `namespace`, for the mod built as `code_file`
/// into `dir`.
fn write_mod_manifest(
    generic: &serde_json::Value,
    code_file: &str,
    namespace: &str,
    dir: &Path,
) -> Result<PathBuf, Box<dyn std::error::Error>> {
    let mut manifest = generic.clone();
    rename(&mut manifest, namespace);
    // One assembly per mod too, named like its namespace.
    manifest["assemblyName"] = namespace.into();
    manifest["codeFile"] = code_file.into();
    fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.lapiz_rs.json", stem(code_file)));
    let contents = serde_json::to_string_pretty(&manifest)?;
    // Leave the file alone when nothing changed, so that it does not look new.
    if fs::read_to_string(&path).ok().as_deref() != Some(contents.as_str()) {
        fs::write(&path, contents)?;
    }
    Ok(path)
}

/// Moves every declaration and every reference to one into `namespace`: type
/// namespaces, and type names such as `LapizRs.Callback`.
fn rename(value: &mut serde_json::Value, namespace: &str) {
    use serde_json::Value;
    let base = BASE_NAMESPACE;
    match value {
        Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                match (key.as_str(), &mut *value) {
                    ("namespace", Value::String(s)) if s == base => *s = namespace.to_owned(),
                    _ => rename(value, namespace),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| rename(item, namespace)),
        Value::String(s) => {
            if let Some(rest) = s.strip_prefix(base).and_then(|rest| rest.strip_prefix('.')) {
                *s = format!("{namespace}.{rest}");
            }
        }
        _ => {}
    }
}

/// Runs bindgen over the shim's C header. The header is plain C and only
/// includes stdint/stddef/stdbool, so this works for any target.
fn generate_bindings(manifest: &Path, out: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = bindgen::Builder::default()
        .generate_cstr(true)
        .header(manifest.join("wrapper.h").to_str().unwrap())
        .clang_arg(format!("-I{}", manifest.display()))
        .allowlist_function("lapiz_.*|AutoRegister")
        .allowlist_type("Lapiz.*|Il2Cpp.*")
        .allowlist_var("LAPIZ_.*")
        // il2cpp types come from quest-hook-rs's libil2cpp, the Zenject types
        // from bs_cordl, and the callbacks (Rust values that the shim only
        // passes back) from crate::callback, instead of opaque bindgen structs.
        // All are pointees only. `ImportedNames` drops their `Lapiz` prefix.
        .blocklist_type(
            format!(
                "Il2CppClass|Il2CppObject|Il2CppArray|Il2CppReflectionType|MethodInfo|Lapiz({}|{})",
                IMPORTED_ZENJECT.join("|"),
                IMPORTED_CALLBACKS.join("|")
            ),
        )
        .raw_line("pub use ::libil2cpp::{Il2CppClass, Il2CppObject, Il2CppReflectionType, MethodInfo};")
        .raw_line("/// `System.Object[]`, as Lapiz's `ArrayW<System::Object*>`.")
        .raw_line("pub type Il2CppArray = ::libil2cpp::Il2CppArray<::libil2cpp::Il2CppObject>;")
        .raw_line(format!("pub use bs_cordl::Zenject::{{{}}};", IMPORTED_ZENJECT.join(", ")))
        .raw_line(format!("pub use crate::callback::{{{}}};", IMPORTED_CALLBACKS.join(", ")))
        .parse_callbacks(Box::new(ImportedNames))
        .prepend_enum_name(false)
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()));

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android")
        && let Some(sysroot) = env::var_os("CARGO_NDK_SYSROOT_PATH")
    {
        builder = builder.clang_arg(format!("--sysroot={}", Path::new(&sysroot).display()));
    }

    let dir = out.join("qpm");
    fs::create_dir_all(&dir)?;
    builder.generate()?.write_to_file(dir.join("bindings.rs"))?;
    Ok(())
}

/// The shim's `LapizDiContainer` and friends, which the bindings import from
/// bs_cordl as `Zenject::DiContainer` and so on.
const IMPORTED_ZENJECT: &[&str] = &[
    "DiContainer",
    "SceneDecoratorContext",
    "InjectContext",
    "FromBinder",
    "ScopeConcreteIdArgConditionCopyNonLazyBinder",
    "NameTransformScopeConcreteIdArgConditionCopyNonLazyBinder",
    "GameObjectCreationParameters",
];

/// The shim's `LapizInstallFn` and friends, from crate::callback.
const IMPORTED_CALLBACKS: &[&str] = &["InstallFn", "MutateFn", "InstantiatedFn", "SaberFactoryFn", "RedecorateFn"];

fn is_imported(name: &str) -> bool {
    IMPORTED_ZENJECT.contains(&name) || IMPORTED_CALLBACKS.contains(&name)
}

/// Names the shim's imported types as the Rust types they are.
#[derive(Debug)]
struct ImportedNames;

impl bindgen::callbacks::ParseCallbacks for ImportedNames {
    fn item_name(&self, item: bindgen::callbacks::ItemInfo) -> Option<String> {
        let name = item.name.strip_prefix("Lapiz")?;
        is_imported(name).then(|| name.to_owned())
    }
}

/// Include paths and flags that qpm2 computed for the restored packages.
struct Toolchain {
    includes: PathBuf,
    libs: PathBuf,
    include_paths: Vec<PathBuf>,
    system_includes: Vec<PathBuf>,
    cpp_flags: Vec<String>,
}

impl Toolchain {
    fn load(qpm_dir: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let path = qpm_dir.join("toolchain.json");
        println!("cargo:rerun-if-changed={}", path.display());
        let json: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(&path)
                .map_err(|e| format!("cannot read {}: {e}. Run `qpm2 restore` first.", path.display()))?,
        )?;

        let resolve = |value: &serde_json::Value| -> PathBuf { qpm_dir.join(value.as_str().unwrap_or_default()) };
        let paths = |key: &str| -> Vec<PathBuf> {
            json["compileOptions"][key]
                .as_array()
                .map(|values| values.iter().map(resolve).collect())
                .unwrap_or_default()
        };

        Ok(Self {
            includes: resolve(&json["includeDir"]),
            libs: resolve(&json["libsDir"]),
            include_paths: paths("includePaths"),
            system_includes: paths("systemIncludes"),
            cpp_flags: json["compileOptions"]["cppFlags"]
                .as_array()
                .map(|flags| flags.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect())
                .unwrap_or_default(),
        })
    }
}

/// Compiles cshim/lapiz_c.cpp with the NDK's clang++ (cargo-ndk exports it as
/// CXX_<target>) against the restored Lapiz headers.
fn compile_shim(manifest: &Path, toolchain: &Toolchain) -> Result<(), Box<dyn std::error::Error>> {
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("gnu++23")
        .pic(true)
        .warnings(false)
        .extra_warnings(false)
        .cpp_link_stdlib(None)
        .file(manifest.join("cshim/lapiz_c.cpp"))
        .include(manifest.join("cshim"))
        .include(&toolchain.includes)
        // Lapiz's own headers include each other relative to its root
        // (e.g. affinity/HookHandle.hpp includes "objects/...").
        .include(toolchain.includes.join("lapiz"));

    for path in &toolchain.include_paths {
        build.include(path);
    }
    for path in &toolchain.system_includes {
        build.flag(format!("-isystem{}", path.display()));
    }
    for flag in &toolchain.cpp_flags {
        build.flag(flag);
    }

    build
        .flag("-frtti")
        .flag("-fexceptions")
        .flag("-fdeclspec")
        .flag("-fvisibility=hidden")
        .flag_if_supported("-Wno-nontrivial-memcall")
        // Zenjector.hpp uses these as the default argument of Zenjector::Get.
        .define("MOD_ID", "\"lapiz_rs\"")
        .define("VERSION", format!("\"{}\"", env::var("CARGO_PKG_VERSION")?).as_str())
        .compile("lapiz_c");
    Ok(())
}

fn link(toolchain: &Toolchain) -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rustc-link-search=native={}", toolchain.libs.display());
    for lib in LINKED_LIBS {
        let file = toolchain.libs.join(format!("lib{lib}.so"));
        if !file.is_file() {
            return Err(format!("{} is missing; check qpm2.json dependencies", file.display()).into());
        }
        println!("cargo:rerun-if-changed={}", file.display());
        println!("cargo:rustc-link-lib=dylib={lib}");
    }
    // The shim is C++; link the NDK's static libc++ like Quest mods do.
    println!("cargo:rustc-link-lib=c++_static");
    println!("cargo:rustc-link-lib=c++abi");
    Ok(())
}
