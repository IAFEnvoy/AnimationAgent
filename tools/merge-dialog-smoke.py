"""Drive only the isolated Rust merge fixture's Win32 Yes/No/Cancel dialogs."""
import ctypes as ct
from ctypes import wintypes as wt
from pathlib import Path
import subprocess
import sys
import time

root = Path(__file__).resolve().parents[1]
exe = (Path(sys.argv[1]) if len(sys.argv) > 1 else max(
    (root/'target/release/deps').glob('aa_core-*.exe'), key=lambda p: p.stat().st_mtime))
user = ct.WinDLL('user32', use_last_error=True)
callback = ct.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
user.GetWindowThreadProcessId.argtypes = [wt.HWND, ct.POINTER(wt.DWORD)]
user.GetClassNameW.argtypes = [wt.HWND, wt.LPWSTR, ct.c_int]
user.GetWindowTextW.argtypes = [wt.HWND, wt.LPWSTR, ct.c_int]
user.GetDlgItem.argtypes = [wt.HWND, ct.c_int]
user.GetDlgItem.restype = wt.HWND
user.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
user.EnumChildWindows.argtypes = [wt.HWND, callback, wt.LPARAM]
user.SendMessageTimeoutW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM,
                                     wt.UINT, wt.UINT, ct.POINTER(ct.c_size_t)]


@callback
def visit(hwnd, _):
    pid = wt.DWORD()
    user.GetWindowThreadProcessId(hwnd, ct.byref(pid))
    if pid.value == proc.pid:
        buf = ct.create_unicode_buffer(256)
        user.GetClassNameW(hwnd, buf, len(buf))
        if buf.value == '#32770':
            user.GetWindowTextW(hwnd, buf, len(buf))
            if buf.value == '双方修改了同一项':
                windows.append(hwnd)
    return True


@callback
def read(hwnd, _):
    buf = ct.create_unicode_buffer(4096)
    count = ct.c_size_t()
    if user.SendMessageTimeoutW(hwnd, 13, len(buf), ct.addressof(buf), 2, 500, ct.byref(count)):
        texts.append(buf.value)
    return True


proc = subprocess.Popen([exe, '--exact', 'tests::merge::native_conflict_choices',
                         '--ignored', '--nocapture'], creationflags=subprocess.CREATE_NO_WINDOW,
                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
try:
    previous = None
    for button in (7, 2, 6, 7):  # incoming/cancel, then local/incoming
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline and proc.poll() is None:
            windows, texts = [], []
            user.EnumWindows(visit, 0)
            if windows and windows[0] != previous:
                hwnd = windows[0]
                user.EnumChildWindows(hwnd, read, 0)
                if all(s in '\n'.join(texts) for s in ('LOCAL_AA', 'PEER_AA', '放弃整个合并')):
                    control = user.GetDlgItem(hwnd, button)
                    if not control or not user.PostMessageW(control, 0xf5, 0, 0):  # BM_CLICK
                        raise RuntimeError('Missing native button')
                    previous = hwnd
                    break
            time.sleep(.03)
        else:
            raise RuntimeError(f'No matching conflict dialog for button {button}')
    if proc.wait(timeout=10):
        raise RuntimeError('Merge fixture failed')
finally:
    if proc.poll() is None:
        proc.kill()
    print(proc.communicate()[0].decode('utf8', 'replace'))
