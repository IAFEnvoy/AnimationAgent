use std::{env, path::PathBuf, process::Command};

pub fn embed(binary: &str) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-env-changed=RC");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.res");
    let rc = env::var_os("RC")
        .map(PathBuf::from)
        .or_else(|| {
            // Plain PowerShell sessions don't necessarily have the SDK on PATH.
            let bin = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
            std::fs::read_dir(bin)
                .ok()?
                .flatten()
                .map(|e| e.path().join("x64/rc.exe"))
                .filter(|p| p.is_file())
                .max()
        })
        .unwrap_or_else(|| "rc.exe".into());
    let status = Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("assets/app.rc")
        .status()
        .expect("Windows SDK rc.exe required; set RC to its path");
    assert!(status.success(), "could not compile app icon");
    println!("cargo:rustc-link-arg-bin={binary}={}", out.display());
}
