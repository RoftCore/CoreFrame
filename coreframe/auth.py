import os
import sys
import hashlib

from flask import request, jsonify

# These will be set by app.py after Flask init
_app = None
_LOCAL_TOKEN = None


def init_auth(app):
    global _app, _LOCAL_TOKEN
    _app = app
    _LOCAL_TOKEN = hashlib.sha256(os.urandom(32)).hexdigest()[:16]
    return _LOCAL_TOKEN


def get_token():
    return _LOCAL_TOKEN


# ── Autostart ──────────────────────────────────────────────────────

AUTOSTART_KEY = 'CoreFrame'
AUTOSTART_MODES = ('off', 'on', 'minimized')
# --autostart boots visible, --minimized is tray-only background services.
_MODE_FLAG = {'on': '--autostart', 'minimized': '--minimized'}


def _parse_autostart_value(val):
    """'"C:\\path\\CoreFrame.exe" --minimized' -> 'minimized' ('off' if unusable)."""
    p = (val or '').strip()
    if p.startswith('"'):
        p = p[1:].split('"', 1)[0]
    else:
        p = p.split()[0] if p.split() else ''
    # isfile() on quotes+args is always False, so the exe path comes out first.
    if not p or not os.path.isfile(p):
        return 'off'
    low = (val or '').lower()
    for mode in ('minimized', 'on'):
        if _MODE_FLAG[mode] in low:
            return mode
    return 'on'


def _get_autostart_mode():
    try:
        if sys.platform == 'win32':
            import winreg
            key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, r'Software\Microsoft\Windows\CurrentVersion\Run', 0, winreg.KEY_READ)
            try:
                val, _ = winreg.QueryValueEx(key, AUTOSTART_KEY)
                winreg.CloseKey(key)
                return _parse_autostart_value(val)
            except FileNotFoundError:
                winreg.CloseKey(key)
                return 'off'
        elif sys.platform == 'linux':
            path = os.path.join(os.path.expanduser('~'), '.config', 'autostart', 'coreframe.desktop')
            if not os.path.isfile(path):
                return 'off'
            with open(path, encoding='utf-8') as f:
                content = f.read()
            # Only the Exec line matters: feeding the whole [Desktop Entry] to the
            # parser made it read "[Desktop" as the path and answer 'off' forever,
            # so the menu never showed ON/MIN after setting it (Debian 13 VM).
            exec_line = ''
            for line in content.splitlines():
                if line.startswith('Exec='):
                    exec_line = line[5:].strip()
                    break
            return _parse_autostart_value(exec_line)
        return 'off'
    except Exception:
        return 'off'


def _set_autostart_mode(mode):
    mode = mode if mode in AUTOSTART_MODES else 'off'
    try:
        if sys.platform == 'win32':
            import winreg
            key = winreg.OpenKey(winreg.HKEY_CURRENT_USER, r'Software\Microsoft\Windows\CurrentVersion\Run', 0, winreg.KEY_SET_VALUE)
            if mode == 'off':
                try:
                    winreg.DeleteValue(key, AUTOSTART_KEY)
                except FileNotFoundError:
                    pass
            else:
                winreg.SetValueEx(key, AUTOSTART_KEY, 0, winreg.REG_SZ,
                                  '"{}" {}'.format(sys.executable, _MODE_FLAG[mode]))
            winreg.CloseKey(key)
            return True
        elif sys.platform == 'linux':
            autostart_dir = os.path.join(os.path.expanduser('~'), '.config', 'autostart')
            path = os.path.join(autostart_dir, 'coreframe.desktop')
            if mode == 'off':
                if os.path.isfile(path):
                    os.remove(path)
            else:
                os.makedirs(autostart_dir, exist_ok=True)
                content = (
                    '[Desktop Entry]\n'
                    'Type=Application\n'
                    'Name=CoreFrame\n'
                    'Exec={} {}\n'
                    'Terminal=false\n'
                ).format(sys.executable, _MODE_FLAG[mode])
                with open(path, 'w', encoding='utf-8') as f:
                    f.write(content)
            return True
        return False
    except Exception:
        return False


def register_auth_routes(app):
    @app.route('/api/token')
    def api_token():
        return jsonify({'token': _LOCAL_TOKEN})

    @app.route('/api/autostart', methods=['GET', 'POST'])
    def api_autostart():
        frozen = getattr(sys, 'frozen', False)
        if request.method == 'POST':
            if not frozen:
                return jsonify({'error': 'Not available', 'available': False, 'mode': 'off'}), 400
            data = request.get_json(silent=True) or {}
            mode = data.get('mode')
            if mode not in AUTOSTART_MODES:
                # No explicit mode: cycle, so a bare click still toggles.
                cur = _get_autostart_mode()
                mode = 'on' if cur == 'off' else ('minimized' if cur == 'on' else 'off')
            _set_autostart_mode(mode)
        mode = _get_autostart_mode()
        return jsonify({
            'mode': mode,
            'enabled': mode != 'off',
            'available': frozen
        })

    # The server only ever answers a local client, and the Host header is what a
    # DNS-rebinding page cannot fake: evil.example resolves to 127.0.0.1, the
    # browser then treats this server as same-origin and could read /api/token
    # and drive the API (installing an extension runs a process). A rebinding
    # request still carries `Host: evil.example`, so it dies here.
    LOCAL_HOSTS = {'127.0.0.1', 'localhost', '::1'}

    def _request_host():
        host = (request.host or '').strip().lower()
        if host.startswith('['):                 # [::1]:8420
            return host[1:host.find(']')] if ']' in host else host
        return host.rsplit(':', 1)[0] if host.count(':') == 1 else host

    @app.before_request
    def check_host():
        host = _request_host()
        if host and host not in LOCAL_HOSTS:
            return jsonify({'error': 'Invalid Host'}), 403

    @app.before_request
    def check_token():
        open_paths = ('/api/token', '/api/health', '/api/debug', '/api/debug.js',
                      '/api/blitz/call')
        if request.path.startswith('/api/') and request.path not in open_paths:
            token = request.headers.get('X-CoreFrame-Token', '')
            if token != _LOCAL_TOKEN:
                return jsonify({'error': 'Unauthorized'}), 403
