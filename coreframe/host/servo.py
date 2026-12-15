"""Servo (servoshell) as an optional renderer for CoreFrame.

The engine is a separate program: CoreFrame never bundles it, so the app keeps
its size and the user decides whether to install Servo. This module holds the
parts that can be reasoned about (and tested) without launching a window:
discovery, the pinned download, the command line and the Win32 window helpers
used by /api/window/* when Servo is the active engine.
"""

from __future__ import annotations

import hashlib
import os
import shutil
import subprocess
import tempfile
import time
import urllib.request
import zipfile

# The version CoreFrame knows how to drive. Bump it deliberately (release notes,
# hash, smoke in the VM); never follow "latest".
PINNED_VERSION = '0.9.0'
PINNED_URL = (
    'https://github.com/servo/servo/releases/download/v0.9.0/'
    'servo-x86_64-windows-msvc.zip'
)
PINNED_SHA256 = '138a9150ede0c7a0fd14c0fb2ba51742c02939d1a14600763a4fe58046722c57'
ENV_VAR = 'COREFRAME_SERVO_PATH'
EXE = 'servoshell.exe'

# servoshell extras: experimental web platform features are needed for several
# APIs the dashboard uses (IntersectionObserver, OffscreenCanvas, ...).
BASE_ARGS = ('--enable-experimental-web-platform-features',)


def install_dir(localappdata=None, version=PINNED_VERSION):
    localappdata = localappdata or os.environ.get('LOCALAPPDATA') or os.path.expanduser('~')
    return os.path.join(localappdata, 'CoreFrame', 'servo', version)


def candidate_paths(env=None, localappdata=None):
    """Places to look for servoshell.exe, in priority order."""
    env = os.environ if env is None else env
    localappdata = localappdata or env.get('LOCALAPPDATA') or ''
    out = []
    override = env.get(ENV_VAR)
    if override:
        out.append(override)
    if localappdata:
        out.append(os.path.join(install_dir(localappdata), EXE))
        out.append(os.path.join(localappdata, 'CoreFrame', 'servo', EXE))
    return out


def find_servoshell(env=None, localappdata=None, which=None):
    """First existing servoshell.exe: override, per-user install, then PATH."""
    for path in candidate_paths(env, localappdata):
        if path and os.path.isfile(path):
            return path
    which = shutil.which if which is None else which
    found = which(EXE)
    if not found:
        found = which('servoshell')
    return found or None


def launch_args(servo_path, url, mode='windowed', width=1280, height=800):
    """Command line that opens the dashboard in a standalone servoshell window."""
    args = [servo_path, *BASE_ARGS, '--window-size=%dx%d' % (width, height)]
    if mode == 'frameless':
        args.append('--no-native-titlebar')
    args.append(url)
    return args


def version_of(servo_path):
    """Best-effort version from `servoshell --version` (cached per path)."""
    cached = _VERSION_CACHE.get(servo_path)
    if cached is not None:
        return cached
    value = ''
    try:
        out = subprocess.run(
            [servo_path, '--version'], capture_output=True, text=True, timeout=5,
        )
        parts = (out.stdout or out.stderr or '').strip().split()
        if parts:
            value = parts[-1]
    except Exception:
        value = ''
    _VERSION_CACHE[servo_path] = value
    return value


_VERSION_CACHE = {}


def spawn(servo_path, url, mode='windowed', width=1280, height=800):
    """Start servoshell for the shell window. Returns the Popen or None."""
    try:
        return subprocess.Popen(
            launch_args(servo_path, url, mode, width, height),
            cwd=os.path.dirname(servo_path),
        )
    except Exception:
        return None


def wait_for_window(pid, timeout=20.0):
    """HWND of the visible servoshell window for pid, or None.

    The first visible window is often an untitled helper, so the window with a
    real title (the page title) is the one adopted; "Servo" is the initial
    window title before the page sets its own.
    """
    if os.name != 'nt' or not pid:
        return None
    import ctypes
    from ctypes import wintypes
    user32 = ctypes.windll.user32
    user32.EnumWindows.restype = wintypes.BOOL
    EnumProc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
    found = []

    def cb(hwnd, _lp):
        if not user32.IsWindowVisible(hwnd):
            return True
        p = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
        if p.value == int(pid):
            n = user32.GetWindowTextLengthW(hwnd)
            buf = ctypes.create_unicode_buffer(n + 1)
            user32.GetWindowTextW(hwnd, buf, n + 1)
            if buf.value and buf.value != 'Servo':
                found.append(hwnd)
        return True

    proc = EnumProc(cb)
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        found.clear()
        user32.EnumWindows(proc, 0)
        if found:
            return found[0]
        time.sleep(0.25)
    return None


def servo_info(servo_path=None):
    """What the settings page needs to render the engine choices."""
    path = servo_path if servo_path is not None else find_servoshell()
    return {
        'available': bool(path),
        'path': path or '',
        'version': version_of(path) if path else '',
        'pinned_version': PINNED_VERSION,
        'pinned_url': PINNED_URL,
        'pinned_sha256': PINNED_SHA256,
    }


# ── Pinned download ────────────────────────────────────────────────────

def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b''):
            digest.update(chunk)
    return digest.hexdigest()


def install_from_zip(zip_path, dest):
    """Extract servoshell.exe and its siblings into `dest` after checking the hash.

    The archive has a top-level `servo/` folder; members are stripped so the exe
    ends up at dest/servoshell.exe. Path traversal is rejected, and nothing is
    extracted before the SHA-256 matches.
    """
    actual = sha256_file(zip_path)
    if actual.lower() != PINNED_SHA256.lower():
        raise ValueError('servoshell zip hash mismatch: %s' % actual)
    os.makedirs(dest, exist_ok=True)
    with zipfile.ZipFile(zip_path) as zf:
        members = zf.infolist()
        names = [m.filename.replace('\\', '/') for m in members]
        exe_name = next((n for n in names if n.lower().endswith('/' + EXE) or n.lower() == EXE), None)
        if not exe_name:
            raise ValueError('servoshell.exe not found in the archive')
        prefix = exe_name[: -len(EXE)]
        root = os.path.realpath(dest)
        for member, name in zip(members, names):
            if not name.startswith(prefix):
                continue
            rel = name[len(prefix):]
            if not rel or rel.endswith('/'):
                continue
            target = os.path.realpath(os.path.join(dest, rel))
            if not (target == root or target.startswith(root + os.sep)):
                raise ValueError('unsafe path in archive: %s' % name)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with zf.open(member) as src, open(target, 'wb') as out:
                shutil.copyfileobj(src, out)
    exe = os.path.join(dest, EXE)
    if not os.path.isfile(exe):
        raise ValueError('extraction finished without %s' % EXE)
    return exe


def download_and_install(localappdata=None, version=PINNED_VERSION, opener=None):
    """Fetch the pinned release, verify it and unpack it under LOCALAPPDATA.

    Never runs the binary and never downloads 'latest'; a hash mismatch aborts
    before anything is written outside the temp folder.
    """
    dest = install_dir(localappdata, version)
    target = os.path.join(dest, EXE)
    if os.path.isfile(target):
        return target
    open_url = opener or urllib.request.urlopen
    fd, zip_path = tempfile.mkstemp(prefix='CoreFrame-servo-', suffix='.zip')
    os.close(fd)
    try:
        with open_url(PINNED_URL, timeout=60) as response, open(zip_path, 'wb') as out:
            shutil.copyfileobj(response, out)
        return install_from_zip(zip_path, dest)
    finally:
        try:
            os.unlink(zip_path)
        except OSError:
            pass


# ── Win32 window helpers (servo mode) ──────────────────────────────────
# servoshell is a separate top-level window, so focus/minimize/mode are done on
# its HWND. Best effort: an unknown window is a no-op, never an exception.

SW_MINIMIZE = 6
SW_RESTORE = 9
SW_MAXIMIZE = 3


def _win32():
    if not os.name == 'nt':
        return None
    import ctypes
    return ctypes.windll.user32


def _window_for_pid(pid):
    user32 = _win32()
    if user32 is None or not pid:
        return None
    import ctypes
    from ctypes import wintypes
    found = []

    def _enum(hwnd, _param):
        if not user32.IsWindowVisible(hwnd):
            return True
        wpid = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
        if wpid.value == int(pid):
            found.append(hwnd)
        return True

    try:
        user32.EnumWindows(ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)(_enum), 0)
    except Exception:
        return None
    return found[0] if found else None


def focus_window(pid):
    user32 = _win32()
    hwnd = _window_for_pid(pid)
    if user32 is None or not hwnd:
        return False
    try:
        user32.ShowWindow(hwnd, SW_RESTORE)
        user32.SetForegroundWindow(hwnd)
        return True
    except Exception:
        return False


def minimize_window(pid):
    user32 = _win32()
    hwnd = _window_for_pid(pid)
    if user32 is None or not hwnd:
        return False
    try:
        user32.ShowWindow(hwnd, SW_MINIMIZE)
        return True
    except Exception:
        return False


def set_window_mode(pid, mode):
    """windowed / frameless / fullscreen on the servoshell window.

    Frameless cannot be toggled on a running window: it is a launch flag
    (--no-native-titlebar), so the host answers False for it and the UI asks
    for a restart. Fullscreen is a maximize on that window.
    """
    user32 = _win32()
    hwnd = _window_for_pid(pid)
    if user32 is None or not hwnd:
        return False
    try:
        if mode == 'fullscreen':
            user32.ShowWindow(hwnd, SW_MAXIMIZE)
            return True
        if mode == 'frameless':
            return False
        user32.ShowWindow(hwnd, SW_RESTORE)
        user32.SetWindowPos(hwnd, 0, 100, 100, 1280, 800, 0x0040)  # SWP_SHOWWINDOW
        return True
    except Exception:
        return False


def terminate(proc):
    """Stop the servoshell child when CoreFrame is quitting."""
    try:
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except Exception:
                proc.kill()
    except Exception:
        pass
