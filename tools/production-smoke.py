"""Offline two-episode production regression. See docs/production-smoke.md."""
import argparse
import array
import copy
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import wave
import zipfile

from PIL import Image, ImageChops, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
CAST = ('芽芽', '砾砾')
COLORS = (((32, 198, 118), (255, 148, 45)), ((67, 143, 243), (203, 88, 210)))
LINES = (('雾里有盏灯。', '是种子在发光！'), ('听，雨停了。', '把光种进云里吧！'))
CAMERA = dict(x=3360, y=1400, width=1456, height=819, zoom=1)


def check(ok, detail):
    if not ok:
        raise AssertionError(detail)


def write(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding='utf8')


def layer(key, kind, x=0, y=0, **fields):
    return dict(id=key, type=kind, name=key, x=x, y=y, visible=True, spawned=True,
                alpha=1, scaleX=1, scaleY=1, **fields)


def template(p, library):
    p['meta'].update(name='云圃信号', fps=25, resolution=dict(w=320, h=180),
                     aaSubtitles=dict(anchor='bc', margin=4, fontSize=88, color='#ffffff',
                                      keywords='种子、种进', keywordColor='#ff00ff',
                                      keywordSizePct=125, keywordAnimation='bounce'))
    props = p['assets']['props']
    for i, name in enumerate(CAST):
        models = []
        for stage, label in enumerate(('雾中', '雨后')):
            key = f'bud-{i}-{stage}'
            image = Image.new('RGBA', (96, 96))
            draw = ImageDraw.Draw(image)
            if i == 0:
                draw.ellipse((38, 0, 65, 21), fill='#70df43')
                draw.ellipse((2, 14, 93, 95), fill=COLORS[stage][i])
            else:
                draw.polygon([(0, 70), (17, 16), (73, 7), (95, 65), (80, 95), (13, 95)],
                             fill=COLORS[stage][i])
            for x in (30, 66):
                draw.ellipse((x-4, 36, x+4, 48), fill='#152134')
            draw.line((40, 64, 56, 64), fill='#152134', width=2)
            image.save(library / (key + '.png'))
            props.append(dict(id=key, type='image', name=name+label, url='库/'+key+'.png'))
            layers = [layer('root', 'composite', childIds=['body', 'mouth'], renderChain=['body', 'mouth']),
                      layer('body', 'prop', parentId='root', refId=key, width=384, height=384),
                      layer('mouth', 'prop', y=64, parentId='root', refId='lip', width=96, height=64)]
            p['compositeCharacters'].append(dict(id=key, name=name+label, rootCompositeId='root', objects=layers))
            models.append(dict(id=key, name=label, characterId=key,
                               aaMouths={'mouth': dict(mode='layer', pose='open')}))
        p['actors'].append(dict(id=f'a{i}', name=name, models=models))
    lip = Image.new('RGBA', (24, 16))
    ImageDraw.Draw(lip).ellipse((0, 0, 23, 15), fill='#290e27')
    lip.save(library / 'lip.png')
    props.append(dict(id='lip', name='张口', type='image', url='库/lip.png'))
    roots = [layer(f'cast{i}', 'composite', 2996+728*i, 1309, childIds=[], renderChain=[],
                   extraInfo=dict(kind='actor_cast', actorId=f'a{i}')) for i in range(2)]
    p['sceneTemplates'] = [dict(id='cloud', name='云端苗圃', camera=CAMERA, objects=roots,
                                renderChain=['cast0', 'cast1'])]
    return p


def voice(path, hz, app):
    pcm = array.array('h', (int(11000*math.sin(math.tau*hz*n/48000)) if 9600 <= n < 38400 else 0
                            for n in range(48000)))
    with wave.open(str(path), 'wb') as f:
        f.setparams((1, 2, 48000, 0, 'NONE', 'NONE'))
        f.writeframes(pcm.tobytes())
    timing = json.loads(app('audio-info', path))
    spans = [(s['startMs'], s['endMs']) for s in timing['animationSpeechSegments']]
    check(spans == [(200, 800)] and timing['audioDurationMs'] == 1000, timing)
    # Keep sidecars portable; one line deliberately exercises analysis on reopen.
    timing['audioPath'] = '库/'+path.name
    if path.stem != 'line-0-0':
        write(path.with_suffix('.timing.json'), timing)
    start, end = spans[0]
    return dict(duration=1000, audioPath='库/'+path.name,
                aaLipKeys=[[0, 'rest'], [start, 'open'], [end, 'rest']])


def produce(p, library, app, ff):
    p['episodes'] = []
    ff('-f', 'lavfi', '-i', 'color=red:s=160x90:r=25:d=0.4[r];color=blue:s=160x90:r=25:d=0.4[b];[r][b]concat=n=2:v=1:a=0',
       '-f', 'lavfi', '-i', 'sine=frequency=1200:sample_rate=48000:duration=0.8',
       '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', library/'signal.mp4')
    p['assets']['props'].append(dict(id='signal', type='video', name='云灯', url='库/signal.mp4', durationMs=800))
    for ep in range(2):
        setup = copy.deepcopy(p['sceneTemplates'][0])
        del setup['id'], setup['name']
        lines = []
        for j in range(2):
            who = j ^ ep
            key = f'line-{ep}-{j}'
            cfg = voice(library/(key+'.wav'), 400+ep*400+who*200, app)
            lines.append(dict(id=key, type='dialogue', actorId=f'a{who}', instanceId=f'cast{who}',
                              text=LINES[ep][j], actions=[], ttsConfig=cfg))
        if ep == 1:
            lines.append(dict(id='ending', type='narration', actions=[], text='云里亮起了春天。',
                              ttsConfig=voice(library/'ending.wav', 1400, app)))
        scene = dict(id=f'talk{ep}', type='scene_container', title='云圃', setup=setup, script=lines)
        clip = dict(sourceInMs=0, sourceOutMs=800, playbackRate=1, endMode='hide', audioEnabled=ep == 0)
        obj = layer('lamp', 'prop', 3360, 1400, width=1456, height=819, refId='signal', videoClip=clip)
        insert = dict(id=f'lamp{ep}', type='scene_container', title='信号', aaVideoInsert=True,
                      setup=dict(camera=CAMERA, objects=[obj], renderChain=['lamp']), script=[])
        p['episodes'].append(dict(id=f'ep{ep}', episodeNumber=ep+1, name=('寻灯', '播光')[ep],
                                  scenes=[scene, insert], bgmTracks=[]))


def call(app, project, name, **args):
    messages = [dict(jsonrpc='2.0', id=1, method='initialize', params=dict(protocolVersion='2025-06-18',
                capabilities={}, clientInfo=dict(name='production', version='1'))),
                dict(jsonrpc='2.0', method='notifications/initialized', params={}),
                dict(jsonrpc='2.0', id=2, method='tools/call', params=dict(name=name, arguments=args))]
    out = app('mcp-editor', project, stdin=''.join(json.dumps(m)+'\n' for m in messages))
    reply = json.loads(out.splitlines()[-1])
    check('result' in reply and not reply['result'].get('isError'), reply)
    return json.loads(reply['result']['content'][0]['text'])


def production_batch(app, project):
    before = project.read_bytes()
    page = call(app, project, 'diagnose_project', limit=2)
    revision = page['project_revision']
    rest = call(app, project, 'diagnose_project', offset=page['next_offset'], project_revision=revision)
    rows = [r for r in page['scenes'] + rest['scenes'] if r['scene'].startswith('talk')]
    check(len(rows) == 2 and rest['next_offset'] is None, (page, rest))
    plans = []
    for row in rows:
        ref = dict(scene=row['scene'], revision=row['revision'])
        timeline = call(app, project, 'diagnose_timeline', **ref)
        check(timeline['duration_ms'] > 0, timeline)
        tasks = call(app, project, 'list_production_tasks', **ref)
        check(tasks['project_checks'], tasks)
        frames = call(app, project, 'render_self_check', **ref, mode='performance', times_ms=[0, 320])
        check(frames['rendered'] and len(frames['samples']) == 2, frames)
        plans.append(dict(**ref, scope=dict(title=True), steps=[dict(kind='commands',
                     commands=[dict(op='title', text='云圃 · '+row['scene'])])]))
    params = dict(project_revision=revision, plans=plans)
    preview = call(app, project, 'preview_project_batch', **params)
    check(not preview['committed'] and before == project.read_bytes(), 'preflight wrote the project')
    result = call(app, project, 'apply_project_batch', **params, preview_id=preview['preview_id'])
    check(result['committed'] and result['project_revision'] != revision, result)
    for plan in plans:
        scene = call(app, project, 'read_scene', scene=plan['scene'])['scene']
        check(scene['title'] == '云圃 · '+plan['scene'], scene['title'])
    print('PASS: read-only preflight, timeline, checklist, rendered samples and two-episode MCP transaction')


def cast(app, project, inspect_only=False):
    for ep in range(2):
        for i in range(2):
            args = dict(scene=f'talk{ep}', actor=f'a{i}')
            state = call(app, project, 'inspect_character_model', **args)
            for stage in ([] if inspect_only else range(ep+1)):
                state = call(app, project, 'apply_character_model', **args, op='cast', model=f'bud-{i}-{stage}',
                             revision=state['revision'], scene_revision=state['scene_revision'])
                check(state['cast']['object'] == f'cast{i}', state)
            check(state['cast']['model'] == f'bud-{i}-{ep}' and state['cast']['visible']
                  and state['cast']['object'] == f'cast{i}', state)
        script = call(app, project, 'read_scene', scene=f'talk{ep}')['scene']['script']
        check(len(script) == 2+ep, script)
        for j, text in enumerate(LINES[ep]):
            check(script[j]['text'] == text and script[j]['instanceId'] == f'cast{j^ep}'
                  and script[j]['actorId'] == f'a{j^ep}', script[j])


def verify(path, ep, ff):
    raw = ff('-i', path, '-an', '-pix_fmt', 'rgb24', '-f', 'rawvideo', '-')
    size = 320*180*3
    insert = 50 + 25*ep
    check(len(raw) == (insert+20)*size, (path, 'frames', len(raw)/size))
    def frame(n):
        return Image.frombytes('RGB', (320, 180), raw[n*size:(n+1)*size])
    def color(n, x, y, expected):
        actual = frame(n).getpixel((x, y))
        check(max(abs(a-b) for a, b in zip(actual, expected)) < 40, (ep, n, x, y, actual, expected))
    for n in (0, 9, 10, 19):
        color(insert+n, 160, 90, (255, 0, 0) if n < 10 else (0, 0, 255))
    for j in range(2):
        for i, x in enumerate((80, 240)):
            color(j*25+12, x, 65, COLORS[ep][i])
            for k in (4, 5, 19, 20):
                opened = i == (j ^ ep) and 5 <= k < 20
                color(j*25+k, x, 87, (41, 14, 39) if opened else COLORS[ep][i])
    def caption(n):
        return frame(n).crop((0, 120, 320, 180)).convert('L').point(lambda v: 255 if v > 210 else 0)
    for n in range(0, insert, 25):
        for k in (4, 5, 19, 20):
            ink = caption(n+k).histogram()[255]
            check(ink > 50 if k in (5, 19) else ink == 0, ('subtitle timing', ep, n+k, ink))
    def accented(n):
        pixels = frame(n).crop((90, 120, 230, 180))
        return sum(r > 150 and b > 150 and g < 90 for r, g, b in (pixels.get_flattened_data() if hasattr(pixels, "get_flattened_data") else pixels.getdata()))
    check(accented(12) == 0 and accented(37) > 8, ('keyword color', ep, accented(12), accented(37)))
    masks = [caption(n) for n in (5, 19, 30, 44, insert)]
    counts = [m.histogram()[255] for m in masks]
    check(min(counts[:4]) > 50 and counts[4] == 0, ('subtitles', counts))
    check(ImageChops.difference(masks[1], masks[2]).histogram()[255] > 80, 'subtitle did not change')
    audio = array.array('f', ff('-i', path, '-vn', '-ac', '1', '-ar', '48000', '-f', 'f32le', '-'))
    def tone(ms, hz):
        block = audio[ms*48:(ms+100)*48]
        check(len(block) == 4800, ('audio truncated', ms))
        rms = math.sqrt(sum(v*v for v in block)/len(block))
        measured = 10*sum(a <= 0 < b for a, b in zip(block, block[1:]))
        check((rms < .003 if not hz else rms > .03 and abs(measured-hz) <= 20), (ep, ms, hz, rms, measured))
    for j in range(2):
        for ms in (50, 250, 650, 850):
            tone(j*1000+ms, 400+ep*400+(j^ep)*200 if 200 < ms < 800 else 0)
    if ep:
        for ms in (50, 250, 650, 850):
            tone(2000+ms, 1400 if 200 < ms < 800 else 0)
        for x in (80, 240):
            color(62, x, 87, COLORS[ep][x//160])
    for ms in (100, 600):
        tone(insert*40+ms, 0 if ep else 1200)
    print(f'EP{ep+1}: {insert+20} frames; mouths, costumes, subtitle pixels {counts}, voice and insert OK')


def run(root, args):
    runtime = root/'runtime'
    runtime.mkdir()
    for name in ('animation-agent.exe', 'aa_audio.dll', 'aa_import.dll', 'aa_project.dll', 'aa_typography.dll', 'aa_agent.dll'):
        shutil.copy2(args.release/name, runtime/name)
    (runtime/'tools').mkdir()
    shutil.copy2(args.encoder, runtime/'tools/ffmpeg.exe')
    def ff(*cmd):
        return subprocess.check_output([args.ffmpeg, '-nostdin', '-v', 'error', *cmd], timeout=60)
    def isolated(folder):
        folder.mkdir()
        env = dict(os.environ, PATH='', LOCALAPPDATA=str(folder), APPDATA=str(folder), USERPROFILE=str(folder),
                   TEMP=str(folder), TMP=str(folder), AA_MCP_SELF_TEST='1')
        def app(*cmd, stdin=None):
            return subprocess.check_output([runtime/'animation-agent.exe', *cmd], input=stdin, text=True,
                                           encoding='utf8', env=env, cwd=folder, timeout=90)
        return app
    src = root/'制作'
    app = isolated(src)
    library = src/'库'
    library.mkdir()
    base = src/'模板.anime'
    app('new', base)
    write(base, template(json.loads(base.read_text(encoding='utf8')), library))
    app('pack', base, src/'模板.aaproj')
    p = json.loads(base.read_text(encoding='utf8'))
    produce(p, library, app, ff)
    source = src/'云圃.anime'
    write(source, p)
    project = src/'云圃.aaproj'
    (library/'private.txt').write_text('UNREFERENCED-CANARY', encoding='ascii')
    app('pack', source, project)
    cast(app, project)
    production_batch(app, project)
    pack = root/'云圃.aapack'
    app('share', project, pack)
    with zipfile.ZipFile(pack) as archive:
        hashes = {hashlib.sha256(archive.read(n)).digest() for n in archive.namelist()}
        for media in library.iterdir():
            check((hashlib.sha256(media.read_bytes()).digest() in hashes) == (media.suffix != '.txt'), media)
    src.rename(root/'已移走')
    check(not src.exists(), 'source still accessible')
    clean = root/'接收'
    reopen = isolated(clean)
    dest = clean/'独立工程'
    reopen('extract', pack, dest)
    restored = dest/'project.aaproj'
    cast(reopen, restored, True)
    for ep in range(2):
        output = clean/f'episode-{ep+1}.mp4'
        reopen('export', restored, output, str(ep+1), 'cpu')
        verify(output, ep, ff)
    print('PASS: standalone package, source moved, fresh profile')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--release', type=Path, default=ROOT/'target/release')
    parser.add_argument('--encoder', type=Path, default=ROOT/'packaging/windows/ffmpeg/ffmpeg.exe')
    parser.add_argument('--ffmpeg', default='ffmpeg')
    parser.add_argument('--out', type=Path, help='retain artifacts in a new directory')
    options = parser.parse_args()
    if options.out:
        options.out.mkdir(parents=True)
        print('Artifacts:', options.out.resolve())
        run(options.out.resolve(), options)
    else:
        with tempfile.TemporaryDirectory() as tmp:
            run(Path(tmp), options)
