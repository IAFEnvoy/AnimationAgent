"""Synthetic video: native save, share, relocation, cold reopen and decoder shutdown."""
import argparse
import base64
from contextlib import closing
import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import tempfile
from PIL import Image

spec = importlib.util.spec_from_file_location('ext', Path(__file__).with_name('extensions-smoke.py'))
ext = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ext)


def sample(project):
    env = dict(os.environ, AA_MCP_SELF_TEST='1', LOCALAPPDATA=str(project.parent),
               APPDATA=str(project.parent), PATH=str(project.parent))
    with closing(ext.agent.Stdio('mcp-editor', project, env)) as client:
        rev = ext.agent.data(client.tool('read_scene', {'scene': 's'}))['revision']
        frames = []
        for time in (0, 700, 0):
            result = client.tool('render_scene_frame', dict(scene='s', revision=rev,
                                                           mode='performance', time_ms=time))
            assert not result.get('isError'), str(result)[:250]
            with Image.open(io.BytesIO(base64.b64decode(result['content'][1]['data']))) as im:
                frames.append(im.convert('RGB').tobytes())
        assert frames[0] == frames[2] and frames[0] != frames[1], 'stale or unstable frame'
        return frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--app', type=Path, default=ext.agent.EXE)
    ext.agent.EXE = parser.parse_args().app.resolve()
    fixture = ext.agent.ROOT / 'crates/app/src/engine/media/video-fixtures/alpha.webm'
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        src = root / '原工程'
        src.mkdir()
        doc = ext.project_document()
        (src/'assets').mkdir()
        shutil.copyfile(fixture, src/'assets/video.webm')
        doc['assets']['props'][0].update(type='video', url='assets/video.webm', durationMs=1800, loop=False)
        (src/'video.anime').write_text(json.dumps(doc))
        native = src/'video.aaproj'
        ext.run('pack', src/'video.anime', native)
        expected = sample(native)
        ext.run('share', native, root/'video.aapack')
        src.rename(root/'moved')
        ext.run('extract', root/'video.aapack', root/'恢复')
        restored = root/'恢复/project.aaproj'
        assert sample(restored) == expected, 'relocated video changed'
        ext.run('export', restored, root/'output.mp4', '1', 'cpu')
        assert (root/'output.mp4').stat().st_size > 0
        print('Video save/share/relocate/reopen/seek/export passed')


if __name__ == '__main__':
    main()
