"""Run from the repository root after building the Windows release. Requires Python mcp."""
import asyncio
import json
import os
import shutil
import subprocess
import sys
import tempfile
from contextlib import asynccontextmanager
from pathlib import Path

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client

EXE = Path('target/release/animation-agent.exe').resolve()


def field(obj, snake, camel):
    return getattr(obj, snake) if hasattr(obj, snake) else getattr(obj, camel)


@asynccontextmanager
async def connect(mode, path):
    config = StdioServerParameters(command=str(EXE), args=[mode, str(path)])
    async with stdio_client(config) as (reader, writer):
        async with ClientSession(reader, writer) as client:
            hello = await client.initialize()
            await client.send_ping()
            tools = [tool.name for tool in (await client.list_tools()).tools]
            print(mode, field(hello, 'protocol_version', 'protocolVersion'), tools, flush=True)
            assert field(hello, 'server_info', 'serverInfo').name == mode.replace('mcp-', 'animation-')
            yield client, tools


async def call(client, name, **args):
    result = await client.call_tool(name, args)
    assert not field(result, 'is_error', 'isError'), result.content
    return json.loads(result.content[0].text)


def capture(path, name):
    dest = Path('target') / f'mcp-{name}.png'
    env = dict(os.environ, ANIMATION_AGENT_SMOKE='mcp-panel' if name == 'panel' else 'mcp', ANIMATION_AGENT_CAPTURE=str(dest.resolve()))
    subprocess.run([EXE, 'desktop', path], env=env, check=True, timeout=20,
                   creationflags=subprocess.CREATE_NO_WINDOW)
    assert dest.exists()


async def main(root):
    project = root / '连接 测试.aaproj'
    shutil.copy('examples/stage.aaproj', project)
    shutil.copy('examples/chimes.wav', root)
    async with connect('mcp-editor', project) as (editor, tools):
        assert {'list_scenes', 'read_scene', 'apply_commands', 'check_animation_quality', 'preview_commands', 'preview_track_edits'} <= set(tools)
        scene = (await call(editor, 'list_scenes'))['episodes'][0]['scenes'][0]['id']
        before = await call(editor, 'read_scene', scene=scene)
        args = dict(scene=scene, revision=before['revision'], commands=[{'op':'title','text':'连接测试'}])
        quality = await call(editor, 'check_animation_quality', scene=scene, revision=before['revision'])
        assert quality['layout_samples'] == 9
        preview = await call(editor, 'preview_commands', **args)
        assert preview['changes'] and preview['revision'] == before['revision']
        assert await call(editor, 'read_scene', scene=scene) == before
        await call(editor, 'apply_commands', **args)
        assert (await call(editor, 'read_scene', scene=scene))['scene']['title'] == '连接测试'
        assert field(await editor.call_tool('apply_commands', args), 'is_error', 'isError')
        async with connect('mcp-agent', project) as (_, agent_tools):
            assert agent_tools == ['delegate_scenes']
            await asyncio.to_thread(capture, project, 'online')
            await asyncio.to_thread(capture, project, 'panel')
    await asyncio.to_thread(capture, project, 'offline')
    if len(sys.argv) == 1:
        return
    source = Path(shutil.copy(sys.argv[1], root))
    original = source.read_bytes()
    async with connect('mcp-source', source) as (client, tools):
        assert {'read_source', 'navigate_source', 'apply_source_edits', 'save_source_copy'} <= set(tools)
        snap = await call(client, 'read_source')
        scope = {key: snap[key] for key in ('document','revision','frame')}
        if snap['symbols']:
            symbol = snap['symbols'][0]['id']
            inside = await call(client, 'navigate_source', **scope, enter_symbol=symbol)
            assert inside['editing_symbol'] == symbol
            scope = {key: inside[key] for key in scope}
            snap = await call(client, 'navigate_source', **scope, exit_symbol=True)
            assert snap['editing_symbol'] is None
            scope = {key: snap[key] for key in scope}
        edits = [dict(op='rename_layer',layer=snap['layers'][0]['id'],name='素材测试')]
        changed = await call(client, 'apply_source_edits', **scope, edits=edits)
        assert field(await client.call_tool('apply_source_edits', dict(scope, edits=edits)), 'is_error', 'isError')
        scope['revision'] = changed['revision']
        copy = (await call(client, 'save_source_copy', **scope))['copy']
        await asyncio.to_thread(capture, source, 'source')
    assert original == source.read_bytes()
    async with connect('mcp-source', Path(copy)) as (client, _):
        assert (await call(client, 'read_source'))['layers'][0]['name'] == '素材测试'


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as directory:
        asyncio.run(asyncio.wait_for(main(Path(directory)), timeout=100))
    print('MCP smoke passed')
