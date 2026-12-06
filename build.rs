use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=No-Internet-Connectionmin.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icon_path = manifest_dir.join("No-Internet-Connectionmin.ico");
    if !icon_path.exists() {
        panic!("Windows application icon not found at {}", icon_path.display());
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("app_icon.rc");
    let icon_rc = icon_path.to_string_lossy().replace('\\', "/");
    let rc_content = format!("1 ICON \"{icon_rc}\"\n");
    fs::write(&rc_path, rc_content).expect("failed to write app_icon.rc");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "gnu" {
        let obj_path = out_dir.join("app_icon.o");
        let windres = env::var("WINDRES").unwrap_or_else(|_| String::from("windres"));
        let status = Command::new(&windres)
            .args(["-O", "coff", "-i"])
            .arg(&rc_path)
            .arg("-o")
            .arg(&obj_path)
            .status()
            .unwrap_or_else(|e| panic!("failed to invoke {windres}: {e}"));
        if !status.success() {
            panic!("{windres} exited with status {status}");
        }
        println!("cargo:rustc-link-arg-bins={}", obj_path.display());
    } else if target_env == "msvc" {
        let res_path = out_dir.join("app_icon.res");
        let status = Command::new("rc.exe")
            .arg("/fo")
            .arg(&res_path)
            .arg(&rc_path)
            .status()
            .or_else(|_| {
                Command::new("llvm-rc")
                    .arg("/fo")
                    .arg(&res_path)
                    .arg(&rc_path)
                    .status()
            })
            .expect("failed to invoke rc.exe or llvm-rc");
        if !status.success() {
            panic!("resource compiler exited with status {status}");
        }
        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }
}
