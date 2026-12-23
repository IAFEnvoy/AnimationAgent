mod adapters;
mod metrics;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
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
        json!([
            "modnet", "vits-zh", "melo", "wav2vec", "gtcrn", "kim", "anime4x", "pose", "rife"
        ])
    };
    match op {
        "hello" | "capabilities" => Ok(
            json!({"persistent":true,"provider":provider,"adapters":adapters,"format":"onnx","version":option_env!("AA_RUNTIME_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))}),
        ),
        "identity" => Ok(if DML {
            metrics::identity().unwrap_or(Value::Null)
        } else {
            Value::Null
        }),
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
            if op != "run" {
                adapters::unload();
            }
            let start = Instant::now();
            progress(r, "initialize");
            let baseline = (op == "benchmark").then(metrics::memory);
            init()?;
            let init_us = start.elapsed().as_micros();
            progress(r, "load");
            let mut result = if op == "probe" {
                let f = match r["adapter"].as_str().unwrap_or_default() {
                    "modnet" => "model.onnx",
                    "melo" => "model.int8.onnx",
                    "vits-zh" => "vits-aishell3.int8.onnx",
                    a => adapters::file(a)?,
                };
                drop(adapters::builder(false)?.commit_from_file(
                    std::path::Path::new(r["path"].as_str().context("缺少路径")?).join(f),
                )?);
                json!({"execution":"unknown"})
            } else {
                adapters::run(r)?
            };
            if op == "benchmark" {
                result["baseline"] = json!(baseline);
                result["initUs"] = json!(init_us);
            }
            result["elapsedMs"] = json!(start.elapsed().as_millis());
            Ok(result)
        }
        "shutdown" | "unload" => {
            adapters::unload();
            Ok(Value::Null)
        }
        _ => anyhow::bail!("未知操作"),
    }
}
fn main() -> Result<()> {
    if std::env::args().nth(1).as_deref() != Some("--rpc") {
        let r = serde_json::from_reader(io::stdin().lock())?;
        init()?;
        return adapters::run(&r).map(|_| ());
    }
    for line in io::stdin().lock().lines() {
        let r: Value = match serde_json::from_str(&line?) {
            Ok(r) => r,
            Err(e) => {
                emit(json!({"protocol":1,"id":null,"error":e.to_string()}))?;
                continue;
            }
        };
        let result = dispatch(&r);
        let stop = result.is_ok() && r["op"] == "shutdown";
        let id = &r["id"];
        emit(match result {
            Ok(result) => json!({"protocol":1,"id":id,"result":result}),
            Err(e) => json!({"protocol":1,"id":id,"error":format!("{e:#}")}),
        })?;
        if stop {
            break;
        }
    }
    Ok(())
}
fn emit(value: Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()
}
fn progress(r: &Value, stage: &str) {
    if r["progress"] == true && r["id"].is_u64() && r.get("op").is_some() {
        let _ = emit(json!({"protocol":1,"id":r["id"],"stage":stage}));
    }
}
#[test]
fn negotiation() {
    assert!(dispatch(&json!({"protocol":2,"op":"hello","id":1})).is_err());
    assert!(dispatch(&json!({"protocol":1,"id":1,"op":"hello"})).is_ok());
}
