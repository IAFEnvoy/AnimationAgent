use super::*;
use std::io::{Cursor, Write};

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn runtime_integrity_requires_external_pin_and_matching_payload() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mut hashes = BTreeMap::new();
    let manifest = json!({"version":"1.2.3", "schemaVersion":1, "protocol":1,
        "platform":"windows-x64", "id":"directml", "executable":"infer-directml.exe",
        "providers":["directml"], "formats":["onnx"], "adapters":["modnet"]});
    for name in names() {
        let file = dir.join(name);
        fs::write(
            &file,
            if name == "runtime.json" {
                manifest.to_string()
            } else {
                name.to_owned()
            },
        )?;
        hashes.insert(name, digest(&file)?);
    }
    let list = dir.join("checksums.json");
    fs::write(&list, serde_json::to_vec(&hashes)?)?;
    let pin = digest(&list)?;
    assert_eq!(verify(dir, &pin)?, "1.2.3");
    assert!(verify(dir, "").is_err());
    fs::write(dir.join("DirectML.dll"), "changed")?;
    assert!(verify(dir, &pin).is_err());
    Ok(())
}

#[test]
fn runtime_rejects_unlisted_archive_files_and_preserves_foreign_files() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut settings = Settings {
        root: tmp.path().to_owned(),
        ..Default::default()
    };
    let dir = settings.base()?.join("1.2.3");
    fs::create_dir(&dir)?;
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in std::iter::once("unexpected.txt").chain(names()) {
        writer.start_file(name, zip::write::SimpleFileOptions::default())?;
        writer.write_all(b"test")?;
    }
    assert!(unpack(&writer.finish()?.into_inner(), &dir).is_err());
    assert!(!dir.join("unexpected.txt").exists());
    settings.installed.insert("1.2.3".to_owned(), String::new());
    fs::write(dir.join("custom.txt"), "keep")?;
    fs::write(dir.join("runtime.json"), "test")?;
    assert!(settings.remove("1.2.3").is_err());
    assert_eq!(fs::read_to_string(dir.join("custom.txt"))?, "keep");
    assert!(dir.join("runtime.json").exists());
    Ok(())
}
