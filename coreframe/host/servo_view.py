"""CoreFrame's own Servo viewer (cfview): process, window and window modes.

`cfview.exe` is CoreFrame's minimal Servo embedder (viewer/): a winit window
with one Servo webview, no tabs, no URL bar, no servoshell. The Python host
launches it, watches it and controls its top-level window (focus, minimize,
windowed/frameless/fullscreen) with Win32, the same contract the page uses via
/api/window/*. This is the path that removes the WebView2 dependency.

Ladder in the launcher: cfview -> legacy servoshell shell -> WebView2.

Experimental viewer: a cfview built against Servo with
viewer/patches/beforeinput-data.patch applied (stock Servo 0.9.0 fires
beforeinput with data:null in contenteditable, breaking Lexical editors).
It is never bundled and never the default: it ships as a separate release
asset (cfview-servo-experimental.zip) and only users who explicitly download
it from Settings > Engine run patched Servo. When the fix lands upstream
and the pinned Servo version moves past it, this whole section, the CI job
and the asset go away. See docs/ENGINES.md.
"""
from __future__ import annotations

import ctypes
import hashlib
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
import zipfile

IS_WIN = os.name == 'nt'

# ── Experimental viewer (patched Servo, opt-in download) ────────────────
#
# The asset is versioned by the Servo it patches, not by CoreFrame, so one
# pinned build serves every CoreFrame release until the patch changes. The
# maintainer publishes the zip built by the cfview-experimental CI job under
# EXPERIMENTAL_TAG once, then pins its SHA-256 here; until the hash is
# pinned the download fails closed. Never follow "latest": the hash is the
# trust anchor, exactly as with servoshell in servo.py. The exe is not
# Authenticode-signed, so the UI must warn about SmartScreen before download.
EXPERIMENTAL_SERVO_VERSION = '0.9.0'
EXPERIMENTAL_TAG = 'viewer-experimental-servo-0.9.0-1'
EXPERIMENTAL_ASSET = 'cfview-servo-experimental.zip'
EXPERIMENTAL_URL = (
    'https://github.com/RoftCore/CoreFrame/releases/download/'
    + EXPERIMENTAL_TAG + '/' + EXPERIMENTAL_ASSET
)
# TODO(maintainer): fill from the cfview-experimental CI job output
# ("cfview-servo-experimental.zip sha256: ...") after publishing the asset
# under EXPERIMENTAL_TAG. Empty means "not published yet": no download.
EXPERIMENTAL_SHA256 = ''
EXPERIMENTAL_EXE = 'cfview.exe'


def experimental_install_dir(localappdata=None):
    localappdata = localappdata or os.environ.get('LOCALAPPDATA') or os.path.expanduser('~')
    return os.path.join(localappdata, 'CoreFrame', 'viewer', 'experimental')


def experimental_viewer_path(env=None, localappdata=None):
    """Installed experimental cfview.exe, or None. Installing is the opt-in."""
    env = os.environ if env is None else env
    localappdata = localappdata or env.get('LOCALAPPDATA') or ''
    if not localappdata:
        return None
    path = os.path.join(experimental_install_dir(localappdata), EXPERIMENTAL_EXE)
    return path if os.path.isfile(path) else None


def experimental_info(env=None, localappdata=None):
    """What the settings page needs to render the experimental download.

    The Settings UI and its route are not wired yet; this is the host-side
    contract for them (available / installed / pinned hash / SmartScreen).
    """
    path = experimental_viewer_path(env, localappdata)
    return {
        'available': bool(EXPERIMENTAL_SHA256),
        'installed': bool(path),
        'path': path or '',
        'servo_version': EXPERIMENTAL_SERVO_VERSION,
        'url': EXPERIMENTAL_URL,
        'sha256': EXPERIMENTAL_SHA256,
        'signed': False,
    }


def _sha256_file(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b''):
            digest.update(chunk)
    return digest.hexdigest()


def install_experimental_from_zip(zip_path, dest):
    """Extract the experimental viewer into `dest` after checking the hash.

    The zip is flat (cfview.exe, beforeinput-data.patch,
    README-experimental.md). Path traversal is rejected and nothing is
    extracted before the SHA-256 matches the pinned value. The binary is
    never executed during installation.
    """
    if not EXPERIMENTAL_SHA256:
        raise ValueError('experimental viewer is not published yet (no pinned hash)')
    actual = _sha256_file(zip_path)
    if actual.lower() != EXPERIMENTAL_SHA256.lower():
        raise ValueError('experimental viewer zip hash mismatch: %s' % actual)
    os.makedirs(dest, exist_ok=True)
    root = os.path.realpath(dest)
    with zipfile.ZipFile(zip_path) as zf:
        names = [m.filename.replace('\\', '/') for m in zf.infolist()]
        if EXPERIMENTAL_EXE not in names:
            raise ValueError('%s not found in the archive' % EXPERIMENTAL_EXE)
        for member, name in zip(zf.infolist(), names):
            if not name or name.endswith('/'):
                continue
            target = os.path.realpath(os.path.join(dest, name))
            if not (target == root or target.startswith(root + os.sep)):
                raise ValueError('unsafe path in archive: %s' % name)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            with zf.open(member) as src, open(target, 'wb') as out:
                shutil.copyfileobj(src, out)
    exe = os.path.join(dest, EXPERIMENTAL_EXE)
    if not os.path.isfile(exe):
        raise ValueError('extraction finished without %s' % EXPERIMENTAL_EXE)
    return exe


def download_and_install_experimental(localappdata=None, opener=None):
    """Fetch the pinned experimental viewer, verify it and unpack it.

    Mirrors servo.download_and_install: never runs the binary, never
    downloads 'latest', and a hash mismatch aborts before anything is
    written outside the temp folder.
    """
    if not EXPERIMENTAL_SHA256:
        raise ValueError('experimental viewer is not published yet (no pinned hash)')
    dest = experimental_install_dir(localappdata)
    target = os.path.join(dest, EXPERIMENTAL_EXE)
    if os.path.isfile(target):
        return target
    open_url = opener or urllib.request.urlopen
    fd, zip_path = tempfile.mkstemp(prefix='CoreFrame-cfview-experimental-', suffix='.zip')
    os.close(fd)
    try:
        with open_url(EXPERIMENTAL_URL, timeout=60) as response, open(zip_path, 'wb') as out:
            shutil.copyfileobj(response, out)
        return install_experimental_from_zip(zip_path, dest)
    finally:
        try:
            os.unlink(zip_path)
        except OSError:
            pass


def uninstall_experimental(localappdata=None):
    """Remove the experimental viewer; the bundled cfview takes over again."""
    dest = experimental_install_dir(localappdata)
    shutil.rmtree(dest, ignore_errors=True)
    return not os.path.isdir(dest)

_WS_POPUP = 0x80000000
_WS_VISIBLE = 0x10000000
_WS_OVERLAPPEDWINDOW = 0x00CF0000
_GWL_STYLE = -16

_SW_SHOW = 5
_SW_RESTORE = 9
_SW_MINIMIZE = 6

_SWP_NOZORDER = 0x0004
_SWP_NOACTIVATE = 0x0010
_SWP_SHOWWINDOW = 0x0040

_SPI_GETWORKAREA = 0x0030
_WM_CLOSE = 0x0010


def viewer_candidates(env=None):
    """Where cfview.exe may live, in priority order.

    An installed experimental viewer outranks the bundled cfview: installing
    it was an explicit opt-in, and deleting its folder opts back out. The
    env override still wins over both, for development.
    """
    env = os.environ if env is None else env
    out = []
    override = env.get('COREFRAME_VIEWER_PATH')
    if override:
        out.append(override)
    experimental = experimental_viewer_path(env)
    if experimental:
        out.append(experimental)
    here = os.path.dirname(os.path.abspath(sys.argv[0]))
    meipass = getattr(sys, '_MEIPASS', '')
    exe_dir = os.path.dirname(os.path.abspath(sys.executable)) if sys.executable else ''
    for base in (here, exe_dir, meipass):
        if base:
            out.append(os.path.join(base, 'cfview.exe'))
            # PyInstaller 6 onedir layout: binaries live in _internal/.
            out.append(os.path.join(base, '_internal', 'cfview.exe'))
            out.append(os.path.join(base, 'viewer', 'cfview.exe'))
    out.append(os.path.join(os.getcwd(), 'viewer', 'target', 'release', 'cfview.exe'))
    out.append(os.path.join(os.getcwd(), 'viewer', 'cfview.exe'))
    return out


def find_viewer(env=None):
    for path in viewer_candidates(env):
        if path and os.path.isfile(path):
            return path
    return None


_JOB_HANDLES = []


def assign_to_kill_on_close_job(proc):
    """Put a child in a job object with KILL_ON_JOB_CLOSE.

    If CoreFrame dies (even a crash or a kill, not only /api/quit), Windows
    closes the job handle and terminates the viewer/shell instead of leaving an
    orphan window. Returns True when the assignment succeeded.
    """
    if not IS_WIN or proc is None:
        return False
    try:
        handle = getattr(proc, '_handle', None)
        if not handle:
            return False
        k32 = ctypes.windll.kernel32
        from ctypes import wintypes

        class _IO_COUNTERS(ctypes.Structure):
            _fields_ = [('ReadOperationCount', ctypes.c_ulonglong),
                        ('WriteOperationCount', ctypes.c_ulonglong),
                        ('OtherOperationCount', ctypes.c_ulonglong),
                        ('ReadTransferCount', ctypes.c_ulonglong),
                        ('WriteTransferCount', ctypes.c_ulonglong),
                        ('OtherTransferCount', ctypes.c_ulonglong)]

        class _BASIC(ctypes.Structure):
            _fields_ = [('PerProcessUserTimeLimit', ctypes.c_longlong),
                        ('PerJobUserTimeLimit', ctypes.c_longlong),
                        ('LimitFlags', wintypes.DWORD),
                        ('MinimumWorkingSetSize', ctypes.c_size_t),
                        ('MaximumWorkingSetSize', ctypes.c_size_t),
                        ('ActiveProcessLimit', wintypes.DWORD),
                        ('Affinity', ctypes.c_size_t),
                        ('PriorityClass', wintypes.DWORD),
                        ('SchedulingClass', wintypes.DWORD)]

        class _EXTENDED(ctypes.Structure):
            _fields_ = [('BasicLimitInformation', _BASIC),
                        ('IoInfo', _IO_COUNTERS),
                        ('ProcessMemoryLimit', ctypes.c_size_t),
                        ('JobMemoryLimit', ctypes.c_size_t),
                        ('PeakProcessMemoryUsed', ctypes.c_size_t),
                        ('PeakJobMemoryUsed', ctypes.c_size_t)]

        k32.CreateJobObjectW.restype = ctypes.c_void_p
        k32.CreateJobObjectW.argtypes = [ctypes.c_void_p, ctypes.c_wchar_p]
        k32.SetInformationJobObject.restype = wintypes.BOOL
        k32.SetInformationJobObject.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p,
                                                wintypes.DWORD]
        k32.AssignProcessToJobObject.restype = wintypes.BOOL
        k32.AssignProcessToJobObject.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        job = k32.CreateJobObjectW(None, None)
        if not job:
            return False
        info = _EXTENDED()
        info.BasicLimitInformation.LimitFlags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if not k32.SetInformationJobObject(job, 9, ctypes.byref(info), ctypes.sizeof(info)):
            return False
        if not k32.AssignProcessToJobObject(job, ctypes.c_void_p(int(handle))):
            return False
        _JOB_HANDLES.append(job)
        return True
    except Exception:
        return False


def spawn(viewer_path, url, title='CoreFrame'):
    """Start cfview with the CoreFrame URL. Returns the Popen or None."""
    try:
        proc = subprocess.Popen(
            [viewer_path, url, title],
            cwd=os.path.dirname(viewer_path) or None,
        )
    except Exception:
        return None
    assign_to_kill_on_close_job(proc)
    return proc


def wait_for_window(pid, timeout=20.0):
    """HWND of cfview's visible top-level window (the largest one), or None."""
    if not IS_WIN or not pid:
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
        wpid = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(wpid))
        if wpid.value == int(pid):
            rc = wintypes.RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(rc))
            area = max(0, rc.right - rc.left) * max(0, rc.bottom - rc.top)
            if area > 100 * 100:
                found.append((area, hwnd))
        return True

    proc = EnumProc(cb)
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        found.clear()
        user32.EnumWindows(proc, 0)
        if found:
            found.sort(reverse=True)
            return found[0][1]
        time.sleep(0.25)
    return None


class ViewerWindow:
    """Top-level window of cfview: focus, minimize, modes, close."""

    def __init__(self, hwnd, width=1280, height=800):
        self.hwnd = hwnd
        self.width = width
        self.height = height
        self.mode = 'windowed'
        self._user32 = ctypes.windll.user32 if IS_WIN else None
        self._saved_style = None
        self._setup_protos()

    def _setup_protos(self):
        if not IS_WIN:
            return
        import ctypes
        from ctypes import wintypes
        u = self._user32
        u.GetWindowLongW.restype = ctypes.c_ssize_t
        u.GetWindowLongW.argtypes = [wintypes.HWND, ctypes.c_int]
        u.SetWindowLongW.restype = ctypes.c_ssize_t
        u.SetWindowLongW.argtypes = [wintypes.HWND, ctypes.c_int, ctypes.c_ssize_t]
        u.SetWindowPos.restype = wintypes.BOOL
        u.SetWindowPos.argtypes = [wintypes.HWND, wintypes.HWND, ctypes.c_int, ctypes.c_int,
                                   ctypes.c_int, ctypes.c_int, wintypes.UINT]
        u.GetWindowRect.restype = wintypes.BOOL
        u.GetWindowRect.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.RECT)]
        u.ShowWindow.restype = wintypes.BOOL
        u.ShowWindow.argtypes = [wintypes.HWND, ctypes.c_int]
        u.SetForegroundWindow.restype = wintypes.BOOL
        u.SetForegroundWindow.argtypes = [wintypes.HWND]
        u.PostMessageW.restype = wintypes.BOOL
        u.PostMessageW.argtypes = [wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM]
        u.SystemParametersInfoW.restype = wintypes.BOOL
        u.SystemParametersInfoW.argtypes = [wintypes.UINT, wintypes.UINT, ctypes.c_void_p, wintypes.UINT]
        u.MonitorFromWindow.restype = wintypes.HANDLE
        u.MonitorFromWindow.argtypes = [wintypes.HWND, wintypes.DWORD]
        u.GetMonitorInfoW.restype = wintypes.BOOL
        u.GetMonitorInfoW.argtypes = [wintypes.HANDLE, ctypes.c_void_p]

    def set_icon(self, icon_path):
        """Give the viewer window the CoreFrame icon (taskbar/title bar)."""
        if not (self.hwnd and self._user32 and os.path.isfile(icon_path)):
            return False
        try:
            u = self._user32
            u.LoadImageW.restype = ctypes.c_void_p
            u.LoadImageW.argtypes = [ctypes.c_void_p, ctypes.c_wchar_p, ctypes.c_uint,
                                     ctypes.c_int, ctypes.c_int, ctypes.c_uint]
            u.SendMessageW.restype = ctypes.c_ssize_t
            u.SendMessageW.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_ssize_t,
                                       ctypes.c_ssize_t]
            icon = u.LoadImageW(None, icon_path, 1, 0, 0, 0x0010)  # IMAGE_ICON, LR_LOADFROMFILE
            if not icon:
                return False
            u.SendMessageW(self.hwnd, 0x0080, 0, icon)   # WM_SETICON, ICON_SMALL
            u.SendMessageW(self.hwnd, 0x0080, 1, icon)   # WM_SETICON, ICON_BIG
            return True
        except Exception:
            return False

    def focus(self):
        if not (self.hwnd and self._user32):
            return False
        try:
            self._user32.ShowWindow(self.hwnd, _SW_RESTORE)
            self._user32.SetForegroundWindow(self.hwnd)
            return True
        except Exception:
            return False

    def minimize(self):
        if not (self.hwnd and self._user32):
            return False
        try:
            self._user32.ShowWindow(self.hwnd, _SW_MINIMIZE)
            return True
        except Exception:
            return False

    def close(self):
        if self.hwnd and self._user32:
            try:
                self._user32.PostMessageW(self.hwnd, _WM_CLOSE, 0, 0)
            except Exception:
                pass

    def set_mode(self, mode):
        """windowed / frameless / fullscreen on the viewer's own window."""
        if mode not in ('windowed', 'frameless', 'fullscreen'):
            return False
        if not (self.hwnd and self._user32):
            return False
        try:
            self._apply_mode(mode)
            self.mode = mode
            return True
        except Exception:
            return False

    def _apply_mode(self, mode):
        import ctypes
        from ctypes import wintypes
        u = self._user32
        if self._saved_style is None:
            self._saved_style = u.GetWindowLongW(self.hwnd, _GWL_STYLE)
        if mode == 'windowed':
            u.SetWindowLongW(self.hwnd, _GWL_STYLE, self._saved_style or _WS_OVERLAPPEDWINDOW)
            u.ShowWindow(self.hwnd, _SW_RESTORE)
            u.SetWindowPos(self.hwnd, 0, 120, 90, self.width, self.height,
                           _SWP_NOZORDER | _SWP_SHOWWINDOW)
            return
        u.SetWindowLongW(self.hwnd, _GWL_STYLE, _WS_POPUP | _WS_VISIBLE)
        r = wintypes.RECT()
        if mode == 'frameless':
            u.SystemParametersInfoW(_SPI_GETWORKAREA, 0, ctypes.byref(r), 0)
            rect = r
        else:
            class MONITORINFO(ctypes.Structure):
                _fields_ = [('cbSize', wintypes.DWORD), ('rcMonitor', wintypes.RECT),
                            ('rcWork', wintypes.RECT), ('dwFlags', wintypes.DWORD)]
            mon = u.MonitorFromWindow(self.hwnd, 2)  # MONITOR_DEFAULTTONEAREST
            mi = MONITORINFO()
            mi.cbSize = ctypes.sizeof(MONITORINFO)
            u.GetMonitorInfoW(mon, ctypes.byref(mi))
            rect = mi.rcMonitor
        u.SetWindowPos(self.hwnd, 0, rect.left, rect.top,
                       rect.right - rect.left, rect.bottom - rect.top,
                       _SWP_NOZORDER | _SWP_SHOWWINDOW)
