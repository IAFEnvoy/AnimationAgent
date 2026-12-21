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
import secrets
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
        path.parent.mkdir()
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

            if task.startswith('interactive'):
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
        token = secrets.token_hex(24)
        self.headers = {'Authorization': f'Bearer {token}', 'Content-Type': 'application/json',
                        'Accept': 'application/json, text/event-stream'}
        self.proc = subprocess.Popen([EXE, 'mcp-http', project, mode, str(self.port)],
                                     env=dict(env, AA_MCP_TOKEN=token), stderr=subprocess.DEVNULL)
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
