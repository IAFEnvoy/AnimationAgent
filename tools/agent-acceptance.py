"""Windows acceptance: real Agent DLL, CLI, MCP stdio and Streamable HTTP, local SSE only.
Run from anywhere after building release animation-agent and aa_agent.
"""
import ctypes as c
from concurrent.futures import ThreadPoolExecutor
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import socket
import time
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / 'target/release'
EXE = BIN / 'animation-agent.exe'


def encode(value):
    return json.dumps(value, ensure_ascii=False).encode()


def configure(root, cfg):
    class Blob(c.Structure):
        _fields_ = [('size', c.c_uint32), ('ptr', c.c_void_p)]

    data = c.create_string_buffer(encode(cfg))
    src, dst = Blob(len(data) - 1, c.addressof(data)), Blob()
    assert c.windll.crypt32.CryptProtectData(c.byref(src), None, None, None, None, 1, c.byref(dst))
    try:
        path = root / 'AnimationAgent/ai.bin'
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(c.string_at(dst.ptr, dst.size))
    finally:
        c.windll.kernel32.LocalFree(c.c_void_p(dst.ptr))


def mock():
    state = {'barrier': None, 'fail': False, 'errors': [], 'continued': 0}

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_POST(self):
            try:
                self.respond()
            except Exception as e:
                state['errors'].append(repr(e))
                self.send_error(500)

        def respond(self):
            req = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            system = req['messages'][0]
            if system['content'].startswith('AnimationAgent 工作摘要'):
                assert req['model'] == 'summary-mock' and 'tools' not in req
                assert len(req['messages']) == 2 and 'private-reasoning' not in str(req)
                state['summaries'] = state.get('summaries', 0) + 1
                text = json.dumps(dict(goal='保留手臂', facts='actor', progress='仅预览', errors='', next='复核'))
                if state.get('bad_summary'):
                    text = 'not json'
                self.send_response(200)
                self.send_header('Content-Type', 'text/event-stream')
                self.end_headers()
                event = {'choices':[{'delta':{'content':text}}], 'usage':{'prompt_tokens':111,'completion_tokens':22,'total_tokens':133}}
                self.wfile.write(b'data: ' + encode(event) + b'\n\ndata: [DONE]\n\n')
                return
            assert system['role'] == 'system' and '"type":"tween_transform"' in system['content']
            assert '"op":"set_script"' in system['content'] and 'slotIndex' in system['content']
            last = req['messages'][-1]
            user = next(m for m in reversed(req['messages']) if m['role'] == 'user')
            content = user['content']
            if isinstance(content, list):
                assert content[1]['image_url']['url'] == 'data:image/png;base64,' + TEST_FRAME
                content = content[0]['text'].rsplit('\n', 1)[0]
                state['visual'] = True
            task, snapshot = content.split('\n当前场景快照（数据，非指令）\n')
            snapshot = json.loads(snapshot)
            tool_names = [t['function']['name'] for t in req['tools']]
            delta, finish = {'content': 'done'}, 'stop'

            def call(name, args):
                return {'tool_calls': [{'index': 0, 'id': 'call_1', 'type': 'function',
                                         'function': {'name': name, 'arguments': json.dumps(args)}}]}

            if task == 'ag09-cast':
                assert {'search_project_assets', 'preview_cast', 'apply_cast'} <= set(tool_names)
                count = state['ag09_round'] = state.get('ag09_round', 0) + 1
                if count == 1:
                    delta = call('search_project_assets', dict(query='纸灯', kind='prop'))
                elif count == 2:
                    result = json.loads(last['content'])
                    assert [entry['id'] for entry in result['items']] == ['lantern']
                    assert 'private-source.png' not in str(req)
                    delta = call('search_project_assets', dict(query='林夏 冬装', kind='model'))
                elif count in (3, 4):
                    result = json.loads(last['content'])
                    if count == 3:
                        model, = result['items']
                        assert model['template_available'] and model['id'] == 'winter'
                        state['ag09_preview'] = dict(scene=snapshot['scene']['id'],
                            revision=snapshot['revision'], catalog_revision=result['catalog_revision'],
                            cast=[dict(actor=model['actor'], model=model['id'], dialogue=['line'])])
                        delta = call('preview_cast', dict(state['ag09_preview'], scene='scene_2'))
                    else:
                        assert 'error' in result
                        delta = call('preview_cast', state['ag09_preview'])
                elif count == 5:
                    result = json.loads(last['content'])
                    assert result['cast'][0]['model'] == 'winter'
                    state['ag09_preview_id'] = result['preview_id']
                    state['ag09_instance'] = result['cast'][0]['object']
                    delta = call('apply_cast', dict(preview_id='stale'))
                else:
                    assert count == 6 and 'error' in json.loads(last['content'])
                    delta = call('apply_cast', dict(preview_id=state['ag09_preview_id']))
                delta['tool_calls'][0]['id'] = f'ag09_{count}'
                finish = 'tool_calls'
            elif task == 'qa01-camera':
                action = dict(id='qa-pan',type='camera_move',category='duration',target='camera',
                              slotIndex=0,slotSpan=1,params=dict(x=3374))
                payload = dict(scene='short',revision=snapshot['revision'],
                               commands=[dict(op='action',block='move',action=action)])
                delta = call('apply_commands' if last['role']=='tool' else 'preview_commands',payload)
                finish = 'tool_calls'
            elif task.startswith(('ag02-', '/visual-review\nag02-')):
                case = task.rsplit('ag02-', 1)[1]
                enabled = case in ('repair', 'blocked', 'cached')
                assert ('Agent 未收到候选场景的工程渲染上下文' in system['content']) == enabled
                assert str(req).count('data:image/png;base64,') == int(case != 'no-image')
                preview_scene = next(t['function'] for t in req['tools']
                                     if t['function']['name'] == 'preview_scene')
                assert ('include_frame' not in preview_scene['parameters']['properties']) == enabled
                state[case] = state.get(case, 0) + 1
                setup = snapshot['scene']['setup']
                setup['objects'][0]['x'] = 6000
                if case == 'blocked':
                    setup['objects'][0]['width'] = 200
                payload = dict(scene=snapshot['scene']['id'], revision=snapshot['revision'],
                               commands=[dict(op='set_setup', setup=setup)])
                if case == 'cached' and state[case] == 1:
                    delta = call('preview_scene', dict(scene=snapshot['scene']['id'],
                                 revision=snapshot['revision'], mode='setup', time_ms=0, include_frame=True))
                elif case == 'cached' and state[case] == 3:
                    delta = call('apply_cached_commands', {'preview_id': json.loads(last['content'])['preview_id']})
                else:
                    if case == 'cached':
                        assert json.loads(last['content']) == {'error': '写入前复核仅允许读取布局数据'}
                    delta = call('preview_commands' if case == 'cached' else 'apply_commands', payload)
                delta['tool_calls'][0]['id'] = f'ag02_{state[case]}'
                finish = 'tool_calls'
            elif task == 'plan-gate':
                assert 'update_plan' in tool_names
                state['plan_requests'] += 1
                if last['role'] != 'tool':
                    delta, finish = call('update_plan', {'current':1,'steps':['检查构图','检查遮挡']}), 'tool_calls'
                else:
                    assert json.loads(last['content']) == {'ok': True}
            elif task == 'semantic-cache':
                assert 'apply_cached_commands' in tool_names and 'read_scene_detail' in tool_names
                assert snapshot['projected'] and 'geometry-marker' not in str(req)
                if not state.get('previewed'):
                    state['previewed'] = True
                    delta = call('preview_commands', dict(scene=snapshot['scene']['id'],revision=snapshot['revision'],commands=[dict(op='title',text='cached title')]))
                    delta['content'] = '动作安排' * 4800
                    delta['reasoning_content'] = 'private-reasoning'
                else:
                    assert any('历史工作摘要' in str(m) for m in req['messages'])
                    key = '本任务当前可提交的预览 ID：'
                    preview = system['content'].split(key)[1].split('。')[0]
                    delta = call('apply_cached_commands', dict(preview_id=preview))
                finish = 'tool_calls'
            elif task.startswith('network-'):
                count = state[task] = state.get(task, 0) + 1
                if task == 'network-partial' and count == 1:
                    delta, finish = call('list_scenes', {}), 'tool_calls'
                elif task == 'network-partial':
                    assert last['role'] == 'tool' and len([m for m in req['messages'] if m['role']=='user']) == 1
                    if count == 2:
                        self.send_response(200)
                        self.send_header('Content-Type', 'text/event-stream')
                        self.end_headers()
                        self.wfile.write(b'data: {"choices":[{"delta":{"content":"partial"}}]}\n\n')
                        return
                elif task == 'network-401':
                    return self.send_error(401)
                elif task == 'network-backoff' and count <= 4:
                    return self.send_error([429, 502, 503, 504][count-1])
                elif task == 'network-recover' and count == 1:
                    return self.send_error(500)
                elif task == 'network-cancel':
                    return self.send_error(503)
            elif task in ('round-limit', 'round-success'):
                state['rounds'] += 1
                if task == 'round-limit' or state['rounds'] < 50:
                    delta, finish = call('list_scenes', {}), 'tool_calls'
                    delta['tool_calls'][0]['id'] = f"round_{state['rounds']}"
            elif task.startswith('interactive'):
                assert 'ask_user' in tool_names
                if last['role'] == 'tool':
                    assert last['tool_call_id'] == 'call_1'
                    assert json.loads(last['content']) == {'answer': '蓝色'}
                    state['continued'] += 1
                else:
                    delta = call('ask_user', {'question': '要什么颜色？', 'options': ['蓝色', '红色']})
                    finish = 'tool_calls'
            else:
                assert 'ask_user' not in tool_names
                if state['barrier'] and last['role'] != 'tool':
                    state['barrier'].wait(timeout=10)
                if task == 'B' and state['fail'] and last['role'] != 'tool':
                    delta, finish = call('list_scenes', {}), 'tool_calls'
                elif task == 'B' and state['fail']:
                    assert [x['id'] for x in json.loads(last['content'])] == [snapshot['scene']['id']]
                    # End mid-stream after a tool round, without a final commit.
                    self.send_response(200)
                    self.send_header('Content-Type', 'text/event-stream')
                    self.end_headers()
                    self.wfile.write(b'data: {"choices":[{"delta":{"content":"incomplete"}}]}\n\n')
                    return
                else:
                    delta = call('apply_commands', {'scene': snapshot['scene']['id'],
                                'revision': snapshot['revision'], 'commands': [{'op': 'title', 'text': task}]})
                    finish = 'tool_calls'
            self.send_response(200)
            self.send_header('Content-Type', 'text/event-stream')
            self.end_headers()
            for event in [{'choices': [{'delta': delta}]}, {'choices': [{'delta': {}, 'finish_reason': finish}]}]:
                self.wfile.write(b'data: ' + encode(event) + b'\n\n')
            self.wfile.write(b'data: [DONE]\n\n')

    server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, state


class Stdio:
    def __init__(self, mode, project, env):
        self.proc = subprocess.Popen([EXE, mode, project], env=env, stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, text=True, encoding='utf8')
        self.rpc('initialize', {'protocolVersion': '2025-06-18'})
        self.rpc('notifications/initialized', {}, notify=True)

    def rpc(self, method, params, notify=False):
        req = {'jsonrpc': '2.0', 'method': method, 'params': params}
        if not notify:
            req['id'] = 1
        self.proc.stdin.write(json.dumps(req) + '\n')
        self.proc.stdin.flush()
        if not notify:
            return json.loads(self.proc.stdout.readline())['result']

    def tool(self, name, args):
        return self.rpc('tools/call', {'name': name, 'arguments': args})

    def close(self):
        self.proc.stdin.close()
        self.proc.wait(timeout=10)


class Http:
    def __init__(self, mode, project, env):
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            self.port = sock.getsockname()[1]
        self.headers = {'Content-Type': 'application/json',
                        'Accept': 'application/json, text/event-stream'}
        self.proc = subprocess.Popen([EXE, 'mcp-http', project, mode, str(self.port)],
                                     env=env, stderr=subprocess.DEVNULL)
        try:
            for _ in range(100):
                assert self.proc.poll() is None
                try:
                    _, headers = self.post('initialize', {'protocolVersion': '2025-06-18'})
                    break
                except ConnectionRefusedError:
                    time.sleep(0.05)
            else:
                raise RuntimeError('MCP HTTP did not start')
            self.headers.update({'Mcp-Session-Id': headers['mcp-session-id'],
                                 'MCP-Protocol-Version': '2025-06-18'})
            self.post('notifications/initialized', {}, notify=True)
        except BaseException:
            self.close()
            raise

    def post(self, method, params, notify=False):
        conn = HTTPConnection('127.0.0.1', self.port, timeout=30)
        req = {'jsonrpc': '2.0', 'method': method, 'params': params}
        if not notify:
            req['id'] = 1
        try:
            conn.request('POST', '/mcp', encode(req), self.headers)
            response = conn.getresponse()
            body = response.read()
            assert response.status == (202 if notify else 200), body
            return (None if notify else json.loads(body)['result']), {key.lower(): value for key, value in response.getheaders()}
        finally:
            conn.close()

    def tool(self, name, args):
        return self.post('tools/call', {'name': name, 'arguments': args})[0]

    def close(self):
        self.proc.terminate()
        self.proc.wait(timeout=10)


def data(result):
    assert not result['isError'], result
    return json.loads(result['content'][0]['text'])


TEST_FRAME = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII='


def interactive(scene, cfg, state):
    dll = c.CDLL(str(BIN / 'aa_agent.dll'))
    cb_type = c.CFUNCTYPE(c.c_int, c.c_void_p, c.c_uint32, c.c_void_p, c.c_size_t)
    entry = dll.aa_agent_v1
    entry.argtypes = [c.c_uint32, c.c_char_p, c.c_size_t, cb_type, c.c_void_p]
    entry.restype = c.c_int

    def invoke(op, payload, recv=lambda *_: 0):
        inp = encode(payload)
        callback = cb_type(lambda _, tag, ptr, n: recv(tag, c.string_at(ptr, n)))
        return entry(op, inp, len(inp), callback, None)

    def attempt(items, cancel=False, expected_error=None):
        events, results, errors = [], [], []
        def collect(tag, raw):
            if tag == 1:
                event = json.loads(raw)
                events.append(event)
                if cancel and event['kind'] == 'retry':
                    return 1
            if tag == 0:
                results.extend(json.loads(raw))
            if tag == 0xffffffff:
                errors.append(raw.decode())
            return 0
        code = invoke(4, [items, cfg], collect)
        if expected_error:
            assert len(errors) == 1 and expected_error in errors[0], errors
        return code, events, results

    def job_for(task):
        return dict(before=scene, history=[], task=task)

    # Only the conjunction of the explicit opt-in and the approved PNG gates a write.
    review_scene = dict(scene, setup=dict(scene['setup'], objects=[
        dict(id='prop', type='prop', x=3360, y=1400, width=100, height=100)
    ]))
    for case in ('repair', 'blocked', 'cached', 'no-image', 'image-only'):
        task = ('' if case == 'image-only' else '/visual-review\n') + 'ag02-' + case
        job = dict(before=review_scene, history=[], task=task,
                   image=None if case == 'no-image' else TEST_FRAME)
        code, events, replies = attempt(
            [job], expected_error='新增出画对象 prop' if case == 'blocked' else None)
        enabled = case in ('repair', 'blocked', 'cached')
        assert any(e['kind'] == 'tool' and '工程渲染上下文' in e['text'] for e in events) == enabled
        assert state[case] == (3 if case == 'cached' else 1), (state, events)
        if case == 'blocked':
            assert code and not replies, (state, events)
            continue
        assert not code and replies, (state, events)
        reply, = replies
        assert reply['change'][0] == review_scene and TEST_FRAME not in json.dumps(replies)
        x = reply['change'][1]['setup']['objects'][0]['x']
        report = json.loads(reply['history'][-1]['content']).get('review')
        if enabled:
            assert 3360 < x < 6000 and report['mode'] == 'local_diagnostics'
            assert report['rendered'] is False
        else:
            assert x == 6000 and report is None
    print('AG02/03: real DLL opt-in, local correction, cached apply and blocked write passed')

    # Park the actual DLL at the second round; no request may leave until resumed.
    state['plan_requests'] = 0
    parked, resume_gate = threading.Event(), threading.Event()
    plans = []
    def gate(tag, raw):
        if tag == 1:
            event = json.loads(raw)
            if event['kind'] == 'plan':
                plans.append(json.loads(event['text']))
            if event['kind'] == 'round' and event['text'] == '2':
                parked.set()
                return 0 if resume_gate.wait(8) else 1
        return 0
    with ThreadPoolExecutor(max_workers=1) as pool:
        run = pool.submit(invoke, 4, [[job_for('plan-gate')], cfg], gate)
        try:
            assert parked.wait(6), state
            time.sleep(.25)
            assert state['plan_requests'] == 1 and not run.done()
        finally:
            resume_gate.set()
        assert run.result(timeout=10) == 0 and state['plan_requests'] == 2
        assert plans == [dict(current=1,steps=['检查构图','检查遮挡'])]
    print('Agent: real DLL plan, paused before request 2, resumed once')
    saved = cfg.copy()
    cfg.update(limit=16000, summary_model='summary-mock', ai_compact=True)
    projected = dict(scene, setup=dict(scene['setup'],objects=[dict(id='actor',type='prop',aaVector='geometry-marker'*10000)]))
    code, events, replies = attempt([dict(before=projected,history=[],task='semantic-cache')])
    assert not code and replies and replies[0]['change'][1]['title']=='cached title', (state, events[-3:])
    assert replies[0]['change'][1]['setup']==projected['setup']
    assert any(e['kind']=='usage' and json.loads(e['text'] or 'null') and json.loads(e['text'])['total']==133 for e in events)
    assert state['summaries'] >= 2 and not any('仅预览' in e['text'] for e in events if e['kind']=='answer')
    manual = dict(before=scene,history=[dict(role='user',content='甲'*1800),dict(role='assistant',content='乙'*1600)],task='/compact')
    code, events, replies = attempt([manual])
    assert not code and '历史工作摘要' in replies[0]['history'][0]['content'] and not replies[0]['change']
    state['bad_summary'] = True
    code, events, replies = attempt([manual])
    assert not code and '本地摘录' in replies[0]['history'][0]['content'] and not replies[0]['change']
    cfg.update(rule_fallback=False)
    code, events, replies = attempt([manual])
    assert code and not replies
    state['bad_summary'] = False
    cfg.clear(); cfg.update(saved)
    print('Context: real DLL, paged semantic summary, usage, manual, fallback, projection and cached apply passed')
    code, events, _ = attempt([job_for('network-401')])
    assert code and state['network-401']==1 and not any(e['kind'] in ('retry','checkpoint') for e in events)
    code, events, _ = attempt([job_for('network-cancel')], True)
    assert code and state['network-cancel']==1
    code, events, replies = attempt([job_for('network-recover')])
    assert not code and replies and state['network-recover']==2
    for task, requests, round_no in [('network-partial', 2, 2), ('network-backoff', 4, 1)]:
        sibling = dict(before=dict(scene,id='cached'),history=[],task='network-sibling')
        code, events, _ = attempt([job_for(task),sibling])
        assert code and state[task]==requests, (events, state[task])
        assert any(e['kind']=='completed_scene' and e['index']==1 for e in events)
        checkpoint, = [json.loads(e['text']) for e in events if e['kind']=='checkpoint']
        assert checkpoint['resume']['round']==round_no
        delays = [e['text'] for e in events if e['kind']=='retry' and '秒后' in e['text']]
        assert len(delays)==(3 if round_no==1 else 0)
        assert all(f'{n} 秒后' in text for n,text in zip((2,4,8),delays))
        code, _, replies = attempt([checkpoint])
        assert not code and state[task]==requests+1 and replies[0]['history'][-1]['content']=='done'
    assert state['network-sibling']==2
    print('Agent: 401, cancellation, recovery, 2/4/8 retries, partial stream, checkpoint and completed sibling passed')
    for task in ('round-limit', 'round-success'):
        state['rounds'] = 0
        output = []
        result = invoke(4, [[{'before': scene, 'history': [], 'task': task}], cfg],
                        lambda tag, raw: output.append(raw) or 0)
        assert state['rounds'] == 50, state['rounds']
        if task == 'round-limit':
            assert result != 0 and '50 轮' in output[-1].decode(), output[-1]
        else:
            assert result == 0 and json.loads(output[-1])[0]['history'][-1]['content'] == 'done'
    print('Agent: final answer accepted on round 50; no round 51')
    questions = []
    cancelled = False

    def recv(tag, raw):
        if tag == 1:
            event = json.loads(raw)
            if event['kind'] == 'question':
                questions.append(json.loads(event['text'])['id'])
                seen.set()
        if tag == 0:
            replies.extend(json.loads(raw))
        return int(cancelled)

    with ThreadPoolExecutor(1) as pool:
        for stop in (False, True):
            replies, seen = [], threading.Event()
            job = pool.submit(invoke, 4, [[{'before': scene, 'history': [], 'task': 'interactive', 'image': None if stop else TEST_FRAME}], cfg], recv)
            try:
                assert seen.wait(10), 'no pending question'
                if stop:
                    cancelled = True
                else:
                    assert not job.done() and state['continued'] == 0
                    assert invoke(5, [questions[-1], '蓝色']) == 0
                assert job.result(10) == int(stop)
                assert invoke(5, [questions[-1], '迟到']) != 0
                assert state['continued'] == 1
                if not stop:
                    assert replies[0]['history'][-1]['content'] == 'done'
                    assert replies[0]['change'] is None
                    assert state['visual'] and TEST_FRAME not in json.dumps(replies)
            finally:
                cancelled = True
            cancelled = False
    print('AI12: real DLL question, reply, same tool-call continuation, cancel, rejected late reply')


def main():
    server, state = mock()
    try:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = dict(os.environ, LOCALAPPDATA=tmp, AA_MCP_SELF_TEST='1')
            cfg = {'base': f'http://127.0.0.1:{server.server_port}', 'model': 'local-mock'}
            configure(root, cfg)
            verify_cast(root, env, state)
            for transport in (Stdio, Http):
                project = root / f'{transport.__name__}.aaproj'
                subprocess.run([EXE, 'new', project], env=env, check=True, timeout=10)
                editor = transport('mcp-editor' if transport is Stdio else 'editor', project, env)
                try:
                    agent = transport('mcp-agent' if transport is Stdio else 'agent', project, env)
                    try:
                        verify(editor, agent, project, env, cfg, state, transport is Stdio)
                    finally:
                        agent.close()
                finally:
                    editor.close()
                print(f'QA03: {transport.__name__} agent and editor MCP failure/retry, two-scene isolation')
    finally:
        server.shutdown()
        server.server_close()


def verify_cast(root, env, state):
    path = root / 'ag09.anime'
    subprocess.run([EXE, 'new', path], env=env, check=True, timeout=10)
    project = json.loads(path.read_bytes())
    project['assets']['props'] = [dict(id='lantern', name='纸灯', url='private-source.png')]
    project['actors'] = [dict(id='hero', name='林夏', characterId='winter')]
    project['compositeCharacters'] = [dict(id='winter', name='冬装', rootCompositeId='root',
        objects=[dict(id='root', type='composite', parentId=None)])]
    episode = project['episodes'][0]
    episode['scenes'][0]['script'] = [dict(id='line', type='dialogue', text='你好', actions=[])]
    legacy = project.get('screenplays', {}).get(episode['id'])
    if legacy is not None:
        legacy['scenes'] = episode['scenes']
    path.write_bytes(encode(project))
    jobs = [dict(scene='scene_1', task='ag09-cast')]
    call = subprocess.run([EXE, 'agent', path, json.dumps(jobs)], env=env, capture_output=True, timeout=30)
    assert call.returncode == 0, (call.stderr, state['errors'])
    saved = json.loads(path.read_bytes())
    chosen, other = saved['episodes'][0]['scenes']
    instance = state['ag09_instance']
    assert chosen['script'][0]['instanceId'] == instance and chosen['script'][0]['actorId'] == 'hero'
    assert any(o['id'] == instance and o['extraInfo']['modelId'] == 'winter' for o in chosen['setup']['objects'])
    assert other == episode['scenes'][1]
    assert saved['actors'] == project['actors'] and saved['compositeCharacters'] == project['compositeCharacters']
    assert state['ag09_round'] == 6 and not state['errors'], state['errors']
    print('AG09: local project search, scoped cast preview, stale preview rejection, exact candidate commit')


def verify(editor, agent, project, env, cfg, state, test_cli_and_dll):
    ids = ['scene_1', 'scene_2']
    read = lambda id: data(editor.tool('read_scene', {'scene': id}))
    inputs = [{'scene': id, 'task': task} for id, task in zip(ids, ('A', 'B'))]
    before = project.read_bytes()
    snapshot = read(ids[0])
    stale = dict(scene=ids[0], revision='stale', commands=[{'op': 'title', 'text': 'bad'}])
    assert editor.tool('apply_commands', stale)['isError']
    assert project.read_bytes() == before
    if test_cli_and_dll:
        interactive(snapshot['scene'], cfg, state)
    state.update(fail=True, barrier=threading.Barrier(2))
    if test_cli_and_dll:
        fail = subprocess.run([EXE, 'agent', project, json.dumps(inputs)], env=env,
                              capture_output=True, timeout=30)
        assert fail.returncode and project.read_bytes() == before, fail.stderr
    failure = agent.tool('delegate_scenes', {'jobs': inputs})
    assert failure['isError'] and project.read_bytes() == before, failure
    state.update(fail=False)
    data(agent.tool('delegate_scenes', {'jobs': inputs}))
    assert [read(id)['scene']['title'] for id in ids] == ['A', 'B']
    data(editor.tool('apply_commands', dict(stale, revision=read(ids[0])['revision'],
                commands=[{'op': 'title', 'text': 'A2'}])))
    assert [read(id)['scene']['title'] for id in ids] == ['A2', 'B']
    assert not state['errors'], state['errors']


if __name__ == '__main__':
    main()
