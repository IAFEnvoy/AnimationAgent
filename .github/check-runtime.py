"""Offline package regression. Usage: python .github/check-runtime.py CPU.zip DML.zip VITS_DIR MODNET_DIR

Use only locally built archives. Requires Pillow. No application build, user images or network.
"""
import hashlib
import io
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import wave
import zipfile
from PIL import Image, ImageDraw, ImageChops

cpu, dml, vits, modnet = [Path(x).resolve() for x in sys.argv[1:]]
for model in json.loads(Path('crates/app/data/models.json').read_text(encoding='utf8')):
    if model['adapter'] in ('modnet', 'vits-zh'):
        for asset in model['files']:
            path = (modnet if model['adapter'] == 'modnet' else vits) / asset['name']
            assert hashlib.sha256(path.read_bytes()).hexdigest() == asset['sha256'], path


def invoke(exe, payload, legacy=False):
    cmd = [str(exe)] + ([] if legacy else ['--rpc'])
    data = json.dumps(payload if legacy else dict(id=7, protocol=1, **payload)) + '\n'
    env = dict(os.environ, PATH=os.path.join(os.environ['SystemRoot'], 'System32'))
    raw = subprocess.check_output(cmd, input=data.encode(), cwd=exe.parent, env=env, timeout=120)
    if legacy:
        return raw
    reply = json.loads(raw)
    assert reply['id'] == 7 and reply['protocol'] == 1 and ('result' in reply) != ('error' in reply)
    print(exe.name, payload['op'], reply, flush=True)
    return reply


with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    src = root / 'synthetic.png'
    pic = Image.new('RGB', (384, 512), '#468bbc')
    draw = ImageDraw.Draw(pic)
    draw.ellipse((50, 250, 335, 650), fill='#9e3377')
    draw.ellipse((96, 55, 288, 272), fill='#e9be92')
    for x in (146, 230):
        draw.ellipse((x, 142, x+14, 156), fill='black')
    draw.arc((154, 178, 234, 220), 0, 180, fill='brown', width=5)
    pic.save(src)
    masks = []
    for archive, provider in [(cpu, 'cpu'), (dml, 'directml')]:
        pin = archive.with_suffix('.zip.sha256').read_text().split()[0]
        assert hashlib.sha256(archive.read_bytes()).hexdigest() == pin
        folder = root / provider
        with zipfile.ZipFile(archive) as z:
            assert all(Path(n).name == n and not n.endswith('.onnx') for n in z.namelist())
            z.extractall(folder)
        checks = json.loads((folder / 'checksums.json').read_bytes())
        assert {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.iterdir() if p.name != 'checksums.json'} == checks
        manifest = json.loads((folder / 'runtime.json').read_bytes())
        exe = folder / manifest['executable']
        assert invoke(exe, dict(op='hello'))['result']['provider'] == provider
        assert invoke(exe, dict(op='devices'))['result'] == [provider + ':0']
        speech = dict(adapter='vits-zh', path=str(vits), lines=[dict(text='大家好。', voiceType=0), dict(text='测试配音。', voiceType=1)])
        if provider == 'cpu':
            raw = invoke(exe, speech, True)
            for _ in speech['lines']:
                n, = struct.unpack('<I', raw[:4])
                with wave.open(io.BytesIO(raw[4:4+n])) as wav:
                    assert wav.getnframes() > wav.getframerate() // 10
                    print('VITS', wav.getframerate(), wav.getnframes())
                raw = raw[4+n:]
            assert not raw
        else:
            assert 'error' in invoke(exe, dict(op='run', **speech))
        out = root / (provider + '.png')
        req = dict(op='benchmark', adapter='modnet', path=str(modnet), image=str(src), output=str(out), profileDir=str(root))
        reply = invoke(exe, req)
        if provider == 'directml' and 'error' in reply:
            reply = invoke(exe, dict(req, allowPartial=True))
        assert reply['result']['execution'] in (['cpu'] if provider == 'cpu' else ['directml', 'partial'])
        with Image.open(out) as img:
            assert img.size == pic.size and img.mode == 'RGBA'
            masks.append(img.getchannel('A'))
            print('alpha range', masks[-1].getextrema())
        proc = subprocess.Popen([str(exe), '--rpc'], stdin=subprocess.PIPE, cwd=folder)
        proc.kill()
        proc.wait(timeout=5)
        assert 'error' in invoke(exe, dict(op='invalid'))
    diff = ImageChops.difference(*masks)
    print('alpha max delta', diff.getextrema()[1], 'mean', sum(i*n for i,n in enumerate(diff.histogram())) / (pic.width * pic.height))
    assert diff.getextrema()[1] <= 3
