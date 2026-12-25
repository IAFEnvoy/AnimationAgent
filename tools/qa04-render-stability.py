"""Retest Windows release GPU rendering in serial and overlapping processes."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time


ROOT = Path(__file__).resolve().parents[1]
RELEASE = ROOT / 'target/release'
FILTERS = (
    'tests::render::', 'render::preview::tests::', 'render::stage::',
    'feedback::composite::cases::real_png', 'storyboard::tests::gpu_poster',
    'render::offscreen::tests::overlapping_jobs_keep_targets_and_pixels_isolated',
    'gpu_nested_mask', 'psd::tests::blend_keys',
)
SHARED = FILTERS[5]
SUMMARY = re.compile(r'test result: ok\. (\d+) passed; 0 failed; 0 ignored; (\d+) measured;')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path)
    parser.add_argument('--rounds', type=int, default=3, help='overlapping process pairs')
    args = parser.parse_args()
    if os.name != 'nt' or args.rounds < 1:
        parser.error('requires Windows and at least one parallel round')
    source = (args.exe or max((RELEASE/'deps').glob('aa_core-*.exe'),
                              key=lambda p: p.stat().st_mtime)).resolve()
    out = Path(tempfile.mkdtemp(prefix='qa04-render-', dir=ROOT/'target'))
    print(out, flush=True)
    exe = out/source.name
    exe.write_bytes(source.read_bytes())
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(('AA_', 'WGPU_', 'VK_', 'RAYON_'))}
    env['PATH'] = str(RELEASE) + os.pathsep + env['PATH']
    env['RAYON_NUM_THREADS'] = '2'
    start = int(time.time())
    results = []

    def record(row):
        results.append(row)
        print(json.dumps(row), flush=True)
        (out/'results.json').write_text(json.dumps(results, indent=2), encoding='utf8')

    def run(name, cmd, timeout):
        work = out/name
        work.mkdir()
        isolated = dict(env, TEMP=str(work), TMP=str(work), APPDATA=str(work),
                        LOCALAPPDATA=str(work), USERPROFILE=str(work))
        log = work/'output.log'
        with log.open('wb') as f:
            with subprocess.Popen(cmd, cwd=work, env=isolated, stdout=f,
                                  stderr=subprocess.STDOUT) as proc:
                before = time.monotonic()
                try:
                    code = proc.wait(timeout)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    code = None
                after = time.monotonic()
        return dict(name=name, pid=proc.pid, exit=code,
                    seconds=round(after-before, 3),
                    start_offset=round(before-run_start, 3)), log

    def ps(name, script):
        return run(name, ['powershell.exe', '-NoProfile', '-NonInteractive', '-Command',
                          "$ErrorActionPreference='Stop'; "
                          "[Console]::OutputEncoding=[Text.Encoding]::UTF8; " + script], 25)

    def gpu(name, filters, threads, expected):
        row, log = run(name, [exe, *filters, f'--test-threads={threads}', '--nocapture'], 55)
        match = SUMMARY.search(log.read_text('utf8', errors='replace'))
        passed = int(match[1]) if match else 0
        return dict(row, threads=threads, expected=expected, passed=passed,
                    ok=row['exit'] == 0 and passed == expected)

    run_start = time.monotonic()
    record(dict(exe=str(source), sha256=hashlib.sha256(exe.read_bytes()).hexdigest()))
    drivers, _ = ps('drivers', "Get-CimInstance Win32_VideoController | "
                    "Format-List Name,DriverVersion,PNPDeviceID; "
                    '(Get-Item "$env:SystemRoot/System32/vulkan-1.dll").VersionInfo.FileVersion')
    record(drivers)
    listing, log = run('inventory', [exe, *FILTERS, '--list'], 20)
    names = [line.removesuffix(': test') for line in log.read_text('utf8').splitlines()
             if line.endswith(': test')]
    if listing['exit'] != 0 or not all(any(f in n for n in names) for f in FILTERS):
        record(dict(listing, ok=False))
        return 1
    record(dict(listing, tests=len(names)))
    record(gpu('serial', FILTERS, 1, len(names)))
    record(gpu('parallel-standalone', FILTERS, 8, len(names)))
    with ThreadPoolExecutor(max_workers=2) as pool:
        for i in range(1, args.rounds+1):
            suite = pool.submit(gpu, f'pair-{i}-suite', FILTERS, 8, len(names))
            shared = pool.submit(gpu, f'pair-{i}-shared', (SHARED,), 1, 1)
            suite_row, shared_row = suite.result(), shared.result()
            overlap = (min(r['start_offset']+r['seconds'] for r in (suite_row, shared_row))
                       - max(r['start_offset'] for r in (suite_row, shared_row)))
            record(suite_row)
            record(shared_row)
            record(dict(pair=i, overlap_seconds=round(overlap, 3), ok=overlap > 0))
    time.sleep(3)
    events, _ = ps('events', f'$from=[DateTimeOffset]::FromUnixTimeSeconds({start}).LocalDateTime; ' + r"""
try {
    $events=Get-WinEvent -FilterHashtable @{LogName='Application';Id=1000,1001;StartTime=$from}
} catch {
    if ($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound*') { throw }
}
$hits=@($events | Where-Object Message -Match 'aa_core-|animation-agent\.exe|vulkan-1\.dll')
"matches=$($hits.Count)"
$hits | Format-List TimeCreated,Id,RecordId,Message
if ($hits.Count) { exit 1 }
""")
    record(events)
    return int(any(not row.get('ok', True) or row.get('exit', 0) != 0 for row in results))


if __name__ == '__main__':
    raise SystemExit(main())
