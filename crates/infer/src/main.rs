mod adapters;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead},
    time::Instant,
};
const DML: bool = cfg!(feature = "directml");
fn init() -> Result<()> {
    let dll = std::env::current_exe()?.with_file_name(if cfg!(windows) {
        "onnxruntime.dll"
    } else {
        "libonnxruntime.so"
    });
    ort::init_from(dll)?.commit();
    Ok(())
}
fn dispatch(r: &Value) -> Result<Value> {
    ensure!(r["protocol"] == 1 && r["id"].is_u64(), "协议不兼容");
    let op = r["op"].as_str().context("缺少操作")?;
    let provider = if DML { "directml" } else { "cpu" };
    let adapters = if DML {
        json!(["modnet"])
    } else {
        json!(["modnet", "vits-zh"])
    };
    match op {
        "hello" | "capabilities" => Ok(
            json!({"provider":provider,"adapters":adapters,"format":"onnx","version":option_env!("AA_RUNTIME_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))}),
        ),
        "devices" => {
            init()?;
            drop(adapters::builder(false)?);
            Ok(json!([format!("{provider}:0")]))
        }
        "probe" | "benchmark" | "run" => {
            ensure!(
                adapters.as_array().unwrap().contains(&r["adapter"]),
                "不支持该适配器"
            );
            let start = Instant::now();
            init()?;
            let mut result = if op == "probe" {
                let f = if r["adapter"] == "modnet" {
                    "model.onnx"
                } else {
                    "vits-aishell3.int8.onnx"
                };
                drop(adapters::builder(false)?.commit_from_file(
                    std::path::Path::new(r["path"].as_str().context("缺少路径")?).join(f),
                )?);
                json!({"execution":"unknown"})
            } else {
                adapters::run(r)?
            };
            result["elapsedMs"] = json!(start.elapsed().as_millis());
            Ok(result)
        }
        "shutdown" | "unload" => Ok(Value::Null),
        _ => anyhow::bail!("未知操作"),
    }
}
fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() != Some("--rpc") {
        let r = serde_json::from_reader(io::stdin().lock())?;
        init()?;
        return adapters::run(&r).map(|_| ());
    }
    // One task per process. The owner cancels by terminating the worker.
    let r: Value = serde_json::from_str(&io::stdin().lock().lines().next().context("缺少请求")??)?;
    let id = &r["id"];
    let reply = match dispatch(&r) {
        Ok(result) => json!({"protocol":1,"id":id,"result":result}),
        Err(e) => json!({"protocol":1,"id":id,"error":format!("{e:#}")}),
    };
    println!("{reply}");
    Ok(())
}
#[test]
fn negotiation() {
    assert!(dispatch(&json!({"protocol":2,"op":"hello","id":1})).is_err());
    assert!(dispatch(&json!({"protocol":1,"id":1,"op":"hello"})).is_ok());
}
