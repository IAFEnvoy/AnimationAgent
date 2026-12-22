"""Build a flat, independently verifiable Windows runtime. No release credentials."""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import urllib.request
import zipfile

WHEELS = {
    'cpu': ('3e/3b/986ca67c274932ba9ac5332fb10de56f643dfd433c74e33f8ae8f847cf24/onnxruntime-1.28.0-cp312-cp312-win_amd64.whl',
            'c35064f9b3c43c81c5d5d282091401d0f1ff22796d93ccade4ea2ece5e137ab8'),
    'directml': ('88/ea/33814eb0ec96775eda4c1d30b0d86e91d7d2cd0d84c66d3915aef0e06fa3/onnxruntime_directml-1.24.4-cp312-cp312-win_amd64.whl',
                 'f2ecb68b7b7b259d2ef3112ae760149f9b5a1e7c0fbb73d539da6250a648a614'),
}
backend = os.environ['BACKEND']
version = os.environ['AA_RUNTIME_VERSION']
platform = os.environ['PLATFORM']
if platform != 'windows-x64' or not re.fullmatch(r'[0-9]+\.[0-9]+\.[0-9]+', version) or len(version) > 40:
    raise ValueError('Invalid platform/version')
wheel, pin = WHEELS[backend]
dml = backend == 'directml'
args = ['--locked', '-p', 'aa_infer'] + (['--features', 'directml'] if dml else [])
# Build the standalone worker without resolving the editor's local-only dependencies.
work = Path('target/runtime-workspace').resolve()
work.mkdir(parents=True, exist_ok=True)
shutil.copytree('crates/infer', work / 'infer', dirs_exist_ok=True)
package = Path('Cargo.toml').read_text(encoding='utf8').split('[workspace.package]', 1)[1].split('\n[', 1)[0]
(work / 'Cargo.toml').write_text('[workspace]\nmembers = ["infer"]\nresolver = "3"\n[workspace.package]' + package, encoding='utf8')
shutil.copy('.github/runtime.lock', work / 'Cargo.lock')
args.extend(['--manifest-path', str(work / 'Cargo.toml'), '--target-dir', str(Path('target').resolve())])
subprocess.run(['cargo', 'test', *args], check=True)
subprocess.run(['cargo', 'build', '--release', *args], check=True)
root = Path('bundle')
root.mkdir()
dist = Path('dist')
dist.mkdir()
exe = root / ('infer-directml.exe' if dml else 'infer.exe')
shutil.copy('target/release/infer.exe', exe)
shutil.copy('LICENSE', root)
if os.environ.get('CARGO_PROFILE_RELEASE_DEBUG') == '1':
    shutil.copy('target/release/infer.pdb', dist / exe.with_suffix('.pdb').name)
raw = urllib.request.urlopen('https://files.pythonhosted.org/packages/' + wheel, timeout=120).read()
if hashlib.sha256(raw).hexdigest() != pin:
    raise ValueError('Wheel hash mismatch')
with zipfile.ZipFile(io.BytesIO(raw)) as z:
    for item in ['LICENSE', 'ThirdPartyNotices.txt', 'capi/onnxruntime.dll'] + (['capi/DirectML.dll', 'capi/onnxruntime_providers_shared.dll'] if dml else []):
        data = z.read('onnxruntime/' + item)
        if not data:
            raise ValueError(item)
        (root / ('ORT-LICENSE' if item == 'LICENSE' else Path(item).name)).write_bytes(data)


def rpc(op):
    request = json.dumps(dict(id=1, protocol=1, op=op)) + '\n'
    result = subprocess.run([str(exe.resolve()), '--rpc'], input=request.encode(), stdout=subprocess.PIPE, timeout=45, check=True)
    reply = json.loads(result.stdout)
    if reply['id'] != 1 or reply['protocol'] != 1:
        raise ValueError(reply)
    return reply


caps = rpc('hello')['result']
if caps['provider'] != backend or caps['version'] != version or caps != rpc('capabilities')['result']:
    raise ValueError(caps)
devices = rpc('devices')
if devices.get('result') != [backend + ':0'] and not (dml and devices.get('error')):
    raise ValueError(devices)
if 'error' not in rpc('invalid'):
    raise ValueError('Missing error response')
manifest = dict(schemaVersion=1, id=backend, version=version, protocol=1, platform=platform,
                executable=exe.name, providers=[backend], formats=['onnx'], adapters=caps['adapters'])
(root / 'runtime.json').write_text(json.dumps(manifest), encoding='utf8')
record = dict(wheel=wheel, sha256=pin, commit=os.environ['GITHUB_SHA'], devices=devices,
              rustc=subprocess.check_output(['rustc', '-Vv']).decode(), args=args,
              lock=hashlib.sha256((work / 'Cargo.lock').read_bytes()).hexdigest())
(root / 'build.json').write_text(json.dumps(record), encoding='utf8')
shutil.copy(root / 'build.json', dist)
sums = {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in root.iterdir()}
(root / 'checksums.json').write_text(json.dumps(sums), encoding='utf8')
archive = Path(shutil.make_archive(str(dist / f'{backend}-{platform}-{version}'), 'zip', root))
sha = hashlib.sha256(archive.read_bytes()).hexdigest()
print(archive.name, sha)
archive.with_suffix('.zip.sha256').write_text(f'{sha}  {archive.name}\n', encoding='ascii')
