import os
import sys
import json
import faulthandler
import threading
import time
import queue as _queue
import ctypes
from ctypes import wintypes
import tempfile

# The launcher grew up on WinForms; every Win32 call is guarded so the same file
# can boot the GTK/WebKit2GTK window on Linux (the release ships that binary).
IS_WIN = sys.platform.startswith('win')
# Earliest possible boot marker: splits bootloader extraction from Python import time.
try:
    with open(os.path.join(tempfile.gettempdir(), 'cf_boot_mark.txt'), 'w') as _bf:
        _bf.write('py %.3f\n' % time.time())
except Exception:
    pass
# Child runners must never flash the bootloader splash (pyi_splash is frozen-only).
if '--ext-runner' in sys.argv:
    try:
        import pyi_splash
        pyi_splash.close()
    except Exception:
        pass

def _post_window_action(action):
    """POST /api/window/<action> to the running instance, token included.

    /api/window/focus and /api/window/palette are not auth exceptions: the
    token comes from the open /api/token handshake, as in coreframe.host.hotkey.
    """
    try:
        import urllib.request
        with urllib.request.urlopen(
                'http://127.0.0.1:8420/api/token', timeout=2) as _resp:
            _token = json.loads(_resp.read().decode()).get('token')
        if not _token:
            return False
        _req = urllib.request.Request(
            f'http://127.0.0.1:8420/api/window/{action}', method='POST',
            headers={'X-CoreFrame-Token': _token}, data=b'{}')
        with urllib.request.urlopen(_req, timeout=2) as _resp:
            return _resp.status == 200
    except Exception:
        return False

# Single instance: bring an existing server's window to the front and exit. Skipped for --ext-runner.
# With --palette the running instance is told to open the palette instead; with
# no instance running, boot continues and the palette action stays pending.
if '--ext-runner' not in sys.argv:
    try:
        import urllib.request

        def _single_instance_token():
            try:
                with urllib.request.urlopen(
                        'http://127.0.0.1:8420/api/token',
                        timeout=2) as _resp:
                    return json.loads(_resp.read().decode()).get('token')
            except Exception:
                return None

        _existing_token = _single_instance_token()
        if _existing_token and '--palette' in sys.argv:
            _post_window_action('palette')
            sys.exit(0)

        if _existing_token:
            try:
                _user32 = ctypes.windll.user32
                _kernel32 = ctypes.windll.kernel32

                def _bring_to_front(hwnd):
                    try:
                        if _user32.IsIconic(hwnd):
                            _user32.ShowWindow(hwnd, 9)  # SW_RESTORE
                        _user32.ShowWindow(hwnd, 5)  # SW_SHOW
                        _user32.SetForegroundWindow(hwnd)
                        return True
                    except Exception:
                        return False

                _brought = False
                try:
                    _hwnd = _user32.FindWindowW(None, 'CoreFrame')
                    if _hwnd:
                        _brought = _bring_to_front(_hwnd)
                except Exception:
                    pass
                if not _brought:
# Title fallback: any visible top-level window of another CoreFrame.exe (ctypes only).
                    try:
                        _found = []
                        _WINFUNCTYPE = ctypes.WINFUNCTYPE

                        @_WINFUNCTYPE(ctypes.c_bool, wintypes.HWND,
                                      wintypes.LPARAM)
                        def _enum_cb(hwnd, _param):
                            try:
                                if not _user32.IsWindowVisible(hwnd):
                                    return True
                                _pid = wintypes.DWORD()
                                _user32.GetWindowThreadProcessId(
                                    hwnd, ctypes.byref(_pid))
                                if _pid.value == os.getpid():
                                    return True
                                _hproc = _kernel32.OpenProcess(
                                    0x1000, False, _pid.value)
                                if not _hproc:
                                    return True
                                try:
                                    _buf = ctypes.create_unicode_buffer(260)
                                    _size = wintypes.DWORD(260)
                                    _kernel32.QueryFullProcessImageNameW(
                                        _hproc, 0, _buf,
                                        ctypes.byref(_size))
                                    _exe = os.path.basename(
                                        _buf.value or '')
                                finally:
                                    _kernel32.CloseHandle(_hproc)
                                if _exe.lower() == 'coreframe.exe':
                                    _found.append(hwnd)
                            except Exception:
                                pass
                            return True

                        _user32.EnumWindows(_enum_cb, 0)
                        for _hwnd in _found:
                            if _bring_to_front(_hwnd):
                                break
                    except Exception:
                        pass
            except Exception:
                pass
            sys.exit(0)
    except SystemExit:
        raise
    except Exception:
        pass

# Embedded ext_runner: GENERATED by tools/sync_ext_runner_source.py. Never edit by hand (pitfall 40).
_EXT_RUNNER_SOURCE = r'''
"""
CoreFrame Extension Runner — Subprocess-isolated Python extension executor.

Runs a Python extension in a separate OS process, communicating via JSON-RPC
over stdin/stdout. This provides true security isolation: even if the extension
bypasses Python-level restrictions, the OS process itself is constrained.

Usage:
    python ext_runner.py <config_file>

config_file is a JSON file with:
    - config: the extension config dict
    - ext_path: absolute path to the extension directory
    - restrictions: {level, data_dir, allowed_dirs, blocked_modules, network_allowed}

Security enforced at OS level:
    - File access: only paths under allowed_dirs
    - Network: socket creation blocked if not allowed
    - Subprocess: os.system/subprocess blocked if not allowed
    - Modules: dangerous modules removed from sys.modules before import
"""
import os
import sys
try:
    import orjson as json
    _USE_ORJSON = True
    def _loads(b):
        return json.loads(b)
    def _dumps(o):
        return json.dumps(o).decode()
except ImportError:
    import json
    _USE_ORJSON = False
    def _loads(b):
        return json.loads(b.decode() if isinstance(b, bytes) else b)
    def _dumps(o):
        return json.dumps(o)
import time
import importlib.util
import traceback
import threading

# ── Security Setup (before importing anything else) ────────────────

def _apply_restrictions(restrictions):
    """Apply OS-level security restrictions before loading the extension."""
    level = restrictions.get('level', 0)
    data_dir = restrictions.get('data_dir', '')
    allowed_dirs = restrictions.get('allowed_dirs', [])
    network_allowed = restrictions.get('network_allowed', False)
    subprocess_allowed = restrictions.get('subprocess_allowed', False)
    ext_path = restrictions.get('ext_path', '')

    import builtins
    import stat

    # Store original functions
    _orig_open = builtins.open
    _orig_import = builtins.__import__
    _orig_system = None
    _orig_popen = None

    # Implicit allowlist for runtime internals (exe, MEIPASS, temp, extension dir).
    _implicit_dirs = []
    # exe dir (CoreFrame.exe) and MEIPASS (frozen libs) must always be readable
    try:
        _implicit_dirs.append(os.path.dirname(os.path.abspath(sys.executable)))
    except Exception:
        pass
    _meipass = getattr(sys, '_MEIPASS', None)
    if _meipass:
        _implicit_dirs.append(os.path.abspath(_meipass))
    # Also allow extension's own dir, temp, and runner dir (set later)
    if level < 5:
        def restricted_open(*args, **kwargs):
            path = args[0] if args else kwargs.get('file', '')
            if path:
                path_str = str(path)
                norm_path = os.path.normpath(os.path.abspath(path_str))
                allowed = False
                # Check explicit allowed_dirs (handle '/' meaning any absolute path on Windows)
                for d in allowed_dirs:
                    if d in ('/', '\\', os.sep):
                        if os.path.isabs(norm_path):
                            allowed = True
                            break
                    norm_dir = os.path.normpath(os.path.abspath(d))
                    if norm_path.startswith(norm_dir + os.sep) or norm_path == norm_dir:
                        allowed = True
                        break
                # Allow implicit runtime dirs
                if not allowed:
                    for d in _implicit_dirs:
                        try:
                            nd = os.path.normpath(os.path.abspath(d))
                            if norm_path.startswith(nd + os.sep) or norm_path == nd:
                                allowed = True
                                break
                        except Exception:
                            continue
                # Allow reading the extension's own directory
                norm_ext = os.path.normpath(os.path.abspath(ext_path))
                if norm_path.startswith(norm_ext + os.sep) or norm_path == norm_ext:
                    allowed = True
                # Allow temp files (for IPC)
                tmp_dir = os.path.normpath(os.path.abspath(os.environ.get('TEMP', '')))
                if tmp_dir and norm_path.startswith(tmp_dir + os.sep):
                    allowed = True
                # Allow the ext_runner.py itself
                try:
                    runner_dir = os.path.normpath(os.path.abspath(os.path.dirname(__file__)))
                    if norm_path.startswith(runner_dir + os.sep) or norm_path == runner_dir:
                        allowed = True
                except Exception:
                    pass
                if not allowed:
                    raise PermissionError(
                        f"Security: level {level} cannot access {path_str}"
                    )
            return _orig_open(*args, **kwargs)
        builtins.open = restricted_open

    # ── Network restriction ────────────────────────────────────────
    if not network_allowed:
        import socket as _socket
        _orig_socket = _socket.socket

        class BlockedSocket:
            """Socket replacement that blocks all network operations."""
            def __init__(self, *args, **kwargs):
                raise PermissionError(
                    f"Security: level {level} cannot create network connections"
                )
        _socket.socket = BlockedSocket

        # Also block common HTTP libraries at import level
        _blocked_modules = {'urllib', 'urllib.request', 'urllib.parse',
                           'http.client', 'http.cookiejar'}
        for mod_name in _blocked_modules:
            if mod_name in sys.modules:
                del sys.modules[mod_name]

    # ── Subprocess restriction ─────────────────────────────────────
    if not subprocess_allowed:
        import os as _os
        _orig_system = _os.system
        _orig_popen = _os.popen

        def blocked_system(cmd):
            raise PermissionError(
                f"Security: level {level} cannot run os.system()"
            )
        def blocked_popen(cmd, *args, **kwargs):
            raise PermissionError(
                f"Security: level {level} cannot run os.popen()"
            )
        _os.system = blocked_system
        _os.popen = blocked_popen

        import subprocess as _subprocess
        _orig_run = _subprocess.run
        _orig_popen_class = _subprocess.Popen

        def blocked_run(*args, **kwargs):
            raise PermissionError(
                f"Security: level {level} cannot run subprocess"
            )
        class BlockedPopen:
            """Popen replacement that blocks spawning. Must be a class (not a
            function) so libraries that subclass subprocess.Popen at import
            time (e.g. yt_dlp) still import cleanly; instantiation raises."""
            def __init__(self, *args, **kwargs):
                raise PermissionError(
                    f"Security: level {level} cannot spawn subprocess"
                )
        _subprocess.run = blocked_run
        _subprocess.Popen = BlockedPopen
    else:
        # Allowed but hide console windows on Windows
        if sys.platform.startswith('win'):
            import subprocess as _subprocess
            _CREATE_NO_WINDOW = 0x08000000
            _orig_popen_init2 = _subprocess.Popen.__init__
            def _hidden_init(self, *args, **kwargs):
                kwargs['creationflags'] = kwargs.get('creationflags', 0) | _CREATE_NO_WINDOW
                # Also force STARTUPINFO to hide window if not provided
                if 'startupinfo' not in kwargs or kwargs['startupinfo'] is None:
                    si = _subprocess.STARTUPINFO()
                    si.dwFlags |= _subprocess.STARTF_USESHOWWINDOW
                    si.wShowWindow = _subprocess.SW_HIDE
                    kwargs['startupinfo'] = si
                return _orig_popen_init2(self, *args, **kwargs)
            _subprocess.Popen.__init__ = _hidden_init

    return restrictions


# ── Extension Loader ───────────────────────────────────────────────

def _load_extension(ext_path, config):
    """Import and instantiate the extension module."""
    ext_id = config.get('id', 'unknown')
    main_file = config.get('main', 'main.py')
    main_path = os.path.join(ext_path, main_file)

    if not os.path.isfile(main_path):
        raise FileNotFoundError(f"Main file not found: {main_path}")

    mod_name = f"ext_isolated_{ext_id}"
    spec = importlib.util.spec_from_file_location(mod_name, main_path)
    if spec is None or spec.loader is None:
        raise RuntimeError("Failed to create module spec")

    module = importlib.util.module_from_spec(spec)
    sys.modules[mod_name] = module
    spec.loader.exec_module(module)

    if not hasattr(module, 'Extension'):
        raise AttributeError(f"Module has no Extension class")

    return module.Extension(config)


# ── JSON-RPC Server ────────────────────────────────────────────────

def _invoke(fn, params):
    """Call an extension method, adapting to its signature."""
    try:
        import inspect
        sig = inspect.signature(fn)
        if len(sig.parameters) == 0:
            return fn()
        if params:
            return fn(params)
        try:
            return fn(params)
        except TypeError:
            return fn()
    except Exception:
        try:
            return fn(params) if params else fn()
        except TypeError:
            return fn()


def _run_rpc_loop(instance, ext_id, hb_interval=10):
    """Main JSON-RPC loop: read a request from stdin, dispatch it, write the reply."""
    import sys
    import threading
    from concurrent.futures import ThreadPoolExecutor

    _stdout_lock = threading.Lock()

    def safe_write(data):
        try:
            with _stdout_lock:
                sys.stdout.write(data)
                sys.stdout.flush()
        except (BrokenPipeError, OSError):
            # Parent process closed the pipe — we're done
            os._exit(0)

    # Bounded: a child spawning 32 threads multiplies that by every extension.
    pool = ThreadPoolExecutor(max_workers=8, thread_name_prefix='rpc')

    def reply(resp):
        safe_write(_dumps(resp) + '\n')

    def serve(rid, method, params):
        """Run one call in a worker and write its response."""
        try:
            fn = getattr(instance, method, None)
            if fn is None:
                resp = {'error': f'Unknown method: {method}', 'id': rid}
            elif not callable(fn):
                resp = {'result': fn, 'id': rid}
            else:
                resp = {'result': _invoke(fn, params), 'id': rid}
        except Exception as e:
            resp = {'error': f'{type(e).__name__}: {e}', 'id': rid}
        reply(resp)

    # Heartbeat sender
    def heartbeat_loop():
        while True:
            time.sleep(max(hb_interval, 10.0))
            try:
                safe_write(_dumps({'method': 'heartbeat'}) + '\n')
            except Exception:
                break

    hb = threading.Thread(target=heartbeat_loop, daemon=True)
    hb.start()

    try:
        for line in sys.stdin:
            if not line:
                # stdin closed — parent process is gone
                break
            line = line.strip()
            if not line:
                continue
            try:
                req = _loads(line.encode() if isinstance(line, str) else line)
            except Exception as e:
                reply({'error': f'Invalid JSON: {e}', 'id': 0})
                continue

            method = req.get('method', '')
            params = req.get('params', {})
            rid = req.get('id', 0)

            # Heartbeat from coreframe — answered inline, it must not queue
            if method == 'heartbeat':
                reply({'method': 'heartbeat', 'id': rid})
                continue

            # Trivial calls answered inline: queued behind slow work they burn their budget (pitfall 26).
            if method in ('get_config', 'get_status'):
                try:
                    fn = getattr(instance, method, None)
                    if fn is None or not callable(fn):
                        reply({'error': f'Unknown method: {method}', 'id': rid})
                    else:
                        reply({'result': _invoke(fn, params), 'id': rid})
                except Exception as e:
                    reply({'error': f'{type(e).__name__}: {e}', 'id': rid})
                continue

            # Validate method name (no private methods) before handing it to a worker
            if method.startswith('_'):
                reply({'error': f'Method not allowed: {method}', 'id': rid})
                continue

            pool.submit(serve, rid, method, params)
    except (OSError, IOError):
        # Parent process exited, pipes closed
        pass
    finally:
        # Let in-flight calls finish so no worker sits in extension code during teardown.
        pool.shutdown(wait=True)
        # on_stop runs BEFORE interpreter teardown: skipping it segfaults C extensions (pitfall 21).
        try:
            stop = getattr(instance, 'on_stop', None)
            if callable(stop):
                stop()
        except Exception:
            pass
        try:
            time.sleep(0.6)
        except Exception:
            pass


# ── Main ───────────────────────────────────────────────────────────

def main():
    # Pin the pipes to UTF-8: stdout defaults to the ANSI codepage and the parent decodes as UTF-8.
    for _stream in (sys.stdin, sys.stdout):
        try:
            _stream.reconfigure(encoding='utf-8', errors='replace')
        except (AttributeError, ValueError, OSError):
            pass

    if len(sys.argv) < 2:
        print("Usage: ext_runner.py <config_file>", file=sys.stderr)
        sys.exit(1)

    config_file = sys.argv[1]
    with open(config_file, 'r', encoding='utf-8') as f:
        params = json.load(f)

    config = params.get('config', {})
    ext_path = params.get('ext_path', '')
    restrictions = params.get('restrictions', {})
    ext_id = config.get('id', 'unknown')

    # Apply security restrictions BEFORE loading the extension
    restrictions['ext_path'] = ext_path
    _apply_restrictions(restrictions)

    # Inject coreframe config for extensions that cannot import it in subprocess/frozen mode.
    coreframe_config = params.get('coreframe_config', {})
    if coreframe_config:
        config['_coreframe'] = coreframe_config

    # Add extension path to sys.path so it can import local modules
    if ext_path not in sys.path:
        sys.path.insert(0, ext_path)

    # Add shared lib dir so extensions can find installed packages (psutil, etc.)
    shared_lib = coreframe_config.get('SHARED_LIB_DIR', '')
    if shared_lib:
        if os.path.isdir(shared_lib) and shared_lib not in sys.path:
            sys.path.insert(0, shared_lib)
        # Windows --prefix installs to Lib/site-packages
        site_pkgs = os.path.join(shared_lib, 'Lib', 'site-packages')
        if os.path.isdir(site_pkgs) and site_pkgs not in sys.path:
            sys.path.insert(0, site_pkgs)
        site_pkgs_unix = os.path.join(shared_lib, 'lib', 'python3.11', 'site-packages')
        if os.path.isdir(site_pkgs_unix) and site_pkgs_unix not in sys.path:
            sys.path.insert(0, site_pkgs_unix)

    # Helps extensions import coreframe in dev mode; does not work in a frozen exe.
    coreframe_parent = os.path.normpath(os.path.join(os.path.dirname(__file__), '..', '..'))
    if os.path.isdir(os.path.join(coreframe_parent, 'coreframe')):
        if coreframe_parent not in sys.path:
            sys.path.insert(0, coreframe_parent)

    # Load and instantiate the extension
    try:
        instance = _load_extension(ext_path, config)
    except Exception as e:
        resp = {'error': f'Extension load failed: {e}', 'id': 0,
                'traceback': traceback.format_exc()}
        try:
            sys.stdout.write(json.dumps(resp) + '\n')
            sys.stdout.flush()
        except (OSError, IOError, ValueError):
            pass
        sys.exit(1)

    # Send ready signal
    try:
        sys.stdout.write(json.dumps({'result': 'ready', 'id': 0}) + '\n')
        sys.stdout.flush()
    except (OSError, IOError, ValueError):
        sys.exit(0)

    # Run the JSON-RPC loop
    hb_interval = config.get('refresh_interval', 10000) / 1000
    try:
        _run_rpc_loop(instance, ext_id, hb_interval=hb_interval)
    except (OSError, IOError, ValueError):
        pass


if __name__ == '__main__':
    main()
'''

# Extension runner mode: checked BEFORE any heavy import, exec()ing the embedded source.
if '--ext-runner' in sys.argv:
    _runner_idx = sys.argv.index('--ext-runner')
    _config_file = sys.argv[_runner_idx + 1] if _runner_idx + 1 < len(sys.argv) else None
    if _config_file:
        sys.argv = [sys.argv[0], _config_file]
        _ns = {'__name__': 'ext_runner', '__file__': 'ext_runner.py'}
        exec(compile(_EXT_RUNNER_SOURCE, 'ext_runner.py', 'exec'), _ns)
        try:
            _ns['main']()
        except (OSError, IOError, ValueError):
            pass
        except SystemExit:
            raise
        except Exception:
            pass
    sys.exit(0)

# DPI Awareness - must be set BEFORE any WinForms/WebView2 initialization
try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)  # PROCESS_PER_MONITOR_DPI_AWARE
except Exception:
    try:
        ctypes.windll.user32.SetProcessDPIAware()  # fallback for older Windows
    except Exception:
        pass

# Early-boot helpers live in coreframe/host/, bound under their original names.
from coreframe.host import boot as _boot
from coreframe.host import diagnostics as _diag

_start_stack_dumper = lambda: _diag.start_stack_dumper(DATA_DIR_EARLY)
_start_snapshotter = lambda: _diag.start_snapshotter(DATA_DIR_EARLY)
_trace = lambda msg: _boot.trace(log, msg)
_read_mode_early = lambda: _boot.read_mode_early(os.path.join(DATA_DIR_EARLY, 'coreframe.json'))
_read_engine_early = lambda: _boot.read_engine_early(os.path.join(DATA_DIR_EARLY, 'coreframe.json'))
_read_shell_early = lambda: _boot.read_shell_early(os.path.join(DATA_DIR_EARLY, 'coreframe.json'))
load_config = lambda: _boot.load_config(CONFIG_PATH, SAVED_MODE)
save_config = lambda cfg: _boot.save_config(CONFIG_PATH, DATA_DIR, cfg)
_wait_for_server = lambda timeout=20: _boot.wait_for_server(HOST, PORT, timeout)
_splash_text = _boot.splash_text
_close_boot_splash = _boot.close_boot_splash
_destroy_splash = _boot.destroy_splash
_show_error = _boot.show_error
_ensure_persistent_runner = lambda: _boot.ensure_persistent_runner(DATA_DIR_EARLY)

# Every WinForms/pythonnet touch goes through this thread; concurrency froze the UI.
_uiq = _queue.Queue()

def _ui_worker():
    while True:
        fn = _uiq.get()
        try:
            fn()
        except Exception as e:
            try:
                _trace(f'uiq error: {e}')
            except Exception:
                pass
        finally:
            _uiq.task_done()

threading.Thread(target=_ui_worker, daemon=True, name='uiq').start()

def _post_ui(fn):
    """Fire-and-forget: run fn(serialized) on the UI worker thread."""
    _uiq.put(fn)

_already_running = False
if IS_WIN:
    kernel32 = ctypes.windll.kernel32
    kernel32.SetPriorityClass(kernel32.GetCurrentProcess(), 0x00000080)  # HIGH_PRIORITY_CLASS
    _SINGLE_INSTANCE_MUTEX = kernel32.CreateMutexW(None, False, 'CoreFrame-InstanceLock-8420')
    _already_running = bool(_SINGLE_INSTANCE_MUTEX and kernel32.GetLastError() == 183)  # ERROR_ALREADY_EXISTS
    if _SINGLE_INSTANCE_MUTEX:
        kernel32.CloseHandle(_SINGLE_INSTANCE_MUTEX)
else:
    # flock is the portable half of the mutex: the kernel drops it when the
    # process dies, so a crash never leaves a lock that blocks the next start.
    try:
        import fcntl
        _lock_path = os.path.join(tempfile.gettempdir(), 'CoreFrame-InstanceLock-8420.lock')
        _lock_file = open(_lock_path, 'a+')
        try:
            fcntl.flock(_lock_file.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            _already_running = True
    except Exception:
        _already_running = False

if _already_running:
    try:
        _close_boot_splash()
    except Exception:
        pass
    time.sleep(0.5)
    # The first instance may still be booting: retry until its server answers.
    # The token header is required; without it this POST was a silent 403.
    _action = 'palette' if '--palette' in sys.argv else 'focus'
    for _attempt in range(10):
        if _post_window_action(_action):
            break
        time.sleep(0.5)
    sys.exit(0)

# Single source of truth: coreframe/config.py, cheap because __init__ is lazy (pitfall 39).
try:
    from coreframe.config import DATA_DIR as DATA_DIR_EARLY
except Exception:
    if IS_WIN:
        _buf = ctypes.create_unicode_buffer(260)
        ctypes.windll.shell32.SHGetFolderPathW(None, 0x0005, None, 0, _buf)
        DATA_DIR_EARLY = os.path.join(_buf.value or os.path.join(os.path.expanduser('~'), 'Documents'), 'CoreFrame')
    else:
        DATA_DIR_EARLY = os.path.join(os.path.expanduser('~'), '.local', 'share', 'CoreFrame')

os.makedirs(DATA_DIR_EARLY, exist_ok=True)
_start_stack_dumper()
_start_snapshotter()


_ensure_persistent_runner()

import logging
LOG_PATH_EARLY = os.path.join(DATA_DIR_EARLY, 'coreframe.log')
logging.basicConfig(
    level=logging.INFO,
    format='%(asctime)s [%(levelname)s] %(message)s',
    handlers=[logging.FileHandler(LOG_PATH_EARLY, encoding='utf-8')],
)
log = logging.getLogger('CoreFrame')

_trace('--- launch ---')

# Flags BEFORE importing heavy modules
AUTOSTART_FLAG = '--autostart' in sys.argv or '--minimized' in sys.argv
MINIMIZED_FLAG = '--minimized' in sys.argv
# First instance with --palette: no server answered above, so the palette
# action is left pending for the page to collect once it loads.
PALETTE_FLAG = '--palette' in sys.argv
NATIVE_FLAG = '--native-shell' in sys.argv
WEB_FLAG = '--web-shell' in sys.argv
if not IS_WIN and MINIMIZED_FLAG:
    # The tray that brings a hidden window back is WinForms. On Linux a window
    # that starts hidden has no way back but a second launch, so --minimized
    # behaves like a normal autostart there.
    MINIMIZED_FLAG = False

SAVED_MODE = _read_mode_early()
# The engine is chosen before any window library is imported: with Servo the
# host never imports pywebview, so no WebView2 process can appear.
ENGINE = _read_engine_early()
if WEB_FLAG:
    ENGINE = 'webview2'
USE_SERVO = bool(IS_WIN and ENGINE == 'servo')
USE_BLITZ = bool(IS_WIN and ENGINE == 'blitz')
ACTIVE_ENGINE = 'servo' if USE_SERVO else ('blitz' if USE_BLITZ else 'webview2')
# Native Rust shell is opt-in: --native-shell, COREFRAME_SHELL=native, or
# coreframe.json {"shell": "native"}; --web-shell always forces the web shell.
NATIVE_SHELL = False
if not WEB_FLAG:
    NATIVE_SHELL = bool(NATIVE_FLAG or os.environ.get('COREFRAME_SHELL') == 'native'
                        or _read_shell_early() == 'native')
# True while the WinForms-free Win32 shell (coreframe/host/servo_shell.py) owns
# the servo window. The page disables its fullscreen trick and reports metrics.
SERVO_SHELL_ACTIVE = False

# Boot splash: the bootloader's splash.png is the only loading screen; handlers in coreframe/host/boot.py.

import urllib.request  # deferred: keep pre-splash boot minimal

HOST = '127.0.0.1'
PORT = 8420
DATA_DIR = DATA_DIR_EARLY
CONFIG_PATH = os.path.join(DATA_DIR, 'coreframe.json')

if getattr(sys, 'frozen', False):
    STATIC_DIR = os.path.join(sys._MEIPASS, 'static')
else:
    STATIC_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'static')

# The Flask import and the CLR/WinForms import each cost over a second and do not
# depend on each other, so the server boots in its own thread while this one loads
# the UI: measured 1.26 s (clr) + 1.38 s (coreframe.app) serial before.
import coreframe.extensions.bridge  # patches Popen before anything spawns
debug_mode = not getattr(sys, 'frozen', False)

def _boot_server():
    from app import start_server  # patches subprocess to hide consoles
    _trace('app imported')
    _splash_text('Loading application...')
    start_server(host=HOST, port=PORT, debug=debug_mode)

threading.Thread(target=_boot_server, daemon=True, name='flask').start()
_trace('server thread started')

def _start_hotkey_listener():
    """Global hotkey + pending --palette action, once the server answers.

    Runs on its own thread so boot never blocks on it, and every failure is
    non-fatal: the state (registered/failed/fallback) is reported through
    GET /api/settings/hotkey instead of stopping the launch.
    """
    try:
        from coreframe.host import hotkey as _hotkey
        if PALETTE_FLAG:
            # Before the wait, so the action is already pending whenever the
            # page first asks, on every engine path.
            _hotkey.set_pending('palette')
            _trace('hotkey: --palette action pending for the page')
        if not _wait_for_server(timeout=30):
            _trace('hotkey: server never answered, listener not started')
            return
        _status = _hotkey.start_listener()
        _trace(f"hotkey: {_status['combo']} state={_status['state']} "
               f"registered={_status['registered']} error={_status['error']}")
    except Exception as e:
        _trace(f'hotkey: listener failed (non-fatal): {e}')

if not NATIVE_SHELL:
    threading.Thread(target=_start_hotkey_listener, daemon=True, name='hotkey-boot').start()

if NATIVE_SHELL:
    from coreframe.host import native_shell
    _native_extra = [a for a in sys.argv[1:]
                     if a not in ('--native-shell', '--web-shell',
                                  '--autostart', '--minimized')]
    _trace(f'native: launching shell host={HOST}:{PORT} args={_native_extra}')
    if native_shell.launch(
            host=HOST, port=PORT, extra_args=_native_extra,
            wait_for_server=lambda: _wait_for_server(timeout=30),
            close_splash=_close_boot_splash, trace=_trace):
        try:
            import coreframe.app as _app_mod
            _app_mod.stop_extensions_and_park()
        except Exception as _e:
            _trace(f'native: extension cleanup failed: {_e}')
        os._exit(0)
    _trace('native: cf-native not found; falling back to the web shell')
    NATIVE_SHELL = False

# Deferred until the splash paints: initializing .NET costs ~1s of black screen.
try:
    import clr
    clr.AddReference('System.Drawing')
    clr.AddReference('System.Windows.Forms')
    from System.Drawing import Point
    from System.Windows.Forms import Timer as WinFormsTimer
except Exception:
    Point = None
    WinFormsTimer = None
_trace('clr imported')
_splash_text('Starting UI...')

# Windows 10 does not ship the WebView2 runtime. Without it pywebview dies with a
# .NET exception that says nothing to the person holding the exe, so the boot asks
# the registry first and shows one sentence plus the download link.
if IS_WIN and not USE_SERVO and not USE_BLITZ and not NATIVE_SHELL and not _boot.webview2_version():
    _trace('WebView2 runtime missing: refusing to start')
    _destroy_splash()
    _show_error(
        "CoreFrame",
        "CoreFrame needs the Microsoft Edge WebView2 Runtime.\n\n"
        "Windows 11 includes it; Windows 10 does not. Install it once from "
        "Microsoft:\n\n"
        "https://go.microsoft.com/fwlink/p/?LinkId=2124703\n\n"
        "Then start CoreFrame again.")
    sys.exit(1)

if not IS_WIN:
    # PyGObject travels inside the binary: a frozen interpreter (say 3.14) can
    # never load the system's _gi built for 3.12/3.13, which is how v1.2.5 shipped
    # a .deb that only ran on the machine that built it. The dist-packages fallback
    # stays for a bundle without gi, and the path is logged either way so support
    # can see which one answered.
    try:
        import gi as _gi_mod
        _trace('gi: %s' % (getattr(_gi_mod, '__file__', '?')))
    except Exception:
        for _cand in ('/usr/lib/python3/dist-packages',
                      '/usr/lib/python%d.%d/dist-packages' % sys.version_info[:2]):
            if os.path.isdir(_cand) and _cand not in sys.path:
                sys.path.append(_cand)
                _trace(f'gi: added {_cand} to sys.path')

    # A frozen app has no gdk-pixbuf loader configuration of its own; without this
    # GTK cannot draw a single themed icon and aborts on the first lookup. Always
    # set it when the distribution has a cache: PyInstaller's own runtime hook
    # points it at a bundled cache that contains almost nothing.
    import glob as _glob
    for _cache in _glob.glob('/usr/lib/*/gdk-pixbuf-2.0/*/loaders.cache'):
        os.environ['GDK_PIXBUF_MODULE_FILE'] = _cache
        _trace(f'gdk-pixbuf: {_cache}')
        break

    # pywebview 6.2 calls GLib.idle_add(callback, *args), the signature PyGObject
    # used for years. Newer PyGObject (3.56, GLib 2.88 distros) follows the C API
    # and wants the priority first: the old call raises "Must be number, not
    # method" inside on_load_finish, which kills the JS bridge and the `loaded`
    # event. The signature has to be probed, not assumed: calling the new order
    # on an old PyGObject registers `0` as the callback and the window never
    # maps (found in the Debian 13 VM 2026-12-13: the app logged `loaded` and
    # `reveal: done` while xwininfo said IsUnMapped).
    try:
        from gi.repository import GLib as _GLib
        _idle_add_orig = _GLib.idle_add

        def _idle_add_compat(*args, **kwargs):
            if args and callable(args[0]):
                try:
                    return _idle_add_orig(*args, **kwargs)       # callback first
                except TypeError:
                    return _idle_add_orig(0, *args, **kwargs)    # priority first
            return _idle_add_orig(*args, **kwargs)

        _GLib.idle_add = _idle_add_compat
        _trace('glib.idle_add: compat shim installed (probes the signature)')
    except Exception as _e:
        _trace(f'glib.idle_add shim skipped: {_e}')

if not IS_WIN:
    # Second layer, for a distro whose PyGObject predates a deprecated symbol:
    # list it in the override's __all__ before gi.repository loads, instead of
    # letting the assertion kill the boot.
    try:
        import importlib as _importlib
        import gi.overrides as _gio
        _orig_load_overrides = _gio.load_overrides

        def _load_overrides_tolerant(introspection_module):
            try:
                return _orig_load_overrides(introspection_module)
            except AssertionError as _err:
                if 'deprecated' not in str(_err):
                    raise
                _missing = str(_err).split(' ', 1)[0]
                _ns = introspection_module.__name__.rsplit('.', 1)[-1]
                _override = _importlib.import_module('gi.overrides.' + _ns)
                if _missing and _missing not in _override.__all__:
                    _override.__all__ = list(_override.__all__) + [_missing]
                    _trace(f'gi.overrides.{_ns}: tolerated {_missing} outside __all__')
                return _orig_load_overrides(introspection_module)

        _gio.load_overrides = _load_overrides_tolerant
    except Exception as _e:
        _trace(f'gi.overrides patch skipped: {_e}')

def _engine_snapshot():
    """What /api/engine reports: saved selection, active UI, web engine and native availability."""
    from coreframe.host import servo as _servo
    try:
        cfg = load_config()
    except Exception:
        cfg = {}
    if cfg.get('engine') == 'servo':
        saved = 'servo'
    elif cfg.get('engine') == 'blitz':
        saved = 'blitz'
    elif cfg.get('engine') == 'webview2':
        saved = 'webview2'
    else:
        saved = _boot.default_engine()
    native_available = False
    try:
        from coreframe.host import native_shell as _native
        native_available = bool(_native.find_native())
    except Exception:
        pass
    blitz_available = False
    try:
        from coreframe.host import blitz_view as _blitz
        blitz_available = bool(IS_WIN and _blitz.find_blitz(extra_roots=(DATA_DIR,)))
    except Exception:
        pass
    saved_shell = 'native' if cfg.get('shell') == 'native' else 'web'
    saved_mode = 'native' if saved_shell == 'native' else saved
    active_mode = 'native' if NATIVE_SHELL else ACTIVE_ENGINE
    info = _servo.servo_info()
    try:
        from coreframe.host import servo_view as _servo_view
        info['viewer'] = bool(_servo_view.find_viewer())
    except Exception:
        info['viewer'] = False
    info['default'] = _boot.default_engine()
    info['engine'] = saved
    info['active'] = ACTIVE_ENGINE
    info['shell'] = SERVO_SHELL_ACTIVE
    info['mode'] = saved_mode
    info['active_mode'] = active_mode
    info['shell_saved'] = saved_shell
    info['native'] = {'available': native_available}
    info['blitz'] = {'available': blitz_available}
    info['restart_required'] = (saved_mode != active_mode
                                and not (saved_mode == 'native' and not native_available)
                                and not (saved_mode == 'blitz' and not blitz_available))
    return info


def _engine_save(engine):
    cfg = load_config()
    if engine == 'native':
        try:
            from coreframe.host import native_shell as _native
            available = bool(_native.find_native())
        except Exception:
            available = False
        if not available:
            raise RuntimeError('cf-native binary not found')
        cfg['shell'] = 'native'
        save_config(cfg)
        _trace('shell selected: native (restart required)')
        return 'native'
    if engine == 'blitz':
        try:
            from coreframe.host import blitz_view as _blitz
            available = bool(IS_WIN and _blitz.find_blitz(extra_roots=(DATA_DIR,)))
        except Exception:
            available = False
        if not available:
            raise RuntimeError('cf-blitz binary not found')
        cfg.pop('shell', None)
        cfg['engine'] = 'blitz'
        save_config(cfg)
        _trace('engine selected: blitz (restart required)')
        return 'blitz'
    if engine not in ('webview2', 'servo'):
        raise ValueError('Invalid engine')
    cfg.pop('shell', None)
    cfg['engine'] = 'servo' if engine == 'servo' else 'webview2'
    save_config(cfg)
    _trace(f'engine selected: {cfg["engine"]} (restart required)')
    return cfg['engine']


def _servo_exit(code=0):
    """Stop extensions before the host exits through a Servo path.

    The WebView2 path reaches stop_extensions_and_park() in the finally around
    webview.start(); cfview and the servoshell shell exit from here, so they
    must do the same or the runner children survive as orphans (a scene-frozen
    extension that owns a low-level input hook would then stall the mouse).
    """
    try:
        import coreframe.app as _app_mod
        _app_mod.stop_extensions_and_park()
    except Exception as e:
        _trace(f'servo: extension cleanup failed: {e}')
    os._exit(code)


def _run_viewer_ui(viewer_path):
    """Open the dashboard in CoreFrame's own Servo viewer (cfview); blocks.

    Returns False only when the viewer could not start. On success it never
    returns: it exits the process after the window closes.
    """
    from coreframe.host import servo_view
    global ACTIVE_ENGINE, SERVO_SHELL_ACTIVE
    ACTIVE_ENGINE = 'servo'
    url = f'http://{HOST}:{PORT}/?mode={SAVED_MODE}'
    _trace(f'servo: launching viewer {viewer_path} mode={SAVED_MODE}')
    _close_boot_splash()
    proc = servo_view.spawn(viewer_path, url, 'CoreFrame')
    if proc is None:
        _trace('servo: cfview failed to launch')
        return False
    hwnd = servo_view.wait_for_window(proc.pid, timeout=20)
    if not hwnd:
        _trace('servo: cfview produced no window')
        try:
            proc.terminate()
        except Exception:
            pass
        return False
    win = servo_view.ViewerWindow(hwnd)
    icon = os.path.join(STATIC_DIR, 'favicon.ico')
    if os.path.isfile(icon):
        try:
            win.set_icon(icon)
        except Exception:
            pass
    win.set_mode(SAVED_MODE)
    import coreframe.app as _app_mod
    _app_mod._focus_callback = win.focus
    _app_mod._minimize_callback = win.minimize
    _app_mod._mode_callback = win.set_mode
    _app_mod._engine_get_callback = _engine_snapshot
    _app_mod._engine_set_callback = _engine_save

    def _quit():
        win.close()
        try:
            proc.wait(timeout=3)
        except Exception:
            try:
                proc.terminate()
            except Exception:
                pass
        _servo_exit(0)

    _app_mod._shutdown_callback = _quit
    SERVO_SHELL_ACTIVE = True   # host owns the window: page uses /api/window/mode
    try:
        rc = proc.wait()
    except Exception as e:
        _trace(f'servo viewer wait error: {e}')
        rc = -1
    _trace(f'servo: viewer exited rc={rc}')
    _servo_exit(0)


def _run_servo_ui(servo_path):
    """Open the dashboard in the Win32 shell around servoshell; blocks.

    Returns False only when the shell could not start (then the launcher falls
    back to WebView2). On success it never returns: it exits the process after
    the window closes.
    """
    from coreframe.host import servo_shell
    global ACTIVE_ENGINE, SERVO_SHELL_ACTIVE
    ACTIVE_ENGINE = 'servo'
    url = f'http://{HOST}:{PORT}/?mode={SAVED_MODE}'
    _trace(f'servo: launching shell {servo_path} mode={SAVED_MODE}')
    _close_boot_splash()
    icon = os.path.join(STATIC_DIR, 'favicon.ico')
    shell = servo_shell.ServoShell(
        servo_path, url, mode=SAVED_MODE, title='CoreFrame',
        icon_path=icon if os.path.isfile(icon) else '',
    )
    import coreframe.app as _app_mod
    _app_mod._focus_callback = shell.focus
    _app_mod._minimize_callback = shell.minimize
    _app_mod._mode_callback = shell.set_mode
    _app_mod._shutdown_callback = shell.close
    _app_mod._engine_get_callback = _engine_snapshot
    _app_mod._engine_set_callback = _engine_save
    SERVO_SHELL_ACTIVE = True
    try:
        started = shell.run()
    except Exception as e:
        _trace(f'servo shell error: {e}')
        started = False
    SERVO_SHELL_ACTIVE = False
    if not started:
        _trace('servo: shell could not start; falling back to WebView2')
        return False
    _trace('servo: shell closed')
    _servo_exit(0)


def _run_blitz_ui(binary):
    """Open the dashboard in the Blitz presentation shell; blocks.

    Returns False only when the binary could not start or produced no window;
    otherwise it cleans up and exits the process when the viewer closes.
    """
    from coreframe.host import blitz_view
    global ACTIVE_ENGINE
    ACTIVE_ENGINE = 'blitz'
    url = f'http://{HOST}:{PORT}/?mode={SAVED_MODE}'
    import coreframe.app as _app_mod
    while True:
        _trace(f'blitz: launching {binary} mode={SAVED_MODE}')
        _close_boot_splash()
        proc = blitz_view.spawn(binary, url)
        if proc is None:
            _trace('blitz: cf-blitz failed to launch')
            return False
        win = blitz_view.wait_window(proc, timeout=20)
        if win is None:
            _trace('blitz: cf-blitz produced no window')
            try:
                proc.terminate()
            except Exception:
                pass
            return False
        icon = os.path.join(STATIC_DIR, 'favicon.ico')
        if os.path.isfile(icon):
            try:
                win.set_icon(icon)
            except Exception:
                pass
        win.set_mode(SAVED_MODE)
        _app_mod._focus_callback = win.focus
        _app_mod._minimize_callback = win.minimize
        _app_mod._mode_callback = win.set_mode
        _app_mod._engine_get_callback = _engine_snapshot
        _app_mod._engine_set_callback = _engine_save
        reload_requested = {'value': False}

        def _reload():
            reload_requested['value'] = True
            try:
                win.close()
            except Exception:
                try:
                    proc.terminate()
                except Exception:
                    pass

        _app_mod._blitz_reload_callback = _reload

        def _quit():
            win.close()
            try:
                proc.wait(timeout=3)
            except Exception:
                try:
                    proc.terminate()
                except Exception:
                    pass
            _servo_exit(0)

        _app_mod._shutdown_callback = _quit
        try:
            rc = proc.wait()
        except Exception as e:
            _trace(f'blitz viewer wait error: {e}')
            rc = -1
        _trace(f'blitz: viewer exited rc={rc}')
        if reload_requested['value']:
            _trace('blitz: reload requested; starting a fresh viewer')
            time.sleep(0.3)
            continue
        break
    _servo_exit(0)
    return True


if USE_BLITZ:
    from coreframe.host import blitz_view as _blitz_view
    _blitz_binary = _blitz_view.find_blitz(extra_roots=(DATA_DIR,))
    if _blitz_binary:
        _run_blitz_ui(_blitz_binary)
        _trace('blitz: viewer could not start; falling back to WebView2')
    else:
        _trace('engine=blitz selected but cf-blitz was not found: falling back to WebView2')
    ENGINE = 'webview2'
    USE_BLITZ = False
    ACTIVE_ENGINE = 'webview2'


if USE_SERVO:
    # Ladder: CoreFrame's own Servo viewer (cfview) -> legacy servoshell shell
    # -> WebView2. cfview is the path that removes the WebView2 dependency.
    from coreframe.host import servo_view as _servo_view
    _viewer = _servo_view.find_viewer()
    if _viewer:
        _run_viewer_ui(_viewer)   # blocks and exits; returns False on failure
        _trace('servo: cfview could not start; trying the servoshell shell')
    else:
        _trace('servo: cfview not found; trying the servoshell shell')
    from coreframe.host import servo as _servo
    _servo_path = _servo.find_servoshell()
    if _servo_path:
        # Blocks and exits the process; returns False only if the shell failed
        # to start, which _run_servo_ui already logged.
        _run_servo_ui(_servo_path)
    else:
        _trace('engine=servo selected but neither cfview nor servoshell was found: '
               'falling back to WebView2')
    ENGINE = 'webview2'
    USE_SERVO = False
    ACTIVE_ENGINE = 'webview2'

if not USE_SERVO and not USE_BLITZ:
    import webview.util
    import webview
    _trace('webview imported')
_splash_text('Loading view...')

# Patch interop_dll_path — AV may delete MEIPASS files after extraction.
# The helper only exists in the WinForms backend, so Linux must not reach for it.
if hasattr(sys, '_MEIPASS') and hasattr(webview.util, 'interop_dll_path'):
    _orig_interop = webview.util.interop_dll_path
    def _patched_interop(dll_name):
        if dll_name in ('win-arm64', 'win-x64', 'win-x86'):
            p = os.path.join(sys._MEIPASS, 'webview', 'lib', 'runtimes', dll_name, 'native')
            if os.path.isdir(p):
                return p
        return _orig_interop(dll_name)
    webview.util.interop_dll_path = _patched_interop

# Log STA-thread init failures (kept from original boot diagnostics).
# Everything below patches pywebview's WinForms backend: on Linux the GTK backend
# has no BrowserForm and no interop DLLs, so the block is skipped wholesale.
if IS_WIN:
    import webview.platforms.winforms as _wf
    _orig_bform_init = _wf.BrowserView.BrowserForm.__init__
    def _patched_bform_init(self, window, cache_dir):
        try:
            _orig_bform_init(self, window, cache_dir)
        except Exception:
            log.exception('STA thread init failure (BrowserForm.__init__)')
            raise
    _wf.BrowserView.BrowserForm.__init__ = _patched_bform_init

    # Fix: pywebview's move() passes None for cx/cy, which ctypes rejects (pitfall 20).
    _orig_bv_move = _wf.BrowserView.BrowserForm.move
    _MOVE_CALLS = 0
    def _patched_bv_move(self, x, y):
        global _MOVE_CALLS
        _MOVE_CALLS += 1
        try:
            SWP_NOSIZE = 0x0001
            SWP_NOZORDER = 0x0004
            SWP_SHOWWINDOW = 0x0040
            scale = self._scale
            if scale != 1:
                x_phys = int(x * scale)
                y_phys = int(y * scale)
            else:
                x_phys = int(x)
                y_phys = int(y)
            handle = self.Handle.ToInt32()
            if handle == 0 or handle == -1:
                log.warning('move() called with invalid handle=%s (call #%d, xy=%s,%s)',
                            handle, _MOVE_CALLS, x, y)
                return
            ctypes.windll.user32.SetWindowPos(
                handle, None,
                x_phys, y_phys, 0, 0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_SHOWWINDOW
            )
        except Exception:
            log.exception('move() FAILED call #%d: handle=%s, xy=%s,%s, scale=%s',
                          _MOVE_CALLS,
                          getattr(self, 'Handle', 'N/A').ToInt32() if hasattr(getattr(self, 'Handle', None), 'ToInt32') else 'N/A',
                          x, y, getattr(self, '_scale', 'N/A'))
    _wf.BrowserView.BrowserForm.move = _patched_bv_move

# At login the disk thrashes: hidden mode retries, manual launches fail fast with a popup.
_server_attempts = 3 if (AUTOSTART_FLAG or MINIMIZED_FLAG) else 1
_server_timeout = 30 if (AUTOSTART_FLAG or MINIMIZED_FLAG) else 20
_server_ok = False
for _attempt in range(_server_attempts):
    if _wait_for_server(timeout=_server_timeout):
        _server_ok = True
        break
    _trace(f'server wait attempt {_attempt + 1}/{_server_attempts} timed out, retrying...')
if not _server_ok:
    _trace('server FAILED to start')
    _destroy_splash()
    if not (AUTOSTART_FLAG or MINIMIZED_FLAG):
        _show_error("CoreFrame",
            f"CoreFrame failed to start on {HOST}:{PORT}.\n\n"
            "Check the log at:\n" + os.path.join(DATA_DIR, 'coreframe.log'))
    else:
        _trace('autostart: silent exit, no popup at login')
    sys.exit(1)
_trace('server ready')
print('[BOOT] Flask ready', flush=True)
if MINIMIZED_FLAG:
    # Hidden (tray) mode: nothing else closes the splash. --autostart boots visible.
    _close_boot_splash()
else:
    _splash_text('Opening window...')

config = load_config()
mode = config.get('window_mode', SAVED_MODE)
initial_fullscreen = (mode == 'fullscreen')
initial_frameless = (mode == 'frameless')
# Live mode; _focus_impl re-asserts Maximized after minimize/restore.
_current_mode = mode

COREFRAME_BG = '#0d0d1a'

_trace(f'creating window url=.../?mode={mode} hidden={IS_WIN}')
# NEVER frameless=True at creation: it wedges WebView2 so `loaded` never fires (pitfall 23).
# The hidden boot exists to avoid a white flash on Windows. On GTK the reveal path
# (window.show() -> glib.idle_add(show_all) from a worker thread) did not map the
# window at all: the app logged `loaded` and `reveal: done` while xwininfo said
# IsUnMapped (Debian 13 VM, 2026-12-13). A visible window from the start is the
# honest option on Linux: one black frame before the page paints, and it is there.
window = webview.create_window(
    'CoreFrame',
    url=f'http://{HOST}:{PORT}/?mode={mode}',
    width=1280, height=800,
    fullscreen=initial_fullscreen,
    frameless=False,
    easy_drag=False,
    hidden=IS_WIN,
    background_color=COREFRAME_BG,
)
_trace('window object created')

# Tray icon (hidden mode only): the indicator CoreFrame runs windowless. Every path is guarded.
_tray_icon = None

def _setup_tray():
    global _tray_icon
    if not IS_WIN:
        # The tray is a WinForms NotifyIcon. Linux has no equivalent here yet;
        # --minimized still works, it just has no indicator to click.
        return
    if not (AUTOSTART_FLAG or MINIMIZED_FLAG):
        return
# CRITICAL: the tray needs its own STA thread; WinForms before webview.start() breaks it.
    try:
        import System.Threading as ST
        import System.Windows.Forms as WinForms
        import System.Drawing as Drawing

        def _tray_thread_main():
            ni_local = None
            try:
                try:
                    icon = Drawing.Icon.ExtractAssociatedIcon(sys.executable)
                except Exception:
                    icon = Drawing.SystemIcons.Application
                ni_local = WinForms.NotifyIcon()
                ni_local.Icon = icon
                ni_local.Visible = True
# AUTOSTART_FLAG is also true for --minimized, so test that one first.
                if MINIMIZED_FLAG:
                    ni_local.Text = 'CoreFrame \u2014 minimizado'
                else:
                    ni_local.Text = 'CoreFrame \u2014 inicio autom\u00e1tico activo'
                ni_local.BalloonTipTitle = 'CoreFrame'
                ni_local.BalloonTipText = 'Running in background. Double-click to open.'
                try:
                    ni_local.ShowBalloonTip(3000)
                except Exception:
                    pass

                def _tray_open(_s=None, _e=None):
                    try:
                        _post_ui(_focus_impl)
                    except Exception:
                        pass

                def _tray_exit(_s=None, _e=None):
                    try:
                        ni_local.Visible = False
                        ni_local.Dispose()
                    except Exception:
                        pass
                    # Graceful quit through the backend (stops server + extensions).
                    try:
                        import urllib.request as _urlreq
                        from coreframe.auth import get_token as _get_token
                        _req = _urlreq.Request(
                            f'http://{HOST}:{PORT}/api/quit', method='POST',
                            headers={'X-CoreFrame-Token': _get_token()},
                            data=b'{}')
                        _urlreq.urlopen(_req, timeout=10)
                    except Exception:
                        pass
                    try:
                        os._exit(0)
                    except Exception:
                        pass

                ni_local.DoubleClick += _tray_open
                menu = WinForms.ContextMenuStrip()
                mi_open = WinForms.ToolStripMenuItem('Open')
                mi_open.Click += _tray_open
                mi_exit = WinForms.ToolStripMenuItem('Exit')
                mi_exit.Click += _tray_exit
                menu.Items.Add(mi_open)
                menu.Items.Add(mi_exit)
                ni_local.ContextMenuStrip = menu
                global _tray_icon
                _tray_icon = ni_local
                _trace('tray icon ready (hidden mode)')
                WinForms.Application.Run()
            except Exception as e:
                _trace(f'tray thread failed (non-fatal): {e}')
                try:
                    if ni_local is not None:
                        ni_local.Visible = False
                        ni_local.Dispose()
                except Exception:
                    pass

        t = ST.Thread(ST.ThreadStart(_tray_thread_main))
        t.IsBackground = True
        t.SetApartmentState(ST.ApartmentState.STA)
        t.Start()
    except Exception as e:
        _trace(f'tray setup failed (non-fatal): {e}')

_setup_tray()

_shown = threading.Event()
_frameless_ok = False
# Geometry applied at boot or by the user; focus_window checks it before maximizing.
_boot_mode_applied = False

def _ui(i, WinForms, fn):
    """Run fn on the UI thread through BeginInvoke, which cannot deadlock like Invoke."""
    try:
        if i.InvokeRequired:
            i.Invoke(WinForms.MethodInvoker(fn))
        else:
            fn()
    except Exception as e:
        _trace(f'_ui error: {e}')

def _try_dark_webview_background(i):
    """Best-effort: set WebView2 control DefaultBackgroundColor to dark."""
    try:
        import System.Drawing as Drawing
        dark = Drawing.ColorTranslator.FromHtml(COREFRAME_BG)
        stack = list(i.Controls)
        while stack:
            c = stack.pop()
            try:
                if c.GetType().Name == 'WebView2':
                    c.DefaultBackgroundColor = dark
                    return True
            except Exception:
                pass
            for ch in c.Controls:
                stack.append(ch)
    except Exception:
        pass
    return False

def _on_loaded():
    """Fires when the page DOM is ready; never do work inline, pywebview awaits it."""
    if _shown.is_set():
        return
    _shown.set()
    _trace('loaded event fired — revealing (worker)')
    threading.Thread(target=_do_reveal, daemon=True, name='reveal').start()

def _apply_initial_frameless():
    """Apply frameless + maximize once, after the window is shown; safe to call again."""
    i, WinForms = None, None
    for attempt in range(10):
        i, WinForms = _get_winform()
        if i:
            break
        time.sleep(0.2)
    if not i:
        _trace('_apply_initial_frameless: form not available after 2s, skipping')
        return
    def _mutate():
        try:
            screen = WinForms.Screen.FromHandle(i.Handle)
            # Identical logic to _ui_set_mode 'frameless' branch
            i.FormBorderStyle = getattr(WinForms.FormBorderStyle, 'None')
            i.WindowState = getattr(WinForms.FormWindowState, 'Normal')
            sw, sh = screen.Bounds.Width, screen.Bounds.Height
            fw, fh = i.Width, i.Height
            if fw == 0 or fh == 0:
                fw, fh = 1280, 800
            if Point:
                i.Location = Point((sw - fw) // 2, (sh - fh) // 2)
            else:
                i.Location = WinForms.Point((sw - fw) // 2, (sh - fh) // 2)
            i.WindowState = getattr(WinForms.FormWindowState, 'Maximized')
            i.TopMost = False
            _start_frameless_taskbar_watcher(i, screen)
            global _frameless_ok, _boot_mode_applied
            _frameless_ok = True
            _boot_mode_applied = True
            _trace('initial frameless applied successfully')
        except Exception as e:
            _trace(f'initial frameless _mutate error: {e}')
    try:
        i.BeginInvoke(WinForms.MethodInvoker(_mutate))
    except Exception as e:
        _trace(f'initial frameless BeginInvoke error: {e}')

def _do_reveal():
    try:
        print('[BOOT] App rendered — revealing', flush=True)

        if MINIMIZED_FLAG:
            return  # stay hidden; focus_window will reveal later

        # Show window, then close the single boot splash.
        try:
            window.show()
        except Exception as e:
            _trace(f'show error: {e}')

        _close_boot_splash()
        _trace('reveal: done')

        # GTK ignores the creation-time fullscreen flag and never had a frameless
        # path, so the saved mode is applied once the window exists.
        if not IS_WIN and mode in ('frameless', 'fullscreen'):
            _apply_linux_mode(mode)

        # Invoke (not BeginInvoke) here: we are on a worker thread, so this blocks only it.
        if initial_frameless:
            _apply_initial_frameless()
# Safety-net: re-apply after 1s in case late layout processing overrode it.
            def _frameless_timer():
                if not _frameless_ok:
                    _apply_initial_frameless()
            threading.Timer(1.0, _frameless_timer).start()
    except Exception as e:
        _trace(f'_do_reveal exception: {e}')

window.events.loaded += _on_loaded

# WATCHDOG: `loaded` never fires with hidden+url, so force-reveal to avoid a stuck splash.
def _watchdog():
    if _shown.is_set():
        return
    _shown.set()
    _trace('WATCHDOG: loaded did not fire in 4s — forcing reveal')
# Never pop a window in minimized mode; _destroy_splash is idempotent.
    if MINIMIZED_FLAG:
        _trace('WATCHDOG: hidden mode, keeping window hidden')
        _destroy_splash()
        return
    try:
        window.show()
    except Exception:
        pass
    def _force():
        i, WinForms = _get_winform()
        if i:
# NEVER touch the STA synchronously here: it is wedged on this path (pitfall 25).
            try:
                i.BeginInvoke(WinForms.MethodInvoker(
                    lambda: _try_dark_webview_background(i)))
            except Exception:
                pass
            try:
                i.BeginInvoke(WinForms.MethodInvoker(
                    lambda: setattr(i, 'Opacity', 1.0)))
            except Exception:
                pass
        _destroy_splash()
        # Apply frameless if the app started in frameless mode
        if initial_frameless:
            _apply_initial_frameless()
            def _frameless_timer_watchdog():
                if not _frameless_ok:
                    _apply_initial_frameless()
            threading.Timer(1.0, _frameless_timer_watchdog).start()
    threading.Timer(0.2, _force).start()

threading.Timer(4.0, _watchdog).start()

_winforms_available = None
def _get_winform():
    global _winforms_available
    if _winforms_available is False:
        return None, None
    try:
        import clr
        import System.Windows.Forms as WinForms
        _winforms_available = True
        gui = window.gui
        uid = window.uid
        if not gui or not uid:
            return None, WinForms
        return gui.BrowserView.instances.get(uid), WinForms
    except Exception:
        _winforms_available = False
        return None, None

# WebView2 frees the renderer only when suspended; minimize() alone does nothing (pitfall 50).
# Suspending also stops every timer and the page's audio output, so a live extension (a lease)
# or audio still playing keeps the window awake: only the visual work stops.
from coreframe.host.renderer import leases, sleep_decision

_renderer = {'state': 'awake', 'gen': 0, 'why': ''}   # awake | pending | live | asleep


def _set_renderer_state(state, why=''):
    _renderer['state'] = state
    _renderer['why'] = why
    try:
        leases.set_state(state, why)
    except Exception as e:
        _trace(f'set renderer state: {e}')


def _webview2(i):
    """(control, CoreWebView2) or (None, None); both missing before init."""
    try:
        ctl = getattr(i, 'webview', None)
        core = ctl.CoreWebView2 if ctl is not None else None
    except Exception:
        return None, None
    return ctl, core


def _core_controller(ctl):
    """The WinForms wrapper keeps CoreWebView2Controller private; reach it by field."""
    try:
        import System.Reflection as _reflection
        field = ctl.GetType().GetField(
            '_coreWebView2Controller',
            _reflection.BindingFlags.NonPublic | _reflection.BindingFlags.Instance)
        return field.GetValue(ctl) if field is not None else None
    except Exception:
        return None


def _begin_ui(i, WinForms, fn):
    """Post to the UI thread without waiting on it (pitfall 25)."""
    try:
        if i.InvokeRequired:
            i.BeginInvoke(WinForms.MethodInvoker(fn))
        else:
            fn()
    except Exception as e:
        _trace(f'_begin_ui error: {e}')


def _renderer_asleep(i, gen):
    """Hide the controller and suspend the renderer. Must run on the UI thread."""
    if gen != _renderer['gen']:      # restored while this was queued
        return
    ctl, core = _webview2(i)
    if ctl is None or core is None:
        _set_renderer_state('awake')
        return
    try:
        controller = _core_controller(ctl)
        if controller is not None:
            controller.IsVisible = False        # TrySuspend refuses a visible WebView
        else:
            ctl.Visible = False                 # the wrapper forwards it to IsVisible
        task = core.TrySuspendAsync()
    except Exception as e:
        _trace(f'renderer asleep: {e}')
        _set_renderer_state('awake')
        return
    threading.Thread(target=_await_suspend, args=(task, gen), daemon=True,
                     name='wv2-suspend').start()


def _await_suspend(task, gen):
    """Task<bool>; suspend is best effort and may legitimately return False."""
    try:
        task.Wait(4000)
        ok = bool(task.Result) if task.IsCompleted else False
    except Exception as e:
        _trace(f'renderer suspend wait: {e}')
        ok = False
    if gen != _renderer['gen']:      # the window came back; awake already owns the state
        _trace(f'renderer suspend stale: {ok}')
        return
    _set_renderer_state('asleep' if ok else 'awake')
    try:
        leases.set_probe(suspended=ok)
    except Exception:
        pass
    _trace(f'renderer suspended: {ok}')


def _renderer_awake(i):
    """Resume the renderer and show the controller again. Must run on the UI thread."""
    _renderer['gen'] += 1           # invalidate any suspend still in flight
    ctl, core = _webview2(i)
    if ctl is None or core is None:
        return
    try:
        was_suspended = bool(core.IsSuspended)
        core.Resume()                           # harmless when it was not suspended
        controller = _core_controller(ctl)
        if controller is not None:
            controller.IsVisible = True
        else:
            ctl.Visible = True
        _set_renderer_state('awake')
        try:
            leases.set_probe(suspended=False)   # the probe must not report yesterday's sleep
        except Exception:
            pass
        if was_suspended:
            _trace('renderer awake')
    except Exception as e:
        _trace(f'renderer awake: {e}')


def _audio_state(i):
    """True/False/None (unknown). Must run on the UI thread."""
    try:
        ctl, core = _webview2(i)
        return bool(core.IsDocumentPlayingAudio) if core is not None else None
    except Exception:
        return None


def _suspend_state(i):
    """IsSuspended, or None when the SDK/property is out of reach. UI thread."""
    try:
        ctl, core = _webview2(i)
        return bool(core.IsSuspended) if core is not None else None
    except Exception:
        return None


def _window_is_minimized(i):
    try:
        return str(getattr(i, 'WindowState', '')).split('.')[-1] == 'Minimized'
    except Exception:
        return False


def _decide_on_sta(i, gen):
    """Park the renderer, or keep it awake while something is live. UI thread."""
    if gen != _renderer['gen'] or _renderer['state'] not in ('pending', 'live'):
        return
    audio = _audio_state(i)
    try:
        leases.set_probe(audio=audio, suspended=_suspend_state(i))
    except Exception:
        pass
    verdict, why = sleep_decision(leases, audio)
    if verdict == 'live':
        was_live = _renderer['state'] == 'live'
        _set_renderer_state('live', why)
        if not was_live:
            _trace(f'renderer stays awake: {why}')
            threading.Thread(target=_live_watch, args=(gen,), daemon=True,
                             name='wv2-live').start()
        return
    if not _window_is_minimized(i):   # restored while this was queued
        _set_renderer_state('awake')
        return
    _set_renderer_state('pending')
    _trace('renderer live work ended, parking')
    _renderer_asleep(i, gen)


def _evaluate(gen):
    """Ask the UI thread to decide; safe to call from any thread."""
    def _run():
        if gen != _renderer['gen']:
            return
        i, WinForms = _get_winform()
        if not i:
            _set_renderer_state('awake')
            return
        _begin_ui(i, WinForms, lambda: _decide_on_sta(i, gen))
    _post_ui(_run)


def _live_watch(gen):
    """Re-check while minimized: the last live thing is what lets the renderer sleep."""
    while gen == _renderer['gen'] and _renderer['state'] == 'live':
        time.sleep(3.0)
        if gen != _renderer['gen'] or _renderer['state'] != 'live':
            return
        _evaluate(gen)


def _on_minimized():
    if _renderer['state'] != 'awake':
        return
    _renderer['gen'] += 1
    _set_renderer_state('pending')
    _evaluate(_renderer['gen'])


def _on_window_back():
    # A restore from maximized fires `maximized`, not `restored`: hook both or the window returns blank (pitfall 52).
    if _renderer['state'] == 'awake':
        return
    _renderer['gen'] += 1            # any in-flight suspend or live check is now stale
    _set_renderer_state('awake')

    def _run():
        i, WinForms = _get_winform()
        if i:
            _begin_ui(i, WinForms, lambda: _renderer_awake(i))
    _post_ui(_run)


def _bind_window_event(name, fn):
    """pywebview exposes the same event names on every backend, but a backend
    that never emits one is not worth a crash: missing events are skipped."""
    try:
        ev = getattr(window.events, name)
        ev += fn
        return True
    except Exception as e:
        _trace(f'window event {name} unavailable: {e}')
        return False


_bind_window_event('minimized', _on_minimized)
_bind_window_event('restored', _on_window_back)
_bind_window_event('maximized', _on_window_back)


def set_window_mode(new_mode):
    """js_api entry — offload to worker; never run inline on caller thread."""
    _trace(f'api: set_window_mode {new_mode}')
    threading.Thread(target=_set_window_mode_impl, args=(new_mode,), daemon=True).start()
    return True

def _apply_linux_mode(new_mode):
    """Window modes on GTK: real decorations off, real fullscreen, real restore.

    The generic fallback (restore+resize / maximize) left frameless and fullscreen
    as "fills the screen with borders": maximize is not fullscreen and never
    removes the title bar. The GTK window lives in pywebview's BrowserView.
    """
    try:
        import webview.platforms.gtk as _gtk
        bv = _gtk.BrowserView.instances.get(getattr(window, 'uid', None))
        win = bv.window if bv is not None else None
    except Exception as e:
        _trace(f'linux mode: no gtk backend ({e})')
        return
    if win is None:
        _trace('linux mode: no BrowserView for this uid')
        return

    def _do():
        try:
            if new_mode == 'fullscreen':
                win.set_decorated(True)
                win.unmaximize()
                win.fullscreen()
            elif new_mode == 'frameless':
                win.unfullscreen()
                win.set_decorated(False)
                win.unmaximize()
                win.maximize()
            else:
                win.unfullscreen()
                win.set_decorated(True)
                win.unmaximize()
                win.resize(1280, 800)
            _trace(f'linux mode applied: {new_mode}')
        except Exception as e:
            _trace(f'linux mode error: {e}')

    try:
        from gi.repository import GLib as _GLibMode
        _GLibMode.idle_add(_do)
    except Exception:
        _do()


def _set_window_mode_impl(new_mode):
    cfg = load_config()
    cfg['window_mode'] = new_mode
    save_config(cfg)
    global _boot_mode_applied, _current_mode
    _boot_mode_applied = True  # manual control wins over any later boot apply
    _current_mode = new_mode
    i, WinForms = _get_winform()
    if not i:
        # No winforms (non-fallback envs): approximate with pywebview window API
        if not IS_WIN:
            _apply_linux_mode(new_mode)
            return
        try:
            if new_mode == 'windowed':
                window.restore(); window.resize(1280, 800)
            else:
                window.maximize()
        except Exception as e:
            _trace(f'set_window_mode fallback error: {e}')
        return

    def _apply():
        try:
            _ui_set_mode(i, WinForms, new_mode)
        except Exception as e:
            _trace(f'_ui_set_mode error: {e}')

    # Serialize through the UI worker — never race other WinForms touches
    _post_ui(_apply)

def _ui_set_mode(i, WinForms, new_mode):
    """Apply a window mode on the serialized uiq worker, marshaling every form mutation."""
    def _mutate():
        try:
            screen = WinForms.Screen.FromHandle(i.Handle)
            if new_mode == 'fullscreen':
                i.FormBorderStyle = getattr(WinForms.FormBorderStyle, 'None')
                i.WindowState = getattr(WinForms.FormWindowState, 'Maximized')
                i.Bounds = screen.Bounds
                i.TopMost = True
            elif new_mode == 'frameless':
                i.FormBorderStyle = getattr(WinForms.FormBorderStyle, 'None')
                # Explicit centering for frameless: set Normal first, then center, then Maximized
                i.WindowState = getattr(WinForms.FormWindowState, 'Normal')
                sw, sh = screen.Bounds.Width, screen.Bounds.Height
                fw, fh = i.Width, i.Height
                if fw == 0 or fh == 0:
                    fw, fh = 1280, 800
                if Point:
                    i.Location = Point((sw - fw) // 2, (sh - fh) // 2)
                else:
                    i.Location = WinForms.Point((sw - fw) // 2, (sh - fh) // 2)
                i.WindowState = getattr(WinForms.FormWindowState, 'Maximized')
                i.TopMost = False
                # Start timer to auto-adjust for auto-hidden taskbar
                _start_frameless_taskbar_watcher(i, screen)
            else:
                # windowed: restore normal border, normal state, and reasonable size
                i.FormBorderStyle = WinForms.FormBorderStyle.Sizable
                i.WindowState = getattr(WinForms.FormWindowState, 'Normal')
                i.TopMost = False
                i.Size = WinForms.Size(1280, 800)
                sw, sh = screen.Bounds.Width, screen.Bounds.Height
                if Point:
                    i.Location = Point((sw - 1280) // 2, (sh - 800) // 2)
                else:
                    i.Location = WinForms.Point((sw - 1280) // 2, (sh - 800) // 2)
        except Exception as e:
            try:
                _trace(f'_mutate error: {e}')
            except Exception:
                pass

    try:
        i.BeginInvoke(WinForms.MethodInvoker(_mutate))
    except Exception as e:
        try:
            _trace(f'BeginInvoke error: {e}')
        except Exception:
            pass

def _start_frameless_taskbar_watcher(i, screen):
    """Periodic timer to re-adjust frameless bounds when taskbar auto-hides/shows."""
    try:
        last_wa = screen.WorkingArea
        def _check():
            nonlocal last_wa
            try:
                if not i.IsHandleCreated or i.IsDisposed:
                    return
                current_wa = screen.WorkingArea
                if current_wa != last_wa:
                    last_wa = current_wa
                    # Re-apply bounds to match new WorkingArea
                    if current_wa == screen.Bounds:
                        # Taskbar hidden → full screen
                        i.Bounds = screen.Bounds
                    else:
                        # Taskbar visible → leave space
                        i.Bounds = current_wa
            except Exception:
                pass
        timer = WinFormsTimer() if WinFormsTimer else System.Windows.Forms.Timer()
        timer.Interval = 1000  # check every 1s
        timer.Tick += lambda s, e: _check()
        timer.Start()
    except Exception:
        pass

def minimize_window():
    _trace('api: minimize_window')
    _post_ui(lambda: _safe(lambda: window.minimize()))
    return True

def focus_window():
    _trace('api: focus_window')
    _post_ui(_focus_impl)
    return True

def _safe(fn):
    try:
        fn()
    except Exception as e:
        _trace(f'_safe error: {e}')

def _focus_impl():
    try:
        i, WinForms = _get_winform()
        if not i:
            window.show()
            return
        def _do():
            try:
                _renderer_awake(i)   # a tray open may be the first thing after a sleep
# Hidden/autostart windows need an explicit show: BringToFront never unhides them.
                try:
                    i.Show()
                except Exception:
                    pass
                if i.WindowState == getattr(WinForms.FormWindowState, 'Minimized'):
                    i.WindowState = getattr(WinForms.FormWindowState, 'Normal')
                i.Opacity = 1.0
                i.BringToFront()
                i.TopMost = True; i.TopMost = False
                i.Focus()
# First reveal from hidden/autostart skipped the boot geometry step: apply it once.
                global _boot_mode_applied
                if not _boot_mode_applied and (initial_frameless or initial_fullscreen):
                    _boot_mode_applied = True
                    if initial_frameless:
                        _apply_initial_frameless()
                    else:
                        try:
                            _ui_set_mode(i, WinForms, 'fullscreen')
                        except Exception as _e:
                            _trace(f'focus initial fullscreen error: {_e}')
# Minimize/restore resets WindowState to Normal: re-assert the mode on the UI thread.
                try:
                    _cm = globals().get('_current_mode', '')
                    if _cm == 'fullscreen':
                        i.TopMost = True
                    if _cm in ('frameless', 'fullscreen'):
                        if i.WindowState != getattr(WinForms.FormWindowState, 'Maximized'):
                            i.WindowState = getattr(WinForms.FormWindowState, 'Maximized')
                except Exception as _e2:
                    _trace(f'focus ensure-maximized error: {_e2}')
            except Exception as e:
                _trace(f'focus _do error: {e}')
        # We're already on the serialized UI worker → direct call, no Invoke
        if i.InvokeRequired:
            i.Invoke(WinForms.MethodInvoker(_do))
        else:
            _do()
    except Exception as e:
        _trace(f'focus impl error: {e}')

window.expose(set_window_mode, minimize_window, focus_window)

import coreframe.app as _app_mod
def _shutdown():
    try:
        window.destroy()
    except Exception:
        os._exit(0)
_app_mod._shutdown_callback = _shutdown
# /api/window/focus reaches the host through this hook: a suspended renderer cannot run the JS relay, and that route is also the second-instance handshake.
_app_mod._focus_callback = lambda: _post_ui(_focus_impl)
_app_mod._minimize_callback = minimize_window
_app_mod._mode_callback = set_window_mode
_app_mod._engine_get_callback = _engine_snapshot
_app_mod._engine_set_callback = _engine_save

print('[BOOT] Calling webview.start...', flush=True)
_trace('calling webview.start')
try:
    # edgechromium on Windows; on Linux pywebview's GTK backend drives the
    # WebKit2GTK window (the README's apt/dnf/pacman step installs it).
    webview.start(gui=('edgechromium' if IS_WIN else 'gtk'), private_mode=False)
    _trace('webview.start returned')
except Exception as e:
    _trace(f'webview.start exception: {e}')
    log.exception('webview.start failed')
    raise
finally:
    try:
        _app_mod.stop_extensions_and_park()
    except Exception:
        pass
