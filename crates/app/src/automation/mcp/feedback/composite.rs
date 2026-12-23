use super::*;
use crate::{
    engine::video_overlay as video,
    render::{Renderer, stage::Layout},
};
use image::GenericImage;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

#[cfg(test)]
mod cases;
mod guard;
mod self_check;

const FRAME: &str = "render_scene_frame";
const SHEET: &str = "render_scene_contact_sheet";
const MAX_TILES: usize = 8;
const GUTTER: u32 = 4;
const MAX_DRAWS: u64 = 96; // includes GPU feedback pre-roll, across the entire request
static RENDER: Mutex<()> = Mutex::new(());

pub(super) fn spec(sheet: bool) -> V {
    let mut props = json!({
        "scene":{"type":"string"}, "revision":{"type":"string"},
        "mode":{"type":"string","enum":["setup","performance"]}
    });
    let time = json!({"type":"number","minimum":0});
    let key = if sheet {
        props["times_ms"] = json!({"type":"array","minItems":1,"maxItems":MAX_TILES,"items":time});
        "times_ms"
    } else {
        props["time_ms"] = time;
        "time_ms"
    };
    tool(
        if sheet { SHEET } else { FRAME },
        if sheet {
            "Render 1-8 composited samples from a revision-bound scene as one PNG contact sheet, in input order. Use scene-relative milliseconds (0 only in setup mode). Performance includes subtitles and enabled video overlays. Returns frame_image and tile rectangles. Only project-local media are allowed."
        } else {
            "Render the revision-bound scene composite, including performance subtitles and video overlays, as frame_image (PNG). Use scene-relative milliseconds (0 only in setup mode). Only project-local media are allowed."
        },
        props,
        &["scene", "revision", "mode", key],
    )
}

struct Request<'a> {
    scene: &'a V,
    episode: &'a V,
    scene_index: usize,
    sheet: bool,
    setup: bool,
    times: Vec<f64>,
}
impl<'a> Request<'a> {
    fn parse(project: &'a V, name: &str, args: &V) -> Result<Self> {
        let (sheet, key) = match name {
            FRAME => (false, "time_ms"),
            SHEET | "render_self_check" => (true, "times_ms"),
            _ => bail!("未知场景画面工具"),
        };
        ensure!(
            args.as_object().is_some_and(|a| a
                .keys()
                .all(|k| { matches!(k.as_str(), "scene" | "revision" | "mode") || k == key })),
            "无效场景画面参数"
        );
        let id = args["scene"].as_str().context("需要场景 ID")?;
        let mut matches = timeline::arr(project, "episodes").iter().flat_map(|ep| {
            timeline::arr(ep, "scenes")
                .iter()
                .enumerate()
                .filter_map(move |(i, s)| (s["id"] == id).then_some((ep, i, s)))
        });
        let (episode, scene_index, scene) = matches.next().context("找不到场景")?;
        ensure!(matches.next().is_none(), "场景 ID 不唯一");
        super::super::check_revision(scene, args)?;
        let setup = match args["mode"].as_str() {
            Some("setup") => true,
            Some("performance") => false,
            _ => bail!("需要 setup 或 performance 模式"),
        };
        // Reject excessive blocks before even scanning the whole timeline for duration.
        ensure!(
            timeline::arr(scene, "script").len() <= 512,
            "场景脚本超出预览上限"
        );
        let end = if setup { 0. } else { timeline::length(scene) };
        ensure!(end.is_finite(), "场景时长无效");
        let values = if sheet {
            let a = args[key].as_array().context("需要 times_ms 数组")?;
            ensure!(
                (1..=MAX_TILES).contains(&a.len()),
                "联系表需要 1–8 个采样时间"
            );
            a.as_slice()
        } else {
            std::slice::from_ref(&args[key])
        };
        let times = values
            .iter()
            .map(|value| {
                let t = value.as_f64().context("采样时间必须是数字")?;
                ensure!((0. ..=f64::from(end)).contains(&t), "场景时间越界");
                Ok(t)
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            scene,
            episode,
            scene_index,
            sheet,
            setup,
            times,
        })
    }

    fn video_timing(&self, fps: f32) -> Result<(f32, u64)> {
        let scenes = timeline::arr(self.episode, "scenes");
        ensure!(scenes.len() <= 512, "分集场景数量超出画面时钟上限");
        let mut start = 0.;
        let mut total = 0.;
        // Match the desktop clock. Sibling scenes contribute duration only;
        // nothing in them is evaluated or used to resolve assets.
        for (i, scene) in scenes.iter().enumerate() {
            ensure!(
                timeline::arr(scene, "script").len() <= 512,
                "分集脚本超出画面时钟上限"
            );
            if i == self.scene_index {
                start = total;
            }
            total += timeline::length(scene);
        }
        ensure!(total.is_finite(), "分集时长无效");
        Ok((start, (total * fps / 1000.).ceil() as u64))
    }
}

struct Grid {
    cols: u32,
    width: u32,
    height: u32,
    tile_w: u32,
    tile_h: u32,
}
impl Grid {
    fn new(project: &V, sheet: bool, count: usize) -> Self {
        let (cols, rows, max_w, max_h) = if sheet {
            let cols = (1..=3).find(|c| c * c >= count as u32).unwrap();
            (cols, (count as u32).div_ceil(cols), 384, 256)
        } else {
            (1, 1, 960, 720)
        };
        let aspect = Layout::for_project(project).aspect;
        let w = (max_w as f32).min(max_h as f32 * aspect);
        let (tile_w, tile_h) = (w.round() as u32, (w / aspect).round() as u32);
        Self {
            cols,
            tile_w,
            tile_h,
            width: cols * tile_w + (cols - 1) * GUTTER,
            height: rows * tile_h + (rows - 1) * GUTTER,
        }
    }
    fn origin(&self, index: usize) -> (u32, u32) {
        let index = index as u32;
        (
            index % self.cols * (self.tile_w + GUTTER),
            index / self.cols * (self.tile_h + GUTTER),
        )
    }
}

pub(super) fn render(project: &V, root: &Path, name: &str, args: &V) -> Result<V> {
    let request = Request::parse(project, name, args)?;
    // A desktop worker must not contend with other requests for GPU memory or
    // reuse window playback/history. Competing requests fail fast, not queue here.
    let _lease = RENDER
        .try_lock()
        .map_err(|_| anyhow::anyhow!("场景画面渲染器正在忙，请稍后重试"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut guard = guard::Guard::new(root, deadline)?;
    guard.scene(project, request.scene, request.setup)?;
    let root = guard.root().to_path_buf();
    let grid = Grid::new(project, request.sheet, request.times.len());
    let fps = n(&project["meta"], "fps", 25.).clamp(1., 120.);
    let config = video::config(project);
    let with_video = !request.setup
        && (config["progress"]["enabled"] == true || config["watermark"]["enabled"] == true);
    let timing = if with_video {
        guard.overlay(project)?;
        Some(request.video_timing(fps)?)
    } else {
        None
    };
    guard.check_time()?;
    let mut renderer =
        Renderer::headless(grid.tile_w, grid.tile_h).context("无法初始化场景画面 GPU")?;
    // Samples are evaluated chronologically to reuse live feedback without
    // accumulating cached checkpoints. The result still follows input order.
    renderer.sequential_export();
    let mut remaining = MAX_DRAWS;
    let art = if let Some((start, frames)) = timing {
        let art = video::Art::prepare_checked(
            &root,
            project,
            Some((renderer.device.clone(), renderer.queue.clone())),
            |frame| {
                ensure!(remaining > 0, "超过场景预览渲染帧数上限");
                remaining -= 1;
                guard.frame(project, frame)
            },
        )?;
        Some((art, start, frames))
    } else {
        None
    };
    let mut order = (0..request.times.len()).collect::<Vec<_>>();
    order.sort_by(|&a, &b| request.times[a].total_cmp(&request.times[b]));
    let mut pixels = RgbaImage::from_pixel(grid.width, grid.height, Rgba([24, 30, 40, 255]));
    let mut last: Option<(f32, RgbaImage)> = None;
    for index in order {
        let time = request.times[index] as f32;
        let (x, y) = grid.origin(index);
        guard.check_time()?;
        if last.as_ref().is_none_or(|(t, _)| *t != time) {
            renderer.draw_scene_checked(
                &root,
                project,
                request.scene,
                time,
                request.setup,
                &mut remaining,
                |frame| guard.frame(project, frame),
            )?;
            ensure!(
                renderer.warning.is_empty(),
                "场景画面渲染不完整：{}",
                renderer.warning
            );
            let mut rgba = RgbaImage::from_raw(grid.tile_w, grid.tile_h, renderer.pixels()?)
                .context("场景画面尺寸无效")?;
            if let Some((art, start, frames)) = &art {
                let clock =
                    video::Clock::sample(*start + time, *frames, fps).for_scene(request.scene);
                let layers = video::layout(
                    project,
                    art,
                    (grid.tile_w as f32, grid.tile_h as f32),
                    &clock,
                );
                video::composite(&mut rgba, art, &layers);
            }
            last = Some((time, rgba));
        }
        pixels.copy_from(&last.as_ref().unwrap().1, x, y)?;
    }
    guard.check_time()?;
    if name == "render_self_check" {
        let result = self_check::inspect(&pixels, &grid, &request.times, args);
        guard.check_time()?;
        return Ok(result);
    }
    let mut result = json!({
        "scene": request.scene["id"], "revision": args["revision"], "mode": args["mode"],
        "kind": if request.sheet { "contact_sheet" } else { "composite" },
        "frame_image": png(grid.width, grid.height, pixels.as_raw())?
    });
    if request.sheet {
        result["tiles"] =
            json!((0..request.times.len()).map(|i| {
            let (x, y) = grid.origin(i);
            json!({"time_ms":args["times_ms"][i],"x":x,"y":y,"width":grid.tile_w,"height":grid.tile_h})
        }).collect::<Vec<_>>());
    } else {
        result["time_ms"] = args["time_ms"].clone();
    }
    guard.check_time()?;
    Ok(result)
}
