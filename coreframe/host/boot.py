"""Early-boot helpers for the launcher: config, splash, server wait, runner extract.

These run before the window exists and must not import webview or Flask.
Bodies are moved verbatim from run_coreframe.pyw; paths arrive as arguments.
"""
import json
import os
import sys
import time

_splash_closed = False


def trace(log, msg):
    log.info('[boot] %s', msg)


def read_mode_early(config_path):
    try:
        with open(config_path, encoding='utf-8-sig') as f:
            return json.load(f).get('window_mode', 'windowed')
    except Exception:
        return 'windowed'


def default_engine():
    """Primary renderer when no engine is saved: WebView2/pywebview.

    Servo (cfview) stays available as an explicit `engine=servo` choice; it
    runs as its own child process and Servo 0.9.0 still cannot type in Lexical
    contenteditable editors such as DSH web without the patched experimental
    viewer, so it is not the default.
    """
    return 'webview2'


def read_engine_early(config_path):
    """Saved engine or the platform default; read before any window library loads."""
    value = None
    try:
        with open(config_path, encoding='utf-8-sig') as f:
            value = json.load(f).get('engine')
    except Exception:
        value = None
    if value not in ('servo', 'webview2'):
        return default_engine()
    return value


def read_shell_early(config_path):
    """Presentation shell for this launch: 'native' or 'web' (default)."""
    try:
        with open(config_path, encoding='utf-8-sig') as f:
            value = json.load(f).get('shell', 'web')
    except Exception:
        return 'web'
    return 'native' if value == 'native' else 'web'


def load_config(config_path, saved_mode):
    try:
        with open(config_path, encoding='utf-8-sig') as f:
            return json.load(f)
    except Exception:
        return {'window_mode': saved_mode}


def save_config(config_path, data_dir, cfg):
    os.makedirs(data_dir, exist_ok=True)
    with open(config_path, 'w', encoding='utf-8') as f:
        json.dump(cfg, f, indent=2)


def splash_text(msg):
    """Push a status line to the boot splash. Silent no-op in dev mode."""
    if not sys.platform.startswith('win'):
        # pyi_splash exists in the frozen bundle on every platform, but only the
        # Windows build creates the IPC channel: importing it on Linux prints a
        # KeyError('_PYI_SPLASH_IPC') into the log for a splash that is not there.
        return
    try:
        import pyi_splash
        pyi_splash.update_text(msg)
    except Exception:
        pass


def close_boot_splash():
    """Close the boot splash exactly once. Safe to call from anywhere."""
    global _splash_closed
    if _splash_closed:
        return
    _splash_closed = True
    if not sys.platform.startswith('win'):
        return
    try:
        import pyi_splash
        pyi_splash.close()
    except Exception:
        pass


def destroy_splash():
    # Legacy name kept for existing call sites (reveal, watchdog, errors).
    close_boot_splash()


def wait_for_server(host, port, timeout=20):
    import urllib.request  # deferred: it drags email and http.client onto the pre-window path
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            r = urllib.request.urlopen(f'http://{host}:{port}/api/health', timeout=1)
            if r.status == 200:
                return True
        except Exception:
            pass
        time.sleep(0.08)
    return False


def webview2_version():
    """Installed Evergreen WebView2 runtime version, or '' when it is missing.

    Windows 11 ships it; Windows 10 does not, and pywebview's failure without it
    is a .NET exception nobody can act on. The runtime registers itself under the
    EdgeUpdate clients key with a `pv` value: machine-wide installs land under the
    WOW6432Node view (and HKCU for per-user ones), so both are checked.
    """
    if not sys.platform.startswith('win'):
        return ''
    try:
        import winreg
    except Exception:
        return ''
    guid = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    machine = r'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients'
    machine32 = r'SOFTWARE\Microsoft\EdgeUpdate\Clients'
    paths = (machine + '\\' + guid, machine32 + '\\' + guid)
    for root in (winreg.HKEY_LOCAL_MACHINE, winreg.HKEY_CURRENT_USER):
        for path in paths:
            try:
                with winreg.OpenKey(root, path) as key:
                    version, _ = winreg.QueryValueEx(key, 'pv')
                version = str(version or '').strip()
                if version and version != '0.0.0.0':
                    return version
            except OSError:
                continue
    return ''


def show_error(title, msg):
    try:
        import ctypes
        ctypes.windll.user32.MessageBoxW(0, msg, title, 0x10)
    except Exception:
        pass


def ensure_persistent_runner(data_dir):
    """Extract runner.zip into DATA_DIR once, guarded by a size-mtime stamp."""
    import shutil  # deferred: zipfile and shutil are only needed on the boot that unpacks
    import zipfile
    try:
        if '--ext-runner' in sys.argv or not getattr(sys, 'frozen', False):
            return
        meipass = getattr(sys, '_MEIPASS', None)
        if not meipass:
            return
        zpath = os.path.join(meipass, 'runner.zip')
        if not os.path.isfile(zpath):
            return
        dest = os.path.join(data_dir, 'bin', 'runner')
        stamp = os.path.join(dest, 'runner.stamp')
        sig = '%d-%d' % (os.path.getsize(zpath), int(os.path.getmtime(zpath)))
        try:
            if os.path.isfile(stamp) and open(stamp, encoding='utf-8').read().strip() == sig \
                    and os.path.isfile(os.path.join(dest, 'CoreFrame.exe')):
                return
        except Exception:
            pass
        tmp = dest + '.new'
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp, exist_ok=True)
        with zipfile.ZipFile(zpath) as z:
            z.extractall(tmp)
        cur = dest + '.old'
        shutil.rmtree(cur, ignore_errors=True)
        if os.path.isdir(dest):
            os.rename(dest, cur)
        os.rename(tmp, dest)
        shutil.rmtree(cur, ignore_errors=True)
        with open(stamp, 'w', encoding='utf-8') as f:
            f.write(sig)
    except Exception:
        pass
