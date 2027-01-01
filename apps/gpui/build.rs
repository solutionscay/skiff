use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    if env::var("PROFILE").as_deref() == Ok("debug") {
        place_cli();
    }
    println!("cargo:rerun-if-changed=macos/updater.m");
    println!("cargo:rerun-if-changed=macos/notify.m");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    // Keep the Sparkle SDK out of local builds. The bridge loads the embedded
    // framework by its absolute bundle path at launch.
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => panic!("unsupported Mac architecture {other}"),
    };
    for bridge in ["updater", "notify"] {
        let object = out.join(format!("{bridge}.o"));
        let status = Command::new("xcrun")
            .args(["--sdk", "macosx", "clang", "-arch", arch, "-fobjc-arc"])
            .arg("-mmacosx-version-min=11.0")
            .args(["-fblocks", "-c", &format!("macos/{bridge}.m"), "-o"])
            .arg(&object)
            .status()
            .expect("run Apple clang");
        assert!(status.success(), "compile {bridge} bridge");
        println!("cargo:rustc-link-arg={}", object.display());
    }
    println!("cargo:rustc-link-lib=framework=UserNotifications");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=objc");
}

/// A debug build carries its own `skiff` beside `skiff-gpui`, as the packages do.
/// Release builds are left alone: packaging builds and places the CLI itself.
fn place_cli() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    for path in ["crates", "vendor", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={}", root.join(path).display());
    }
    // OUT_DIR sits under <target>/debug/build/; its depth there differs by Cargo version.
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let profile_dir = out
        .ancestors()
        .find(|dir| dir.ends_with("build"))
        .and_then(Path::parent)
        .expect("OUT_DIR under <target>/debug/build")
        .to_path_buf();
    // A target dir of its own: this build holds the lock on the outer one.
    let cli_target = profile_dir.parent().unwrap().join("skiff-cli");
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .current_dir(&root)
        .args(["build", "--locked", "-p", "skiff-cli", "--target-dir"])
        .arg(&cli_target)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .status()
        .expect("run cargo for skiff-cli");
    assert!(status.success(), "build skiff-cli");
    let name = format!("skiff{}", env::consts::EXE_SUFFIX);
    copy(&cli_target.join("debug").join(&name), &profile_dir.join(&name));
}

/// Copy, then rename over the old file, so a running `skiff` keeps its copy.
fn copy(from: &Path, to: &Path) {
    let part = to.with_extension("part");
    std::fs::copy(from, &part).expect("copy skiff");
    std::fs::rename(&part, to).expect("place skiff");
}
