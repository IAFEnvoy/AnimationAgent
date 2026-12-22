//! Standalone driver for the production Settings implementation. No Cargo invocation.
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

// The runtime module only reads Model.repo when evaluating a policy override.
pub struct Model {
    pub repo: String,
}
fn digest(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}
#[path = "../crates/app/src/ai/runtime.rs"]
pub mod runtime;
use runtime::{Policy, Settings};

// Copied into synthetic ZIPs as the RPC executable. No fake DLL is ever loaded.
fn fixture_rpc() -> Result<()> {
    let manifest: Value = serde_json::from_slice(&fs::read("runtime.json")?)?;
    for line in std::io::stdin().lock().lines() {
        let req: Value = serde_json::from_str(&line?)?;
        let result = match req["op"].as_str() {
            Some("hello" | "capabilities") => {
                json!({"persistent":true,"provider":"directml","version":manifest["version"],"format":"onnx","adapters":["modnet"]})
            }
            Some("devices") if manifest["broken"] == true => json!([]),
            Some("devices") => json!(["directml:0"]),
            _ => anyhow::bail!("unexpected request"),
        };
        println!("{}", json!({"protocol":1,"id":req["id"],"result":result}));
        std::io::stdout().flush()?;
    }
    Ok(())
}

struct Package {
    path: PathBuf,
    pin: String,
}
fn fixture(dir: &Path, version: &str, broken: bool) -> Result<Package> {
    let path = dir.join(format!("{version}-{broken}.zip"));
    let mut zip = zip::ZipWriter::new(fs::File::create(&path)?);
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let manifest = json!({"schemaVersion":1,"protocol":1,"id":"directml","version":version,
        "platform":"windows-x64","providers":["directml"],"formats":["onnx"],"adapters":["modnet"],
        "executable":"infer-directml.exe","broken":broken});
    let mut sums = json!({});
    for name in [
        "runtime.json",
        "infer-directml.exe",
        "onnxruntime.dll",
        "DirectML.dll",
        "onnxruntime_providers_shared.dll",
        "LICENSE",
        "ORT-LICENSE",
        "ThirdPartyNotices.txt",
        "build.json",
    ] {
        let bytes = match name {
            "runtime.json" => serde_json::to_vec(&manifest)?,
            "infer-directml.exe" => fs::read(std::env::current_exe()?)?,
            _ => format!("fixture {version}: {name}").into_bytes(),
        };
        sums[name] = json!(format!("{:x}", Sha256::digest(&bytes)));
        zip.start_file(name, opts)?;
        zip.write_all(&bytes)?;
    }
    zip.start_file("checksums.json", opts)?;
    zip.write_all(&serde_json::to_vec(&sums)?)?;
    drop(zip.finish()?);
    Ok(Package {
        pin: digest(&path)?,
        path,
    })
}
fn check(s: &Settings, active: &str, count: usize) -> Result<()> {
    let disk = Settings::load()?;
    ensure!(json!(s) == json!(disk), "memory and saved state diverged");
    ensure!(
        disk.active == active && disk.installed.len() == count,
        "wrong active version or inventory"
    );
    if !active.is_empty() {
        disk.probe(active)?;
    }
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--rpc") {
        return fixture_rpc();
    }
    let home = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("isolated home required")?);
    ensure!(
        home.is_absolute()
            && home.join(".rt06-isolated").is_file()
            && !home.join("AnimationAgent").exists(),
        "refusing non-isolated home"
    );
    let (a, b) = match args.as_slice() {
        [] => (
            fixture(&home, "1.0.0", false)?,
            fixture(&home, "1.1.0", false)?,
        ),
        [old, old_pin] => (
            Package {
                path: old.into(),
                pin: old_pin.clone(),
            },
            fixture(&home, "1.1.0", false)?,
        ),
        [old, old_pin, new, new_pin] => (
            Package {
                path: old.into(),
                pin: old_pin.clone(),
            },
            Package {
                path: new.into(),
                pin: new_pin.clone(),
            },
        ),
        _ => anyhow::bail!("expected two ZIP/path + SHA256 pairs"),
    };
    let mut s = Settings::load()?;
    s.install(&a.path, &a.pin)?;
    let old = s.active.clone();
    s.policy = Policy::Auto;
    s.save()?;
    check(&s, &old, 1)?;
    ensure!(s.install(&b.path, "bad hash").is_err());
    let broken = fixture(&home, "9.8.7", true)?;
    let error = s.install(&broken.path, &broken.pin).unwrap_err();
    ensure!(
        error.to_string().contains("无 DirectML 设备"),
        "unexpected failure: {error}"
    );
    ensure!(!s.root.join("directml/9.8.7").exists());
    check(&s, &old, 1)?;
    println!("PASS {old}: rejected bad digest and failed device probe");
    s.install(&b.path, &b.pin)?;
    let new = s.active.clone();
    ensure!(old != new, "two distinct versions required");
    check(&s, &new, 2)?;
    s.probe(&old)?;
    println!("PASS upgrade {old} -> {new}, previous version retained");
    let installed = s.root.join("directml").join(&new);
    fs::write(installed.join("build.json"), b"corrupt")?;
    ensure!(s.probe(&new).is_err());
    s.install(&b.path, &b.pin)?;
    check(&s, &new, 2)?;
    // Force a failure AFTER payload swap: block the config destination with a directory.
    let config = home.join("AnimationAgent/runtimes.json");
    let backup = home.join("saved.json");
    fs::write(installed.join("build.json"), b"pre-swap marker")?;
    fs::rename(&config, &backup)?;
    fs::create_dir(&config)?;
    let failed = s.install(&b.path, &b.pin);
    fs::remove_dir(&config)?;
    fs::rename(&backup, &config)?;
    let error = failed.unwrap_err();
    ensure!(
        error.downcast_ref::<tempfile::PersistError>().is_some(),
        "expected config persistence failure: {error}"
    );
    ensure!(fs::read(installed.join("build.json"))? == b"pre-swap marker");
    ensure!(json!(s) == json!(Settings::load()?));
    s.install(&b.path, &b.pin)?;
    check(&s, &new, 2)?;
    println!("PASS corruption detection, repair and failed-save rollback");
    s = Settings::load()?;
    s.probe(&old)?;
    s.active = old.clone();
    s.save()?;
    check(&s, &old, 2)?;
    s.remove(&new)?;
    check(&s, &old, 1)?;
    ensure!(!installed.exists() && s.policy == Policy::Auto);
    s.remove(&old)?;
    check(&s, "", 0)?;
    ensure!(s.policy == Policy::Cpu && !s.root.join("directml").join(&old).exists());
    println!("PASS rollback {new} -> {old}, remove inactive, remove active -> CPU");
    Ok(())
}
