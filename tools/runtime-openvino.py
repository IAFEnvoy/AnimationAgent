"""Offline MODNet device validation. No AUTO, remote model lookup or package installation."""
import argparse
import hashlib
import json
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
from time import perf_counter_ns

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
SIZE = 512
DEVICES = ('CPU', 'GPU', 'NPU')


def prepare(image):
    w, h = image.size
    scale = SIZE / max(w, h)
    rw, rh = max(1, round(w * scale)), max(1, round(h * scale))
    x, y = (SIZE - rw) // 2, (SIZE - rh) // 2
    canvas = Image.new('RGB', (SIZE, SIZE), (128, 128, 128))
    canvas.paste(image.convert('RGB').resize((rw, rh), Image.Resampling.BILINEAR), (x, y))
    pixels = np.asarray(canvas, dtype=np.float32) / 127.5 - 1
    return np.ascontiguousarray(pixels.transpose(2, 0, 1)[None]), (x, y, x + rw, y + rh)


def restore(raw, box, image):
    if raw.shape != (1, 1, SIZE, SIZE) or not np.isfinite(raw).all():
        raise ValueError('invalid alpha tensor')
    mask = Image.fromarray(np.rint(raw[0, 0].clip(0, 1) * 255).astype(np.uint8))
    mask = mask.crop(box).resize(image.size, Image.Resampling.BILINEAR)
    alpha = np.asarray(image.getchannel('A'), dtype=np.uint16)
    return ((alpha * np.asarray(mask) + 127) // 255).astype(np.uint8)


def elapsed(start):
    return round((perf_counter_ns() - start) / 1e6, 3)


def placement(target, reported):
    actual = [reported] if isinstance(reported, str) else list(reported)
    if len(actual) != 1 or not (actual[0] == target or (
            actual[0].startswith(target + '.') and actual[0][len(target) + 1:].isdigit())):
        raise ValueError(f'unconfirmed or mixed execution: {actual}')
    return actual


def probe(device, model_path, image_path, folder):
    import openvino as ov
    result = {'requested': device, 'version': ov.__version__, 'status': 'failed'}
    try:
        result['stage'] = 'enumerate'
        core = ov.Core()
        available = core.available_devices
        result['available'] = available
        targets = [d for d in available if d.split('.')[0] == device]
        if not targets:
            result['status'] = 'unavailable'
            return result
        target = targets[0]
        result['target'] = target
        result['name'] = core.get_property(target, 'FULL_DEVICE_NAME')
        if 'NPU_DRIVER_VERSION' in core.get_property(target, 'SUPPORTED_PROPERTIES'):
            result['driver'] = str(core.get_property(target, 'NPU_DRIVER_VERSION'))
        result['stage'] = 'prepare'
        with Image.open(image_path) as source:
            image = source.convert('RGBA')
        tensor, box = prepare(image)
        result.update(shape=list(tensor.shape), crop=box, original=image.size)
        result['stage'] = 'reshape'
        model = core.read_model(str(model_path))
        model.reshape({0: list(tensor.shape)})
        result['stage'] = 'compile'
        config = ({'EXECUTION_MODE_HINT': 'ACCURACY'} if device == 'NPU'
                  else {'INFERENCE_PRECISION_HINT': 'f32'})
        result['config'] = config
        start = perf_counter_ns()
        compiled = core.compile_model(model, target, config)
        result['compileMs'] = elapsed(start)
        result['stage'] = 'infer'
        request = compiled.create_infer_request()
        times = []
        for _ in range(4):
            start = perf_counter_ns()
            raw = request.infer([tensor])[0]
            times.append(elapsed(start))
        result.update(firstMs=times[0], warmMedianMs=statistics.median(times[1:]))
        result['stage'] = 'placement'
        reported = compiled.get_property('EXECUTION_DEVICES')
        result['executionDevices'] = placement(target, reported)
        if 'INFERENCE_PRECISION_HINT' in compiled.get_property('SUPPORTED_PROPERTIES'):
            result['precisionHint'] = str(compiled.get_property('INFERENCE_PRECISION_HINT'))
        result['stage'] = 'restore'
        alpha = restore(raw, box, image)
        if alpha.shape != (image.height, image.width) or alpha.min() == alpha.max():
            raise ValueError('unexpected or constant restored mask')
        Image.fromarray(alpha).save(folder / (device + '.png'))
        result.update(status='executed', stage='complete')
    except Exception as exc:
        result['error'] = str(exc)[:2000]
    return result


def compare(alpha, reference):
    if alpha.shape != reference.shape:
        raise ValueError('restored dimensions differ')
    diff = np.abs(alpha.astype(np.int16) - reference)
    return {'maxAlphaError': int(diff.max()), 'meanAlphaError': round(float(diff.mean()), 5),
            'pixelsOver3': int((diff > 3).sum()), 'status': 'passed' if diff.max() <= 3 else 'mismatch'}


def run(args, folder):
    catalog = json.loads((ROOT / 'crates/app/data/models.json').read_text(encoding='utf8'))
    asset = next(m for m in catalog if m['adapter'] == 'modnet')['files'][0]
    with args.model.open('rb') as stream:
        digest = hashlib.file_digest(stream, 'sha256').hexdigest()
    if digest != asset['sha256']:
        raise ValueError('expected the catalog MODNet ONNX file')
    report = {'modelSha256': digest, 'imageSha256': hashlib.sha256(args.image.read_bytes()).hexdigest(),
              'variant': 'modnet-rgb-f32-letterbox-512', 'results': []}
    reference = None
    for device in dict.fromkeys(['CPU', *args.devices]):
        cmd = [sys.executable, str(Path(__file__).resolve()), '--worker', device,
               '--model', str(args.model), '--image', str(args.image), '--folder', str(folder)]
        try:
            proc = subprocess.run(cmd, capture_output=True, timeout=args.timeout)
            if proc.returncode:
                raise RuntimeError(f'exit {proc.returncode}: {proc.stderr[-1200:].decode(errors="replace")}')
            row = json.loads((folder / (device + '.json')).read_text(encoding='utf8'))
            if row['status'] == 'executed':
                with Image.open(folder / (device + '.png')) as png:
                    alpha = np.array(png)
                if device == 'CPU':
                    reference = alpha
                    row['status'] = 'reference'
                elif reference is None:
                    row['status'] = 'no-reference'
                else:
                    row.update(compare(alpha, reference))
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as exc:
            row = {'requested': device, 'status': 'failed', 'error': str(exc)}
        report['results'].append(row)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--model', required=True, type=Path)
    parser.add_argument('--image', required=True, type=Path)
    parser.add_argument('--devices', nargs='+', choices=DEVICES, default=DEVICES)
    parser.add_argument('--timeout', type=int, default=180)
    parser.add_argument('--worker', choices=DEVICES, help=argparse.SUPPRESS)
    parser.add_argument('--folder', type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.worker:
        result = probe(args.worker, args.model, args.image, args.folder)
        (args.folder / (args.worker + '.json')).write_text(json.dumps(result), encoding='utf8')
        return 0
    with tempfile.TemporaryDirectory() as folder:
        report = run(args, Path(folder))
    print(json.dumps(report, indent=2))
    return int(any(r['status'] not in ('reference', 'passed') for r in report['results']))


if __name__ == '__main__':
    sys.exit(main())
