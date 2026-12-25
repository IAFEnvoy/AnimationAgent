"""Real Streamable HTTP clients, disposable projects, no paid model calls."""
import asyncio
import os
import shutil
import socket
import subprocess
import sys
import tempfile
from pathlib import Path

try:
    import httpx2 as httpx
except ImportError:
    import httpx
from mcp import ClientSession
from mcp.client.streamable_http import streamable_http_client
from mcp_smoke import EXE, call, field


async def exercise(root, kind, live):
    path = root / ('素材.fla' if kind == 'source' else '测试 工程.aaproj')
    shutil.copy(sys.argv[1] if kind == 'source' else 'examples/stage.aaproj', path)
    original = path.read_bytes()
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        port = s.getsockname()[1]
    env = os.environ.copy()
    env.pop("AA_MCP_TOKEN", None)
    url = f'http://127.0.0.1:{port}/mcp'
    args = ['desktop-http', path] if live else ['mcp-http', path, kind]
    proc = subprocess.Popen([EXE, *args, str(port)], env=env,
                            creationflags=subprocess.CREATE_NO_WINDOW, cwd=root)
    try:
        async with httpx.AsyncClient(trust_env=False, timeout=10) as client:
            for _ in range(150):
                assert proc.poll() is None, proc.returncode
                try:
                    assert (await client.get(url)).status_code == 405
                    break
                except httpx.ConnectError:
                    await asyncio.sleep(.1)
            else:
                raise RuntimeError('listener not ready')
            assert (await client.get(url, headers={'Origin':'https://example.invalid'})).status_code == 403
            assert (await client.get(url, headers={'Host':'example.invalid'})).status_code == 403
            init_msg = dict(jsonrpc='2.0',id=1,method='initialize',params=dict(protocolVersion='2025-11-25',capabilities={},clientInfo=dict(name='test',version='1')))
            headers = {'Accept':'application/json, text/event-stream'}
            handshake = await client.post(url,json=init_msg,headers=headers)
            headers['Mcp-Session-Id']=handshake.headers['mcp-session-id']
            notification = dict(jsonrpc='2.0',method='notifications/initialized')
            assert (await client.post(url,json=notification,headers=headers)).status_code==202
            assert (await client.delete(url,headers=headers)).status_code==204
            assert (await client.post(url,json=notification,headers=headers)).status_code==404
            async with streamable_http_client(url, http_client=client) as streams:
                async with ClientSession(*streams[:2]) as session:
                    init = await session.initialize()
                    await session.send_ping()
                    tools = [t.name for t in (await session.list_tools()).tools]
                    print(args[0], kind, field(init,'protocol_version','protocolVersion'),tools,flush=True)
                    if kind == 'editor':
                        scene = (await call(session,'list_scenes'))['episodes'][0]['scenes'][0]['id']
                        snap = await call(session,'read_scene',scene=scene)
                        data = dict(scene=scene,revision=snap['revision'],commands=[dict(op='title',text='HTTP 测试')])
                        preview = await call(session, 'preview_commands', **data)
                        assert preview['quality']['layout_samples'] == 9 and preview['changes']
                        assert await call(session, 'read_scene', scene=scene) == snap
                        assert path.read_bytes() == original
                        await call(session,'apply_commands',**data)
                        assert (await call(session,'read_scene',scene=scene))['scene']['title']=='HTTP 测试'
                        assert field(await session.call_tool('apply_commands',data),'is_error','isError')
                        assert path.read_bytes()!=original
                        assert ('request_agent_task' in tools) == live
                        if live:
                            current = await call(session,'read_scene',scene=scene)
                            job = dict(scene=scene,revision=current['revision'],task='仅测试桌面确认，不发送模型')
                            stale = dict(job,revision=snap['revision'])
                            assert field(await session.call_tool('request_agent_task',stale),'is_error','isError')
                            pending = await call(session,'request_agent_task',**job)
                            assert pending['status']=='pending_confirmation' and pending['scene']==scene
                            ref=dict(task_id=pending['task_id'])
                            assert (await call(session,'get_agent_task',**ref))['status']=='pending_confirmation'
                            assert field(await session.call_tool('control_agent_task',dict(**ref,action='resume')),'is_error','isError')
                            assert field(await session.call_tool('request_agent_task',job),'is_error','isError')
                            q=await call(session,'request_agent_task',**job,enqueue=True)
                            assert q['position']==1 and q['status']=='queued'
                            q2=await call(session,'request_agent_task',**dict(job,task='second'),enqueue=True)
                            assert q2['position']==2
                            status=await call(session,'list_agent_tasks')
                            assert status['latest']['status']=='pending_confirmation' and len(status['queue'])==2
                            for item in (q,q2):
                                t=dict(task_id=item['task_id'])
                                assert (await call(session,'get_agent_task',**t))['position']==1
                                assert (await call(session,'control_agent_task',**t,action='stop'))['status']=='stopped'
                                assert (await call(session,'get_agent_task',**t))['status']=='stopped'
                            status=await call(session,'list_agent_tasks')
                            assert len(status['history'])==2 and not status['queue']
                            assert await call(session,'read_scene',scene=scene) == current
                    elif kind == 'source':
                        snap = await call(session,'read_source')
                        scope = {k:snap[k] for k in ('document','revision','frame')}
                        op = dict(op='rename_layer', layer=snap['layers'][0]['id'], name='HTTP 测试')
                        result = await call(session,'apply_source_edits',**scope,edits=[op])
                        assert result['layers'][0]['name']=='HTTP 测试'
                        scope['revision']=result['revision']
                        copy = await call(session,'save_source_copy',**scope)
                        assert Path(copy['copy']).is_file() and path.read_bytes()==original
                    else:
                        assert tools==['delegate_scenes']
    finally:
        if proc.poll() is None:
            proc.terminate()
        proc.wait(timeout=10)


async def main(root):
    shutil.copy('examples/chimes.wav', root)
    for live in (False, True):
        for kind in ('editor','source') if live else ('editor','source','agent'):
            await exercise(root,kind,live)


if __name__=='__main__':
    with tempfile.TemporaryDirectory() as tmp:
        asyncio.run(asyncio.wait_for(main(Path(tmp)),120))
    print('Streamable HTTP smoke passed')
