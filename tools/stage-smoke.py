"""Run after cargo build --release -p animation-agent. No user projects or cache used."""
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def fixture(path):
    old, new = b'feedback-post', b'feedback-stress'
    ref = b'<object><field><string>id</string><string>' + old + b'</string></field></object>'
    with zipfile.ZipFile(ROOT / 'examples/post-feedback.aaproj') as src, zipfile.ZipFile(path, 'w') as dst:
        for name in src.namelist():
            data = src.read(name)
            if name == 'project.xml':
                if data.count(ref) != 1:
                    raise ValueError('Unexpected scene reference in example')
                data = data.replace(ref, ref + ref.replace(old, new))
            if name == 'scenes/' + hashlib.sha256(old).hexdigest() + '.xml':
                dst.writestr('scenes/' + hashlib.sha256(new).hexdigest() + '.xml', data.replace(old, new))
            dst.writestr(name, data)


def run():
    exe = ROOT / 'target/release/animation-agent.exe'
    with tempfile.TemporaryDirectory(dir=ROOT / 'target') as folder:
        work = Path(folder)
        project = work / 'stress.aaproj'
        fixture(project)
        gpu = work / 'gpu.log'
        env = dict(os.environ, LOCALAPPDATA=folder, APPDATA=folder,
                   ANIMATION_AGENT_SMOKE='stage-stress', ANIMATION_AGENT_GPU_LOG=str(gpu))
        env.pop('ANIMATION_AGENT_CAPTURE', None)
        subprocess.run([exe, 'desktop', project], env=env, cwd=ROOT, check=True, timeout=120)
        report = gpu.read_text(encoding='utf8')
        print(report.strip())
        if 'warm_resize=true' not in report:
            raise RuntimeError('Missing resize during prewarm')
        if not list(work.rglob('*-00000000000001f4.aafb')):
            raise RuntimeError('No cold-cache checkpoint for frame 500')
        print('Stage stress passed: 500-frame checkpoint')


if __name__ == '__main__':
    run()
