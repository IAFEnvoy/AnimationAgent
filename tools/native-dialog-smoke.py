"""Check the real release dialog in an isolated directory without touching the install."""
import ctypes as ct
from ctypes import wintypes as wt
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

user = ct.WinDLL('user32', use_last_error=True)
callback = ct.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
user.GetWindowThreadProcessId.argtypes = [wt.HWND, ct.POINTER(wt.DWORD)]
user.GetClassNameW.argtypes = [wt.HWND, wt.LPWSTR, ct.c_int]
user.GetWindowTextW.argtypes = [wt.HWND, wt.LPWSTR, ct.c_int]
user.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
user.IsWindowVisible.argtypes = [wt.HWND]
user.EnumChildWindows.argtypes = [wt.HWND, callback, wt.LPARAM]
user.SendMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
release = Path(__file__).resolve().parents[1] / 'target/release'
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    exe = root / 'animation-agent.exe'
    shutil.copy2(release / exe.name, exe)
    shutil.copy2(release / 'aa_project.dll', root)
    (root / 'aa_audio.dll').write_bytes(b'invalid')
    log = root / 'startup.log'
    env = dict(os.environ, ANIMATION_AGENT_STARTUP_LOG=str(log))
    env.pop('ANIMATION_AGENT_SMOKE', None)
    proc = subprocess.Popen([exe], cwd=root, env=env, creationflags=subprocess.CREATE_NO_WINDOW)
    windows, texts = [], []

    @callback
    def visit(hwnd, _):
        pid = wt.DWORD()
        user.GetWindowThreadProcessId(hwnd, ct.byref(pid))
        if pid.value == proc.pid and user.IsWindowVisible(hwnd):
            buf = ct.create_unicode_buffer(256)
            user.GetClassNameW(hwnd, buf, len(buf))
            windows.append((hwnd, buf.value))
        return True

    @callback
    def read(hwnd, _):
        buf = ct.create_unicode_buffer(4096)
        user.SendMessageW(hwnd, 13, len(buf), ct.addressof(buf))
        texts.append(buf.value)
        return True

    try:
        for _ in range(100):
            user.EnumWindows(visit, 0)
            if windows or proc.poll() is not None:
                break
            time.sleep(.05)
        assert len(windows) == 1 and windows[0][1] == '#32770', windows
        hwnd = windows[0][0]
        user.EnumChildWindows(hwnd, read, 0)
        user.PostMessageW(hwnd, 0x10, 0, 0)
        assert proc.wait(timeout=5) != 0
        text = '\n'.join(texts)
        for name in ('import', 'typography', 'audio', 'agent'):
            assert f'aa_{name}.dll' in text, text
        assert 'aa_project.dll' not in text, text
        assert len(log.read_text().splitlines()) == 1
        print('PASS: one native dialog before egui, three missing and one invalid DLL')
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
