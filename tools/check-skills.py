"""python tools/check-skills.py [--payload DIR] [--release target/release]

Static packaging gate uses stdlib only. --release additionally needs Python mcp.
"""
import argparse
import asyncio
import json
import re
import shutil
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def read(path):
    return path.read_text(encoding='utf-8').strip()


def check(root):
    def document(name):
        folder = root / 'skills' / name
        body = read(folder / 'SKILL.md')
        require(re.match(r'---\nname: ' + name + r'\ndescription: \S[^\n]*\n---\n', body), name)
        return body

    mcp_doc = document('animationagent-mcp')
    body = document('animationagent-effects')
    folder = root / 'skills/animationagent-effects'
    templates = folder / 'templates'
    ids = set()
    for api, (name, kind) in enumerate([('gray_mix', 'pixel'), ('bend', 'mesh'), ('invert_mix', 'graph')], 1):
        files = []
        for ext in ('xml', 'wgsl'):
            path = templates / name / ('effect.' + ext)
            require(path.relative_to(folder).as_posix() in body, f'unlinked: {path}')
            files.append(read(path))
            if api == 1:
                require(f'```{ext}\n{files[-1]}\n```' in body, f'example drift: {path}')
        xml, shader = files
        effect = ET.fromstring(xml)
        require(effect.tag == 'effect' and effect.get('api') == '1' and effect.get('profile','basic') == ('basic','extended','graph')[api-1] and effect.get('kind') == kind, name)
        ident = effect.attrib['id']
        require(ident and ident not in ids and effect.get('version'), name)
        ids.add(ident)
        entry = 'aa_deform' if api == 2 else 'aa_effect'
        require(f'fn {entry}(' in shader, name)
        slots = set()
        for param in effect.findall('param'):
            slot = int(param.attrib['slot'])
            low, default, high = (float(param.attrib[k]) for k in ('min', 'default', 'max'))
            require(slot >= 0 and slot not in slots and low <= default <= high, name)
            slots.add(slot)
        if api == 3:
            nodes = {'source': set()}
            passes = effect.findall('pass')
            require(1 <= len(passes) <= 64, name)
            for node in passes:
                key = node.attrib['id']
                inputs = set(node.attrib['inputs'].split(','))
                require(key not in nodes and inputs <= nodes.keys(), f'{name}: {key}')
                nodes[key] = inputs.union(*(nodes[i] for i in inputs))
            require(nodes[key] == nodes.keys() - {key}, f'{name}: disconnected pass')
    examples = [json.loads(x) for x in re.findall(r'```json\n(.*?)\n```', mcp_doc, re.S)]
    batches = [ex for ex in examples if 'steps' in ex]
    require(len(batches) == 1 and batches[0]['steps'][0]['commands'][0]['id'] in batches[0]['scope']['blocks']
            and batches[0]['scope']['time_range']['end_ms'] > batches[0]['scope']['time_range']['start_ms'], 'batch scope')
    examples = [ex for ex in examples if 'steps' not in ex]
    require(len(examples) == 5 and examples[0]['commands'][0]['op'] == 'title'
            and set(examples[1]) == {'scene', 'revision'}
            and len({e['object'] for e in examples[2]['edits']}) == 2
            and examples[3]['commands'][0]['op'] == 'action'
            and examples[3]['commands'][0]['action']['type'] == 'tween_transform'
            and examples[4]['commands'][0]['op'] == 'set_script'
            and examples[4]['commands'][0]['blocks'][0]['actions'][0]['type'] == 'camera_move',
            'MCP fenced examples')
    videos = [json.loads(x) for x in re.findall(r'`(\{"scene".*?\})`', mcp_doc)]
    require([v['op'] for v in videos] == ['edit', 'insert_scene'], 'video examples')
    print('OK: skills, three templates and eight JSON examples', flush=True)
    return examples, videos


async def regression(root, release, work, examples, videos):
    from mcp import ClientSession, StdioServerParameters
    from mcp.client.stdio import stdio_client
    from jsonschema import validate

    import hashlib
    import sqlite3
    from contextlib import closing

    # Exercise the configurable location and contain every write in the smoke directory.
    library = work / '其他盘' / 'library-v1'
    library.mkdir(parents=True)
    settings = work / 'AnimationAgent' / 'library-location.json'
    settings.parent.mkdir(exist_ok=True)
    settings.write_text(json.dumps(str(library)), encoding='utf8')
    db = library / 'catalog.sqlite'
    db.touch()
    project = work / '隔离 工程.aaproj'
    shutil.copyfile(root / 'examples/stage.aaproj', project)
    shutil.copy(root / 'examples/chimes.wav', work)
    params = StdioServerParameters(command=str(release / 'animation-agent.exe'),
                                   args=['mcp-editor', str(project)], cwd=str(work),
                                   env={k: str(work) for k in ('LOCALAPPDATA', 'APPDATA', 'USERPROFILE', 'HOME')})
    async with stdio_client(params) as streams, ClientSession(*streams) as client:
        await client.initialize()
        tools = {t.name: t.model_dump(by_alias=True)["inputSchema"] for t in (await client.list_tools()).tools}
        require(not {'preview_video_edits', 'apply_video_edits'} & tools.keys(), 'internal tool exposed')
        for video in videos:
            for name in ('preview_video_clip', 'apply_video_clip'):
                validate(video, tools[name])

        async def call(name, **args):
            validate(args, tools[name])
            result = await client.call_tool(name, args)
            require(not result.model_dump(by_alias=True)['isError'], f'{name}: {result.content}')
            return json.loads(result.content[0].text)

        scene = (await call('list_scenes'))['episodes'][0]['scenes'][0]['id']
        before = await call('read_scene', scene=scene)
        scope = dict(scene=scene, revision=before['revision'])
        report = await call('check_final_cut', **dict(examples[1], **scope))
        require(report['project_checks'] and report['layout_samples'] == 9, 'final cut')
        clips = await call('inspect_video_clips', scene=scene)
        require(clips['scene_revision'] == before['revision'] and clips['revision'], 'video revisions')
        args = dict(examples[0], **scope)
        preview = await call('preview_commands', **args)
        require(preview['changes'] and await call('read_scene', scene=scene) == before, 'preview')
        await call('apply_commands', **args)
        after = await call('read_scene', scene=scene)
        require(after['scene']['title'] == args['commands'][0]['text'] and after['revision'] != before['revision'], 'apply')
        require((await client.call_tool('apply_commands', args)).model_dump(by_alias=True)['isError'], 'accepted stale revision')
        require(await call('read_scene', scene=scene) == after, 'stale write changed scene')
        require(not (await call('search_library'))['items'], 'expected isolated empty catalog')
        data = (work / 'chimes.wav').read_bytes()
        digest = hashlib.sha256(data).hexdigest()
        blob = library / 'blobs' / digest[:2] / digest
        blob.parent.mkdir(parents=True, exist_ok=True)
        blob.write_bytes(data)
        name = digest + '.wav'
        manifest = dict(schema=1, title='铃声', kind='sounds', key='sound',
                        files={name: dict(sha256=digest, size=len(data))},
                        data=dict(entries=[dict(kind='sounds', item=dict(id='sound', name='铃声', url=name))]))
        with closing(sqlite3.connect(db)) as conn:
            conn.execute('INSERT INTO item(id,kind,title,tags,v) VALUES(?,?,?,?,1)', ('test', 'sounds', '铃声', '测试'))
            conn.execute('INSERT INTO revision VALUES(?,1,?)', ('test', json.dumps(manifest)))
            conn.commit()
        found = await call('search_library', query='测试')
        require(len(found['items']) == 1 and str(library) not in str(found), 'library metadata')
        ref = dict(id=found['items'][0]['id'], version=1)
        info = await call('inspect_library_item', **ref)
        require(info['files'] == 1 and info['count'] == 1 and 'url' not in str(info), 'library preview')
        edit = dict(**ref, revision=info['revision'])
        result = await call('import_library_item', **edit)
        require(result['revision'] != info['revision'] and result['asset_id'] != 'sound', 'library ID or revision')
        require((await client.call_tool('import_library_item', edit)).model_dump(by_alias=True)['isError'], 'stale library import')
        blob.unlink()
        require((work / 'assets' / 'library' / name).read_bytes() == data, 'dependent media')
        print('OK: custom catalog, search, dependency preview, independent import and stale rejection')
        print('OK: SDK stdio, final cut, video inspection, preview, apply and stale rejection')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--payload', type=Path)
    parser.add_argument('--release', type=Path)
    options = parser.parse_args()
    root = options.payload or ROOT
    if options.payload:
        for shader in ('host', 'abi2', 'pixel', 'mesh', 'graph'):
            require(read(root / 'skills/animationagent-effects/references' / (shader + '.wgsl')), shader)
    samples = check(root)
    if options.release:
        with tempfile.TemporaryDirectory(prefix='aa-sk01-') as tmp:
            asyncio.run(asyncio.wait_for(regression(root, options.release.resolve(), Path(tmp), *samples), 60))
