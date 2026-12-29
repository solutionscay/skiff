use std::{env, path::PathBuf, process::Command};

fn main() {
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
