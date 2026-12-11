//! Links the static MLX 0.31.1 (JIT) + mlx-c 0726ca9 built by `rust/scripts/build-mlx.sh`
//! and generates the raw FFI with bindgen (research/ml-stack.md §2.3).
use std::{env, path::PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let default_install = manifest.join("../../vendor/build/mlx-install");
    let install = env::var_os("EMBER_MLX_INSTALL").map(PathBuf::from).unwrap_or(default_install);
    let script = manifest.join("../../scripts/build-mlx.sh");
    let lib_dir = install.join("lib");
    let header = install.join("include/mlx/c/mlx.h");
    for needed in [lib_dir.join("libmlx.a"), lib_dir.join("libmlxc.a"), header.clone()] {
        if !needed.exists() {
            panic!(
                "\n\nember-mlx: the static MLX build is missing ({}).\n\
                 Run `{}` once (≈1 min, needs cmake + ninja), or point EMBER_MLX_INSTALL at an existing \
                 mlx-install directory.\n\n",
                needed.display(),
                script.display()
            );
        }
    }
    println!("cargo:rerun-if-env-changed=EMBER_MLX_INSTALL");
    println!("cargo:rerun-if-changed={}", lib_dir.join("libmlx.a").display());
    println!("cargo:rerun-if-changed={}", lib_dir.join("libmlxc.a").display());
    println!("cargo:rerun-if-changed={}", install.join(".ember-mlx-stamp").display());

    let bindings = bindgen::Builder::default()
        .header(header.to_str().unwrap())
        .clang_arg(format!("-I{}", install.join("include").display()))
        .allowlist_function("mlx_.*")
        .allowlist_type("mlx_.*")
        .allowlist_var("MLX_.*")
        .layout_tests(false)
        .generate()
        .expect("bindgen on mlx/c/mlx.h");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings.write_to_file(out.join("mlx_sys.rs")).unwrap();

    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    println!("cargo:rustc-link-lib=static=mlxc");
    println!("cargo:rustc-link-lib=static=mlx");
    for fw in ["Metal", "Foundation", "QuartzCore", "Accelerate"] {
        println!("cargo:rustc-link-lib=framework={fw}");
    }
    println!("cargo:rustc-link-lib=c++");
    // MLX uses `__builtin_available` (device.cpp get_metal_version) → `___isPlatformVersionAtLeast`
    // from compiler-rt, which rustc's link line does not pull in by itself.
    if let Ok(out) = std::process::Command::new("cc").arg("--print-resource-dir").output()
        && out.status.success()
    {
        let dir = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()).join("lib/darwin");
        if dir.join("libclang_rt.osx.a").exists() {
            println!("cargo:rustc-link-search=native={}", dir.display());
            println!("cargo:rustc-link-lib=static=clang_rt.osx");
        }
    }
    // Exposed to dependents as DEP_MLX_METALLIB (bundling scripts copy it to Contents/Resources).
    println!("cargo:metallib={}", lib_dir.join("mlx.metallib").display());
}
