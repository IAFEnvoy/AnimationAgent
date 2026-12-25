"""Offline QA07, QA09, QA11 and LIB04c against prebuilt Windows executables."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
RELEASE = ROOT / "target/release"
GROUPS = {
    "qa07": (
        "engine::media::encoder::",
        "engine::media::audit_tests::export_progress_counts_frames_and_resets_eta_for_fallback",
    ),
    "qa09": (
        "desktop::timeline_panel::viewport::",
        "desktop::canvas::selection::axis_scale_and_rotation_keep_joint_center",
        "desktop::canvas::selection::snap_uses_nearest_screen_mark_and_safe_insets",
        "desktop::waveform::tests::",
        "engine::media::export_span_validates_episode_bounds",
        "engine::performance_tests::performance_long_video_random_seek_stays_inside_source_window",
        "engine::video_cache::tests::",
        "render::video::proxy::tests::",
    ),
    "qa11": (
        "desktop::beats::tests::",
        "desktop::capture_motion::tests::",
        "desktop::interpolate::tests::",
        "desktop::safeguards::launch_counter_resets_only_on_success",
        "desktop::speaker_camera::follow_is_selective_repeatable_and_removable",
        "desktop::startup::tests::",
        "desktop::startup_view::tests::",
    ),
    "lib04c": (
        "desktop::library::character_selection_roundtrip_remaps_child_order_and_animation_targets",
        "project::personal::health::tests::",
        "project::personal::reclaim::tests::",
        "project::personal::tests::",
        "project::personal::transfer::fault_tests::",
    ),
}
NEW = {
    "qa09": (
        "desktop::timeline_panel::tests::long_ruler_limits_ticks_to_scrolled_view_with_label_margin",
        "desktop::timeline_panel::tests::beat_snap_uses_logical_points_and_preserves_tie_order",
        "desktop::waveform::tests::pyramid_range_matches_base_scan_for_misaligned_and_partial_ranges",
    ),
    "lib04c": (
        "desktop::library::character_layers_keep_source_order_in_deep_graph_with_detached_cycle",
        "desktop::library::character_layers_resolve_duplicate_parent_ids_like_the_stage",
    ),
}
MEDIA = {
    "qa09": (
        "engine::media::audit_tests::export_only_second_scene_window_with_sound",
        "engine::media::audit_tests::preserve_pitch_slow_motion_keeps_audio_past_source_duration",
    ),
    "qa11": (
        "desktop::interpolate::tests::fixture_round_trip_preserves_duration_and_refuses_overwrite",
        "desktop::interpolate::tests::audio_beyond_last_video_frame_is_not_trimmed",
    ),
}
ENCODER_LABELS = {
    "nvenc": "NVIDIA NVENC",
    "qsv": "Intel Quick Sync",
    "amf": "AMD AMF",
    "cpu": "CPU · x264",
}


def run(out, env, name, command, seconds):
    start = time.monotonic()
    log = out / f"{name}.log"
    timed_out = False
    with log.open("wb") as stream:
        process = subprocess.Popen(
            command, cwd=out, env=env, stdin=subprocess.DEVNULL,
            stdout=stream, stderr=subprocess.STDOUT, creationflags=subprocess.CREATE_NO_WINDOW,
        )
        try:
            code = process.wait(timeout=seconds)
        except subprocess.TimeoutExpired:
            timed_out = True
            subprocess.run(
                ["taskkill.exe", "/PID", str(process.pid), "/T", "/F"],
                stdout=stream, stderr=subprocess.STDOUT, timeout=5, check=False,
            )
            if process.poll() is None:
                process.kill()
            process.wait(timeout=5)
            code = process.returncode
    with (out / "timings.tsv").open("a", encoding="utf-8") as report:
        print(name, process.pid, f"{time.monotonic() - start:.3f}", code, timed_out,
              sep="\t", file=report)
    return code == 0 and not timed_out, log.read_text(encoding="utf-8", errors="replace")


def names(log):
    return set(re.findall(r"^(.+): test$", log, flags=re.MULTILINE))


def select(group, available, ignored, baseline, media):
    required = GROUPS[group] + (() if baseline else NEW.get(group, ()))
    candidates = available - ignored
    for prefix in required:
        if not any(test == prefix or (prefix.endswith("::") and test.startswith(prefix))
                   for test in candidates):
            raise ValueError(f"missing active test/filter {prefix}")
    selected = sorted(test for test in candidates if any(
        test == prefix or (prefix.endswith("::") and test.startswith(prefix))
        for prefix in required
    ))
    if media:
        if missing := set(MEDIA.get(group, ())) - available:
            raise ValueError(f"missing media tests {', '.join(sorted(missing))}")
        selected = sorted(set(selected).union(MEDIA.get(group, ())))
    return selected


def export_probe(out, env, app, ffmpeg, required, expect_auto):
    project = out / "encoder-fixture.anime"
    project.write_text(json.dumps({
        "meta": {"version": "2.0.0", "fps": 25, "resolution": {"w": 320, "h": 180}},
        "episodes": [{"id": "ep", "scenes": [{
            "id": "scene", "setup": {"objects": []},
            "script": [{"id": "hold", "type": "action", "duration": 400, "actions": []}],
        }]}],
    }), encoding="utf-8")

    ok = True
    for mode in ("cpu", "auto", "nvenc", "qsv", "amf"):
        output = out / f"encoder-{mode}.mp4"
        encoded, log = run(out, env, f"export-{mode}",
                           [app, "export", project, output, "1", mode], 45)
        if not encoded:
            label = ENCODER_LABELS.get(mode)
            encoder_error = label and f"{label} 编码失败" in log
            allowed = bool(encoder_error and mode not in {"cpu", required})
            print(f"QA07 {mode}: {'encoder rejected' if allowed else 'export failed'}, "
                  f"see export-{mode}.log", flush=True)
            ok &= allowed
            continue
        decoded, frames_log = run(out, env, f"decode-{mode}", [
            ffmpeg, "-nostdin", "-v", "info", "-xerror", "-protocol_whitelist", "file",
            "-i", output, "-map", "0:v:0", "-vf", "showinfo", "-f", "null", "-",
        ], 10)
        frames = re.findall(r"\bn:\s*(\d+)\b[^\r\n]*?\bs:(\d+)x(\d+)\b", frames_log)
        used = next((key for key, label in ENCODER_LABELS.items() if f"已导出 · {label}" in log), None)
        expected = expect_auto if mode == "auto" else mode
        valid = bool(decoded and frames == [(str(i), "320", "180") for i in range(10)]
                     and used and (expected is None or used == expected))
        print(f"QA07 {mode}: {used or 'encoder label missing'}, "
              f"{'10 decoded 320x180 frames' if valid else 'verification failed'}", flush=True)
        ok &= valid
    return ok


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, type=Path, help="prebuilt aa_core test executable")
    parser.add_argument("--release", type=Path, default=RELEASE, help="directory containing DLLs")
    parser.add_argument("--baseline", action="store_true", help="allow a build predating the new Rust tests")
    parser.add_argument("--media", action="store_true", help="include local FFmpeg fixture tests")
    parser.add_argument("--app", type=Path, help="also exercise the app CLI for all four encoders and auto")
    parser.add_argument("--ffmpeg", type=Path, help="local FFmpeg for media tests and output verification")
    parser.add_argument("--require-hardware", choices=("nvenc", "qsv", "amf"),
                        help="fail if this vendor's explicit export fails")
    parser.add_argument("--expect-auto", choices=tuple(ENCODER_LABELS),
                        help="require this encoder in auto mode, e.g. cpu on a CPU-only machine")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("Windows release binaries are required")
    if (args.require_hardware or args.expect_auto) and not args.app:
        parser.error("--require-hardware and --expect-auto require --app")

    exe = args.exe.resolve()
    release = args.release.resolve()
    app = args.app.resolve() if args.app else None
    ffmpeg = args.ffmpeg or shutil.which("ffmpeg.exe")
    if args.media or app:
        if not ffmpeg or Path(ffmpeg).name.lower() != "ffmpeg.exe":
            parser.error("provide a local ffmpeg.exe via --ffmpeg")
        ffmpeg = Path(ffmpeg).resolve()
    else:
        ffmpeg = None
    for file in (exe, app, ffmpeg):
        if file is not None and not file.is_file():
            parser.error(f"file missing: {file}")
    if not release.is_dir():
        parser.error(f"DLL directory missing: {release}")

    out = Path(tempfile.mkdtemp(prefix="aa-fourth-qa-"))
    print(f"Logs and fixtures: {out}", flush=True)
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("AA_")}
    env.update(dict.fromkeys(("TEMP", "TMP", "LOCALAPPDATA", "APPDATA"), str(out)))
    env.update(RAYON_NUM_THREADS="2")
    # Keep media selection independent of the caller's PATH.
    env["PATH"] = os.pathsep.join(str(path) for path in [
        *([ffmpeg.parent] if ffmpeg else []), release, Path(os.environ["SystemRoot"]) / "System32",
    ])

    with (out / "binaries.txt").open("w", encoding="utf-8") as manifest:
        bundled = app.parent / "tools/ffmpeg.exe" if app else None
        for path in (exe, app, ffmpeg, bundled):
            if path and path.is_file():
                with path.open("rb") as binary:
                    digest = hashlib.file_digest(binary, "sha256").hexdigest()
                print(path, digest, file=manifest)
    with (out / "timings.tsv").open("w", encoding="utf-8") as report:
        print("task\tpid\tseconds\texit\ttimed_out", file=report)

    listed, inventory = run(out, env, "list", [exe, "--list"], 10)
    ignored_listed, ignored_inventory = run(out, env, "list-ignored", [exe, "--ignored", "--list"], 10)
    if not listed or not ignored_listed:
        parser.exit(1, f"Could not enumerate tests. See {out}\n")
    available, ignored = names(inventory), names(ignored_inventory)
    ok = True
    for group in GROUPS:
        try:
            selected = select(group, available, ignored, args.baseline, args.media)
        except ValueError as error:
            print(f"{group}: {error}", flush=True)
            ok = False
            continue
        passed, log = run(out, env, group, [
            exe, "--exact", "--include-ignored", "--nocapture", "--test-threads=1", *selected,
        ], 60)
        valid = passed and bool(re.search(
            rf"test result: ok\. {len(selected)} passed; 0 failed; 0 ignored;", log
        ))
        print(f"{group}: {'PASS' if valid else 'FAIL'} ({len(selected)} selected)", flush=True)
        ok &= valid
    if app:
        ok &= export_probe(out, env, app, ffmpeg, args.require_hardware, args.expect_auto)
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
