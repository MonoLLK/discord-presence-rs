use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn find_msvc_rc() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(kits)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    for ver in versions.into_iter().rev() {
        let cand = ver.join("x64").join("rc.exe");
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/nu_presence.ico");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "gnu" {
        let obj = out_dir.join("app_icon.o");
        let ok = Command::new("windres")
            .args([
                "assets/app.rc",
                "-O",
                "coff",
                "-o",
                obj.to_str().unwrap(),
            ])
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            println!("cargo:rustc-link-arg={}", obj.display());
        }
    } else if target_env == "msvc" {
        if let Some(rc) = find_msvc_rc() {
            let res = out_dir.join("app_icon.res");
            let ok = Command::new(rc)
                .args(["/fo", res.to_str().unwrap(), "assets/app.rc"])
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                println!("cargo:rustc-link-arg={}", res.display());
            }
        }
    }
}
