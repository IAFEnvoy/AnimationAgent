use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn worker_recovers_and_stops_at_shutdown() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_infer"))
        .arg("--rpc")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin, "not-json").unwrap();
    for (id, op) in [
        "hello",
        "bad",
        "capabilities",
        "unload",
        "shutdown",
        "hello",
    ]
    .iter()
    .enumerate()
    {
        writeln!(stdin, "{}", json!({"protocol":1,"id":id,"op":op})).unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let frames: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(frames.len(), 6);
    assert!(frames[0]["error"].is_string());
    for (id, f) in frames[1..].iter().enumerate() {
        assert_eq!(f["id"], id);
        assert_eq!(f.get("error").is_some(), id == 1);
        assert_eq!(f.get("result").is_some(), id != 1);
    }
    assert_eq!(frames[1]["result"]["persistent"], true);
}

#[test]
#[ignore = "requires ORT DLL and AA_MODNET_FIXTURE with model.onnx and portrait.jpg"]
fn benchmark_reports_progress_and_releases_session() {
    // Optional local model fixture; no downloads or hardware assumptions in ordinary CI.
    let root = std::env::var_os("AA_MODNET_FIXTURE").expect("set AA_MODNET_FIXTURE");
    let root = std::path::PathBuf::from(root);
    let dir = std::env::temp_dir().join(format!("benchmark-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_infer"))
        .arg("--rpc")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for (id, op) in ["devices", "identity", "benchmark", "run", "shutdown"]
        .iter()
        .enumerate()
    {
        writeln!(stdin,"{}",json!({"protocol":1,"id":id,"op":op,"progress":true,"adapter":"modnet","image":root.join("portrait.jpg"),"path":root,"output":dir.join("out.png"),"profileDir":dir,"allowPartial":true})).unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let mut stages = vec![];
    let mut next = 0;
    for line in String::from_utf8(out.stdout).unwrap().lines() {
        println!("{line}");
        let f: Value = serde_json::from_str(line).unwrap();
        assert_eq!(f["id"], next);
        if let Some(s) = f["stage"].as_str() {
            stages.push(s.to_owned());
            continue;
        }
        if next != 1 {
            assert!(f.get("result").is_some());
        }
        if next == 2 {
            assert_eq!(
                stages,
                [
                    "initialize",
                    "load",
                    "prepare",
                    "compile",
                    "infer",
                    "steady",
                    "output",
                    "release"
                ]
            );
            for field in ["initUs", "loadUs", "firstUs", "steadyUs", "releaseUs"] {
                assert!(f["result"][field].is_u64());
            }
            #[cfg(windows)]
            for field in ["baseline", "beforeRelease", "afterRelease"] {
                assert!(f["result"][field]["workingSetBytes"].is_u64());
            }
        }
        if next == 3 {
            assert!(f["result"]["steadyUs"].is_null());
        }
        next += 1;
    }
    assert_eq!(next, 5);
    std::fs::remove_dir_all(dir).unwrap();
}
