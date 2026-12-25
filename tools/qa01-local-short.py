"""Render a private QA01 short using selected images from a local Aigei sample ZIP."""
import argparse
import array
import copy
import hashlib
import io
import json
import math
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
import wave
import zipfile

from PIL import Image, ImageChops, ImageDraw


ROOT = Path(__file__).resolve().parents[1]
SMOKE = runpy.run_path(str(ROOT/'tools/production-smoke.py'))
CAMERA = SMOKE['CAMERA']
check, write, layer, call, voice = (SMOKE[k] for k in ('check', 'write', 'layer', 'call', 'voice'))
MEMBERS = {
    'face-left': 'a34.png', 'face-right': 'a19.png', 'face-alt': 'a69.png',
    'mouth-open': 'a67.png', 'prop': 'TIM截图20200307143612.png',
}


def stage_parts(source, library):
    manifest = {}
    with zipfile.ZipFile(source) as archive:
        for key, basename in MEMBERS.items():
            matches = []
            for member in archive.infolist():
                name = member.filename
                if not member.flag_bits & 2048:
                    name = name.encode('cp437').decode('gbk', errors='replace')
                if name.rsplit('/', 1)[-1] == basename:
                    matches.append(member)
            check(len(matches) == 1 and matches[0].file_size < 10_000_000, basename)
            raw = archive.read(matches[0])
            with Image.open(io.BytesIO(raw)) as image:
                rgba = image.convert('RGBA')
            rgba = rgba.crop(rgba.getbbox())
            if key == 'mouth-open':
                w, h = rgba.size
                rgba = rgba.crop((w//8, h*3//5, w*7//8, h))
            elif key.startswith('face-'):
                rgba = rgba.crop((0, 0, rgba.width, rgba.height*3//4))
            rgba.thumbnail((180, 180), Image.Resampling.LANCZOS)
            rgba.save(library/f'{key}.png')
            manifest[key] = dict(member=basename, sha256=hashlib.sha256(raw).hexdigest())
    return manifest


def prepare(app, work, library):
    source = work/'short.anime'
    app('new', source)
    p = SMOKE['template'](json.loads(source.read_text('utf8')), library)
    p['meta']['name'] = 'QA01 local short'
    p['meta']['aaSubtitles']['fontSize'] = 70
    for index, color in enumerate(('#20c676', '#ff942d')):
        torso = Image.new('RGBA', (96, 96))
        draw = ImageDraw.Draw(torso)
        if index == 0:
            draw.ellipse((2, 7, 94, 94), fill=color)
        else:
            draw.polygon([(0, 70), (17, 16), (73, 7), (95, 65), (80, 94), (13, 94)], fill=color)
        for variant in range(2):
            torso.save(library/f'bud-{index}-{variant}.png')
    props = p['assets']['props']
    for key in MEMBERS:
        props.append(dict(id=key, type='image', name=key, url=f'库/{key}.png'))
    for model in p['compositeCharacters']:
        key = model['id']
        index, variant = map(int, key.split('-')[1:])
        root, body, mouth = model['objects']
        # Keep the torso, imported face and imported mouth as separate child layers.
        face = 'face-alt' if index == 0 and variant else ('face-left', 'face-right')[index]
        face_id = 'alternate-face' if index == 0 and variant else 'face'
        face_layer = layer(face_id, 'prop', y=-70, parentId='root', refId=face,
                           width=220, height=135)
        mouth.update(refId='mouth-open', y=40)
        root['childIds'] = root['renderChain'] = [body['id'], face_id, mouth['id']]
        if key == 'bud-0-0':
            root['animations'] = {'nod': dict(name='nod', duration=400, tracks=[
                dict(trackType='transform', targetObjectId=face_id, duration=400,
                     keyframes=[dict(time=0, rotation=0), dict(time=.5, rotation=12),
                                dict(time=1, rotation=0)])
            ])}
        model['objects'] = [root, body, face_layer, mouth]

    setup = copy.deepcopy(p.pop('sceneTemplates')[0])
    del setup['id'], setup['name']
    setup['objects'][:0] = [
        layer('backdrop', 'prop', 3360, 1400, width=1456, height=819, color='#23374e'),
        layer('wand', 'prop', 3360, 1350, width=140, height=280, refId='prop'),
        layer('ping', 'audio', refId='ping'),
    ]
    setup['renderChain'][:0] = ['backdrop', 'wand']
    lines = []
    for i, (caption, frequency) in enumerate((('看，星星亮了。', 440), ('把它举高一点。', 660))):
        track = voice(library/f'line-{i}.wav', frequency, app)
        lines.append(dict(id=f'line-{i}', type='dialogue', actorId=f'a{i}',
                          instanceId=f'cast{i}', text=caption, ttsConfig=track, actions=[]))
    move = dict(id='move-wand', type='set_transform', target='wand', slotIndex=0,
                params=dict(x=3495))
    with wave.open(str(library/'ping.wav'), 'wb') as wav:
        wav.setparams((1, 2, 48000, 0, 'NONE', 'NONE'))
        wave_data = array.array('h', (int(10000*(1-n/8640)*math.sin(math.tau*880*n/48000))
                                     for n in range(8640)))
        wav.writeframes(wave_data.tobytes())
    p['assets']['sounds'].append(dict(id='ping', type='audio', name='ping', url='库/ping.wav'))
    sound = dict(id='play-ping', type='set_audio', target='ping', slotIndex=0,
                 params=dict(action='play'))
    lines.append(dict(id='move', type='action', duration=400, actions=[move, sound]))
    scene = dict(id='short', title='星灯', type='scene_container', setup=setup, script=lines)
    p['episodes'] = [dict(id='episode', episodeNumber=1, name='星灯', scenes=[scene], bgmTracks=[])]
    write(source, p)
    project = work/'short.aaproj'
    app('pack', source, project)
    for i in range(2):
        ref = dict(scene='short', actor=f'a{i}')
        state = call(app, project, 'inspect_character_model', **ref)
        result = call(app, project, 'apply_character_model', **ref, op='cast', model=f'bud-{i}-0',
                      revision=state['revision'], scene_revision=state['scene_revision'])
        check(result['cast']['object'] == f'cast{i}', result)
    return project


def render_and_verify(app, ffmpeg, project, name):
    output = project.parent/f'{name}.mp4'
    app('export', project, output, '1', 'cpu')

    def decode(*cmd):
        return subprocess.check_output([ffmpeg, '-nostdin', '-v', 'error', '-i', output,
                                        *cmd, '-'], timeout=25)

    raw = decode('-an', '-pix_fmt', 'rgb24', '-f', 'rawvideo')
    size = 320*180*3
    check(len(raw) == 60*size, ('frames', len(raw)/size))

    def frame(n):
        return Image.frombytes('RGB', (320, 180), raw[n*size:(n+1)*size])

    def diff(a, b, region):
        delta = ImageChops.difference(a.crop(region), b.crop(region)).convert('L')
        return sum(delta.histogram()[30:])

    for i, x in enumerate((80, 240)):
        box = (x-10, 73, x+11, 88)
        offset = i*25
        for before, after in ((4, 5), (19, 20)):
            check(diff(frame(offset+before), frame(offset+after), box) > 12,
                  (name, 'active mouth', i, before))
            other = 320-x
            check(diff(frame(offset+before), frame(offset+after),
                       (other-10, 73, other+11, 88)) < 5, (name, 'inactive mouth', i, before))
    check(diff(frame(45), frame(55), (143, 50, 198, 107)) > 80, (name, 'prop movement'))
    for offset in (0, 25):
        for n in (4, 5, 19, 20):
            ink = sum(frame(offset+n).crop((0, 120, 320, 180)).convert('L').histogram()[215:])
            check(ink > 35 if n in (5, 19) else ink == 0, (name, 'subtitle timing', offset+n, ink))
    audio = array.array('f', decode('-vn', '-ac', '1', '-ar', '48000', '-f', 'f32le'))
    for start, hz in ((50, 0), (300, 440), (1050, 0), (1300, 660), (2020, 880), (2250, 0)):
        block = audio[start*48:(start+100)*48]
        check(len(block) == 4800, (name, 'audio length', start))
        peak = max(map(abs, block))
        measured = 10*sum(a <= 0 < b for a, b in zip(block, block[1:]))
        check(peak < .01 if hz == 0 else peak > .1 and abs(measured-hz) <= 20,
              (name, 'audio timing', start, peak, measured))
    frames = [frame(n) for n in (0, 12, 37, 55)]
    for index, image in zip((0, 12, 37, 55), frames):
        image.save(project.parent/f'{name}-{index:02}.png')
    print(f'PASS {name}: 60 frames, both mouths, prop motion, subtitles and audio timing', flush=True)
    return frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--parts-zip', type=Path, required=True)
    parser.add_argument('--release', type=Path, default=ROOT/'target/release')
    parser.add_argument('--encoder', type=Path, default=ROOT/'packaging/windows/ffmpeg/ffmpeg.exe')
    parser.add_argument('--ffmpeg', default='ffmpeg')
    args = parser.parse_args()
    ffmpeg = shutil.which(args.ffmpeg)
    if not ffmpeg or not args.parts_zip.is_file():
        parser.error('local parts ZIP and FFmpeg are required')
    out = Path(tempfile.mkdtemp(prefix='qa01-short-', dir=ROOT/'target'))
    print(out, flush=True)
    runtime = out/'runtime'
    runtime.mkdir()
    for name in ('animation-agent.exe', 'aa_audio.dll', 'aa_import.dll', 'aa_project.dll',
                 'aa_typography.dll', 'aa_agent.dll'):
        shutil.copy2(args.release/name, runtime/name)
    (runtime/'tools').mkdir()
    shutil.copy2(args.encoder, runtime/'tools/ffmpeg.exe')
    profile = out/'profile'
    profile.mkdir()
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith('AA_')}
    env.update(PATH='', TEMP=str(profile), TMP=str(profile), LOCALAPPDATA=str(profile),
               APPDATA=str(profile), USERPROFILE=str(profile), RAYON_NUM_THREADS='2')

    def app(*cmd, stdin=None):
        with (out/'cli-stderr.log').open('a', encoding='utf8') as log:
            return subprocess.check_output([runtime/'animation-agent.exe', *cmd], input=stdin,
                                           text=True, encoding='utf8', stderr=log, env=env,
                                           cwd=out, timeout=30)

    library = out/'库'
    library.mkdir()
    assets = stage_parts(args.parts_zip, library)
    write(out/'inputs.json', dict(parts=assets, release_sha256=hashlib.sha256(
          (runtime/'animation-agent.exe').read_bytes()).hexdigest()))
    project = prepare(app, out, library)
    before = render_and_verify(app, ffmpeg, project, 'manual')
    scene = call(app, project, 'read_scene', scene='short')
    action = dict(id='raise-wand', type='set_transform', target='wand', slotIndex=0,
                  params=dict(y=1110))
    params = dict(scene='short', revision=scene['revision'],
                  commands=[dict(op='action', block='move', action=action)])
    original = project.read_bytes()
    preview = call(app, project, 'preview_commands', **params)
    check(preview['changes'] and project.read_bytes() == original, preview)
    call(app, project, 'apply_commands', **params)
    edited = call(app, project, 'read_scene', scene='short')['scene']['script']
    check(any(a['id'] == action['id'] for a in edited[-1]['actions']), edited)
    planned = render_and_verify(app, ffmpeg, project, 'mcp')
    raised = planned[-1].crop((172, 1, 209, 44))
    old = before[-1].crop((172, 1, 209, 44))
    check(sum(ImageChops.difference(raised, old).convert('L').histogram()[40:]) > 80,
          'MCP action did not raise the wand')

    # A deterministic loopback provider drives the actual Agent DLL, never a user account.
    agent = runpy.run_path(str(ROOT/'tools/agent-acceptance.py'))
    service, state = agent['mock']()
    try:
        agent['configure'](profile, dict(base=f'http://127.0.0.1:{service.server_port}', model='local-mock'))
        app('agent', project, json.dumps([dict(scene='short',task='qa01-camera')]))
        check(not state['errors'],state)
    finally:
        service.shutdown()
        service.server_close()
    moved=call(app,project,'read_scene',scene='short')['scene']['script']
    check(any(a['id']=='qa-pan' for a in moved[-1]['actions']), moved)
    with_pan=render_and_verify(app,ffmpeg,project,'agent')
    check(ImageChops.difference(planned[-1],with_pan[-1]).getbbox(), 'camera did not move')
    planned=with_pan
    ref = dict(scene='short', actor='a0', model='bud-0-1')
    state = call(app, project, 'read_scene', scene='short')['scene']
    head = next(o['id'] for o in state['setup']['objects'] if o.get('refId') == 'face-left')
    params = dict(**ref, part_map={head: 'alternate-face'})
    original = project.read_bytes()
    preview = call(app, project, 'inspect_character_model', **params)
    mapping = preview['mapping']
    check(any(p['source'] == head and p['target'] == 'alternate-face' for p in mapping['parts'])
          and mapping['copied'] == 1 and project.read_bytes() == original, preview)
    applied = call(app, project, 'apply_character_model', **params, op='cast',
                   revision=preview['revision'], scene_revision=preview['scene_revision'])
    write(out/'rebind.json', applied)
    check(applied['cast']['object'] == 'cast0' and applied['cast']['model'] == 'bud-0-1', applied)
    scene = call(app, project, 'read_scene', scene='short')['scene']
    check(scene['script'] == moved, 'model switch changed dialogue or actions')
    objects = scene['setup']['objects']
    new_face = next(o for o in objects if o.get('aaTemplateLayer') == 'alternate-face')
    new_model = next(o for o in objects if o['id'] == new_face['parentId'])
    inherited = next(a for a in new_model['animations'].values() if a['name'] == 'nod')
    check(inherited['tracks'][0]['targetObjectId'] == new_face['id'], inherited)
    rebound = render_and_verify(app, ffmpeg, project, 'rebound')
    left, right = (55, 28, 106, 67), (216, 28, 265, 67)
    delta = ImageChops.difference(planned[0].crop(left), rebound[0].crop(left)).convert('L')
    check(sum(delta.histogram()[30:]) > 40,
          'alternate face changed no pixels')
    delta = ImageChops.difference(planned[0].crop(right), rebound[0].crop(right)).convert('L')
    check(sum(delta.histogram()[30:]) < 10, 'alternate face leaked to the other actor')
    print('PASS read-only MCP preview, action application and explicit part remap', flush=True)


if __name__ == '__main__':
    main()
