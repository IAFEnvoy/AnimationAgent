use std::process::Command;

#[test]
fn version_runs_without_any_agent_or_editor_dll() -> std::io::Result<()> {
    let directory = std::env::temp_dir().join(format!(
        "aa-screenplay-offline-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory)?;
    let output = Command::new(env!("CARGO_BIN_EXE_aa_screenplay"))
        .arg("--version")
        .current_dir(&directory)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("aa_screenplay"), "{text}");
    std::fs::remove_dir_all(&directory)?;
    Ok(())
}
