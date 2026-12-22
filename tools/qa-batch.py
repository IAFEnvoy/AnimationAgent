"""Windows release-only QA04 + video QA09. No build or GUI."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
REL = ROOT / 'target/release'
GPU = ['tests::render::', 'render::preview::tests::', 'render::stage::',
       'feedback::composite::cases::real_png', 'storyboard::tests::gpu_poster',
       'render::offscreen::tests::']
VIDEO = ['desktop::timeline_panel::video::', 'desktop::timeline_panel::viewport::',
         'desktop::canvas::selection::', 'tests::transforms::', 'render::video::',
         'engine::media::audit_tests::video_', 'preserve_pitch_slow_motion',
         'engine::media::export_span_', 'engine::timeline::video_clip::']
MEDIA = ['actual_alpha_and_seeking_with_ffmpeg', 'video_renderer_composes_transparency_and_rewinds',
         'export_only_second_scene_window_with_sound']


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path)
    args = parser.parse_args()
    exe = (args.exe or max((REL/'deps').glob('aa_core-*.exe'), key=os.path.getmtime)).resolve()
    if not re.fullmatch(r'aa_core-[0-9a-f]+\.exe', exe.name):
        parser.error('expected aa_core release test executable')
    out = Path(tempfile.mkdtemp(prefix='qa-batch-'))
    print(out, flush=True)
    start = int(time.time())
    deadline = time.monotonic() + 150
    env = {k:v for k,v in os.environ.items() if not k.startswith('AA_')}
    env.update(TEMP=str(out), TMP=str(out), LOCALAPPDATA=str(out), APPDATA=str(out),
               AA_EXT05_FFMPEG=shutil.which('ffmpeg.exe') or '',
               AA_EXT05_BUNDLED=str(ROOT/'packaging/windows/ffmpeg/ffmpeg.exe'),
               RAYON_NUM_THREADS='2')
    env['PATH'] = str(REL) + os.pathsep + env['PATH']

    def note(line):
        print(line, flush=True)
        with (out/'results.txt').open('a', encoding='utf8') as f:
            print(line, file=f)

    def run(name, cmd, limit, minimum=0):
        t = time.monotonic()
        if t >= deadline:
            note(name + ' NOT RUN: budget exhausted')
            return False
        log = out/(name+'.log')
        with log.open('wb') as f:
            p = sp.Popen(cmd, cwd=out, env=env, stdout=f, stderr=sp.STDOUT,
                         creationflags=sp.CREATE_NO_WINDOW)
            try:
                code = p.wait(timeout=min(limit, deadline-t))
            except sp.TimeoutExpired:
                sp.run(['taskkill', '/PID', str(p.pid), '/T', '/F'], timeout=5, check=True)
                note(name + ' TIMEOUT')
                return False
        text = log.read_text('utf8', errors='replace')
        result = re.search(r'test result: ok\. (\d+) passed; 0 failed; (\d+) ignored', text)
        ok = code == 0 and (not minimum or (result and int(result[1]) >= minimum and int(result[2]) == (1 if name == 'video' else 0)))
        note(f'{name} pid={p.pid} exit=0x{code & 0xffffffff:08x} {time.monotonic()-t:.2f}s '
             + (result[0] if result else '') + (' PASS' if ok else ' FAIL'))
        return bool(ok)

    for path in (exe, REL/'animation-agent.exe', Path(env['AA_EXT05_FFMPEG']), Path(env['AA_EXT05_BUNDLED'])):
        note(f'{path} sha256={hashlib.sha256(path.read_bytes()).hexdigest()}')
    ps = ['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
          "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $ErrorActionPreference='Stop';"]
    def probe(name, script):
        return run(name, ps[:-1]+[ps[-1]+script], 10)

    ok = probe('drivers', 'Get-CimInstance Win32_VideoController | fl Name,DriverVersion; '
               '(Get-Item "$env:SystemRoot/System32/vulkan-1.dll").VersionInfo.FileVersion')
    for i, n in enumerate((1, 4, 4, 4)):
        if not run(f'gpu-{i}-t{n}', [exe, *GPU, f'--test-threads={n}'], 40 if i == 0 else 25, 21):
            ok = False
            break
    time.sleep(2)
    ok &= probe('events', f'$s=[DateTimeOffset]::FromUnixTimeSeconds({start}).LocalDateTime; ' + r'''
    $end=Get-Date; "$s - $end"
    try { $events=Get-WinEvent -FilterHashtable @{LogName='Application';Id=1000,1001;StartTime=$s;EndTime=$end} }
    catch { if ($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound*') {throw} }
    $hits=@($events | Where-Object Message -Match 'aa_core-|vulkan-1\.dll')
    "matches=$($hits.Count)"; $hits | fl TimeCreated,Id,Message
    if ($hits.Count) {exit 1}''')
    ok &= run('video', [exe, *VIDEO, '--test-threads=1'], 25, 24)
    ok &= run('media', [exe, *MEDIA, '--ignored', '--test-threads=1'], 35, 3)
    ok &= run('clip', [sys.executable, '-I', '-B', ROOT/'tools/video-clip-smoke.py',
                       '--release', REL, '--encoder', env['AA_EXT05_BUNDLED']], 45)
    return 0 if ok else 1


if __name__ == '__main__':
    sys.exit(main())
