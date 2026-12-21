//! Shared fixture loading and the one time sequence used by BOTH R2 stage PoCs.
use anyhow::{Context, Result, anyhow};
use serde_json::Value as V;
use std::path::{Path, PathBuf};

pub const UPDATE_COUNT: usize = 120;
pub const UPDATE_STEP_MS: u64 = 33;
pub const TIMES_MS: [f32; 6] = [0.0, 100.0, 200.0, 300.0, 400.0, 120.0];

pub fn update_time(i: usize) -> f32 {
    TIMES_MS[i % TIMES_MS.len()]
}

pub struct Loaded {
    pub project_path: PathBuf,
    pub root: PathBuf,
    pub project: V,
    pub scene: V,
}

/// Load examples/stage.aaproj through aa_core's public project service (the
/// same loader that opens native packages).  The private Document type is not
/// reachable from outside aa_core; services::project(0, ...) is public.
pub fn load_stage_project() -> Result<Loaded> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../..");
    let project_path = repo.join("examples/stage.aaproj").canonicalize()
        .with_context(|| format!("stage fixture missing under {}", repo.display()))?;
    let input = serde_json::to_vec(&project_path)?;
    let mut output: Option<V> = None;
    {
        let mut sink = |tag: u32, bytes: &[u8]| -> Result<()> {
            if tag == 0 {
                output = Some(serde_json::from_slice(bytes)?);
            }
            Ok(())
        };
        aa_core::services::project(0, &input, &mut sink)?;
    }
    let project = output.ok_or_else(|| anyhow!("project service returned no payload"))?;
    let scene = project["episodes"][0]["scenes"][0].clone();
    if !scene.is_object() {
        return Err(anyhow!("stage fixture has no episode/scene 0"));
    }
    let root = project_path.parent().unwrap().to_path_buf();
    Ok(Loaded { project_path, root, project, scene })
}

pub fn report_dir() -> PathBuf {
    if let Ok(p) = std::env::var("AA_R2_POC_OUT") {
        return PathBuf::from(p);
    }
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../results/quick-r2/poc")
}

pub fn percentile(mut v: Vec<f64>, q: f64) -> f64 {
    if v.is_empty() { return 0.0; }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let idx = ((v.len() as f64 * q).ceil() as usize).saturating_sub(1).min(v.len() - 1);
    v[idx]
}
