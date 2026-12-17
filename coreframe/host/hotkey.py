"""Global hotkey (default Alt+Space) that wakes CoreFrame and opens the palette.

Host-side only: no Flask, no webview, no new dependencies. Windows registers
through RegisterHotKey, Linux X11 through XGrabKey (both via ctypes), and
Wayland falls back to a compositor shortcut running `coreframe --palette`.
A press POSTs /api/window/palette with the local token fetched from
/api/token, the same handshake the second-instance path uses; the palette
routes are not auth exceptions.
"""
import ctypes
import json
import logging
import os
import sys
import threading
import time
import urllib.request

log = logging.getLogger('CoreFrame')

DEFAULT_COMBO = 'alt+space'
PENDING_TTL_SECONDS = 120
_MOD_ORDER = ('ctrl', 'alt', 'shift', 'win')
_MOD_ALIASES = {'ctrl': 'ctrl', 'control': 'ctrl', 'alt': 'alt', 'shift': 'shift',
                'win': 'win', 'super': 'win', 'meta': 'win', 'cmd': 'win'}
_KEY_ALIASES = {'space': 'space', 'grave': 'grave', 'backtick': 'grave', '`': 'grave',
                'tab': 'tab', 'enter': 'enter', 'return': 'enter',
                'esc': 'escape', 'escape': 'escape'}
_WIN_MODS = {'alt': 0x0001, 'ctrl': 0x0002, 'shift': 0x0004, 'win': 0x0008}
_WIN_KEYS = {'space': 0x20, 'grave': 0xC0, 'tab': 0x09, 'enter': 0x0D, 'escape': 0x1B}
_X11_MODS = {'shift': 1, 'ctrl': 4, 'alt': 8, 'win': 64}
_X11_KEYS = {'space': 0x20, 'grave': 0x60, 'tab': 0xFF09, 'enter': 0xFF0D, 'escape': 0xFF1B}


def parse_combo(combo):
    """'ctrl+alt+space' -> (frozenset of modifiers, key); ValueError if unusable."""
    if not isinstance(combo, str) or not combo.strip():
        raise ValueError('Hotkey combo must be a non-empty string')
    mods, key = [], None
    for part in combo.lower().split('+'):
        part = part.strip()
        if part in _MOD_ALIASES:
            mod = _MOD_ALIASES[part]
            if mod in mods:
                raise ValueError(f'Duplicate modifier in hotkey combo: {combo!r}')
            mods.append(mod)
        elif part in _KEY_ALIASES or (len(part) == 1 and part.isalnum()) or \
                (len(part) > 1 and part[0] == 'f' and part[1:].isdigit()
                 and 1 <= int(part[1:]) <= 12):
            if key is not None:
                raise ValueError(f'Hotkey combo has two keys: {combo!r}')
            key = _KEY_ALIASES.get(part, part)
        else:
            raise ValueError(f'Unknown key in hotkey combo: {part!r}')
    if not mods:
        raise ValueError('Hotkey combo needs at least one modifier (ctrl/alt/shift/win)')
    if key is None:
        raise ValueError(f'Hotkey combo has no key: {combo!r}')
    return frozenset(mods), key


def normalize_combo(combo):
    mods, key = parse_combo(combo)
    return '+'.join([m for m in _MOD_ORDER if m in mods] + [key])


def windows_codes(mods, key):
    """(RegisterHotKey modifier mask without MOD_NOREPEAT, virtual-key code)."""
    mask = 0
    for mod in mods:
        mask |= _WIN_MODS[mod]
    if key in _WIN_KEYS:
        vk = _WIN_KEYS[key]
    elif key[0] == 'f' and len(key) > 1:
        vk = 0x70 + int(key[1:]) - 1
    else:
        vk = ord(key.upper())
    return mask, vk


def x11_codes(mods, key):
    """(XGrabKey modifier mask, keysym)."""
    mask = 0
    for mod in mods:
        mask |= _X11_MODS[mod]
    if key in _X11_KEYS:
        keysym = _X11_KEYS[key]
    elif key[0] == 'f' and len(key) > 1:
        keysym = 0xFFBE + int(key[1:]) - 1
    else:
        keysym = ord(key)
    return mask, keysym


def _config_path(path=None):
    if path:
        return path
    from coreframe import config
    return os.path.join(config.DATA_DIR, 'coreframe.json')


def load_settings(path=None):
    """Hotkey settings from DATA_DIR/coreframe.json, with defaults."""
    settings = {'enabled': True, 'combo': DEFAULT_COMBO, 'error': None}
    try:
        with open(_config_path(path), encoding='utf-8-sig') as handle:
            raw = json.load(handle).get('hotkey')
    except Exception:
        return settings
    if not isinstance(raw, dict):
        return settings
    if isinstance(raw.get('enabled'), bool):
        settings['enabled'] = raw['enabled']
    if isinstance(raw.get('combo'), str):
        try:
            settings['combo'] = normalize_combo(raw['combo'])
        except ValueError as exc:
            settings['combo'] = raw['combo']
            settings['error'] = str(exc)
    return settings


def save_settings(enabled, combo, path=None):
    """Persist the hotkey key, preserving every other coreframe.json setting."""
    combo = normalize_combo(combo)
    target = _config_path(path)
    try:
        with open(target, encoding='utf-8-sig') as handle:
            data = json.load(handle)
        if not isinstance(data, dict):
            data = {}
    except Exception:
        data = {}
    data['hotkey'] = {'enabled': bool(enabled), 'combo': combo}
    os.makedirs(os.path.dirname(os.path.abspath(target)), exist_ok=True)
    tmp = target + '.tmp'
    with open(tmp, 'w', encoding='utf-8') as handle:
        json.dump(data, handle, indent=2)
    os.replace(tmp, target)
    return {'enabled': bool(enabled), 'combo': combo}


def platform_name(platform=None):
    platform = platform or sys.platform
    if platform.startswith('win'):
        return 'windows'
    if platform.startswith('linux'):
        return 'linux'
    return 'other'


def linux_session(env=None):
    """'wayland', 'x11' or 'none'. XWayland counts as Wayland: a grab there
    never sees keys typed into native Wayland windows."""
    env = os.environ if env is None else env
    if env.get('WAYLAND_DISPLAY') or env.get('XDG_SESSION_TYPE') == 'wayland':
        return 'wayland'
    return 'x11' if env.get('DISPLAY') else 'none'


def fallback_instructions(combo=DEFAULT_COMBO):
    return (
        'Bind a custom shortcut in your compositor to run: coreframe --palette '
        f'(suggested combo: {combo}). GNOME: Settings > Keyboard > Custom Shortcuts. '
        'KDE: System Settings > Shortcuts > Custom Shortcuts. '
        'sway: bindsym Mod1+space exec coreframe --palette. '
        'Hyprland: bind = ALT, space, exec, coreframe --palette.'
    )


# ── Pending action (first-instance --palette, suspended renderer) ──────────

_pending = None
_pending_lock = threading.Lock()


def set_pending(action='palette'):
    global _pending
    with _pending_lock:
        _pending = {'action': action, 'timestamp': time.time()}
    return dict(_pending)


def take_pending(max_age=PENDING_TTL_SECONDS):
    """Return and clear the pending action, or None when absent or stale."""
    global _pending
    with _pending_lock:
        pending, _pending = _pending, None
    if pending and time.time() - pending['timestamp'] <= max_age:
        return pending
    return None


def clear_pending():
    global _pending
    with _pending_lock:
        _pending = None


def post_window_action(action='palette', port=8420, timeout=2.0):
    """POST /api/window/<action> with the token from /api/token. Never raises."""
    if action not in ('palette', 'focus'):
        return False
    try:
        with urllib.request.urlopen(f'http://127.0.0.1:{port}/api/token',
                                    timeout=timeout) as resp:
            token = json.loads(resp.read().decode()).get('token')
        if not token:
            return False
        req = urllib.request.Request(
            f'http://127.0.0.1:{port}/api/window/{action}', method='POST',
            headers={'X-CoreFrame-Token': token}, data=b'{}')
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            return resp.status == 200
    except Exception as exc:
        log.warning('hotkey: POST /api/window/%s failed: %s', action, exc)
        return False


def post_palette(port=8420, timeout=2.0):
    return post_window_action('palette', port=port, timeout=timeout)


# ── Listener ────────────────────────────────────────────────────────────────

_lock = threading.Lock()
_state = {'state': 'not_started', 'registered': False, 'error': None}
_started = False
_thread = None
_stop_event = None
_thread_id = None
_on_press = None
_generation = 0
_ready = threading.Event()


def _set_state(generation, state, registered=False, error=None):
    with _lock:
        if generation != _generation:
            return
        _state.update(state=state, registered=registered, error=error)
    if state in ('registered', 'failed', 'fallback', 'disabled', 'unsupported'):
        _ready.set()
    log.info('hotkey: state=%s registered=%s error=%s', state, registered, error)


def status(path=None, platform=None, env=None):
    settings = load_settings(path)
    name = platform_name(platform)
    with _lock:
        state = dict(_state)
    if not settings['enabled']:
        state.update(state='disabled', registered=False)
    elif settings['error']:
        state.update(state='failed', registered=False, error=settings['error'])
    elif state['state'] == 'not_started' and name == 'linux' \
            and linux_session(env) != 'x11':
        state.update(state='fallback', registered=False)
    instructions = ''
    if name == 'linux':
        instructions = fallback_instructions(settings['combo'])
    elif state['state'] == 'failed':
        instructions = ('The combo may already be taken by another app; pick another '
                        'combo, or run CoreFrame with --palette from a shortcut tool.')
    return {
        'enabled': settings['enabled'],
        'combo': settings['combo'],
        'platform': name,
        'registered': bool(state['registered']),
        'state': state['state'],
        'error': state['error'],
        'fallback_instructions': instructions,
    }


def _fire():
    callback = _on_press or post_palette
    def run():
        try:
            callback()
        except Exception as exc:
            log.warning('hotkey: press handler failed: %s', exc)
    threading.Thread(target=run, daemon=True, name='hotkey-press').start()


def _windows_loop(generation, mods, key, stop_event):
    global _thread_id
    from ctypes import wintypes
    user32 = ctypes.windll.user32
    kernel32 = ctypes.windll.kernel32
    user32.RegisterHotKey.restype = ctypes.c_bool
    user32.RegisterHotKey.argtypes = [ctypes.c_void_p, ctypes.c_int,
                                      ctypes.c_uint, ctypes.c_uint]
    user32.GetMessageW.restype = ctypes.c_int
    user32.GetMessageW.argtypes = [ctypes.c_void_p, ctypes.c_void_p,
                                   ctypes.c_uint, ctypes.c_uint]
    with _lock:
        if generation == _generation:
            _thread_id = kernel32.GetCurrentThreadId()
    mask, vk = windows_codes(mods, key)
    if not user32.RegisterHotKey(None, 1, mask | 0x4000, vk):  # MOD_NOREPEAT
        err = kernel32.GetLastError()
        _set_state(generation, 'failed', error=(
            f'RegisterHotKey failed (error {err}); the combo is probably '
            'already registered by another app'))
        return
    _set_state(generation, 'registered', registered=True)
    try:
        msg = wintypes.MSG()
        while not stop_event.is_set():
            result = user32.GetMessageW(ctypes.byref(msg), None, 0, 0)
            if result <= 0:
                break
            if msg.message == 0x0312:  # WM_HOTKEY
                _fire()
    finally:
        user32.UnregisterHotKey(None, 1)
        with _lock:
            if generation == _generation:
                _state['registered'] = False


class _XKeyEvent(ctypes.Structure):
    _fields_ = [('type', ctypes.c_int), ('serial', ctypes.c_ulong),
                ('send_event', ctypes.c_int), ('display', ctypes.c_void_p),
                ('window', ctypes.c_ulong), ('root', ctypes.c_ulong),
                ('subwindow', ctypes.c_ulong), ('time', ctypes.c_ulong),
                ('x', ctypes.c_int), ('y', ctypes.c_int),
                ('x_root', ctypes.c_int), ('y_root', ctypes.c_int),
                ('state', ctypes.c_uint), ('keycode', ctypes.c_uint),
                ('same_screen', ctypes.c_int)]


def _x11_loop(generation, mods, key, stop_event):
    import select
    try:
        lib = ctypes.CDLL('libX11.so.6')
    except OSError:
        try:
            lib = ctypes.CDLL('libX11.so')
        except OSError as exc:
            _set_state(generation, 'fallback', error=f'libX11 unavailable: {exc}')
            return
    lib.XOpenDisplay.restype = ctypes.c_void_p
    lib.XOpenDisplay.argtypes = [ctypes.c_char_p]
    lib.XRootWindow.restype = ctypes.c_ulong
    lib.XRootWindow.argtypes = [ctypes.c_void_p, ctypes.c_int]
    lib.XDefaultScreen.restype = ctypes.c_int
    lib.XDefaultScreen.argtypes = [ctypes.c_void_p]
    lib.XKeysymToKeycode.restype = ctypes.c_ubyte
    lib.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    lib.XSetErrorHandler.restype = ctypes.c_void_p
    lib.XSetErrorHandler.argtypes = [ctypes.c_void_p]
    # Every signature is declared: without argtypes ctypes truncates the
    # Display pointer to a C int and XGrabKey segfaults (measured under Xvfb).
    lib.XGrabKey.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_uint,
                             ctypes.c_ulong, ctypes.c_bool, ctypes.c_int, ctypes.c_int]
    lib.XUngrabKey.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_uint,
                               ctypes.c_ulong]
    lib.XSelectInput.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_long]
    lib.XSync.argtypes = [ctypes.c_void_p, ctypes.c_bool]
    lib.XCloseDisplay.argtypes = [ctypes.c_void_p]
    lib.XConnectionNumber.restype = ctypes.c_int
    lib.XConnectionNumber.argtypes = [ctypes.c_void_p]
    lib.XPending.restype = ctypes.c_int
    lib.XPending.argtypes = [ctypes.c_void_p]
    lib.XNextEvent.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
    display = lib.XOpenDisplay(None)
    if not display:
        _set_state(generation, 'fallback', error='Could not open the X11 display')
        return
    root = lib.XRootWindow(display, lib.XDefaultScreen(display))
    mask, keysym = x11_codes(mods, key)
    keycode = lib.XKeysymToKeycode(display, keysym)
    if not keycode:
        lib.XCloseDisplay(display)
        _set_state(generation, 'failed', error=f'No keycode for keysym {keysym:#x}')
        return
    # Grab with CapsLock/NumLock variants, or the hotkey dies when they are on.
    variants = [mask | extra for extra in (0, 2, 16, 18)]
    errors = []
    handler_type = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p)
    handler = handler_type(lambda _dpy, _event: errors.append(1) or 0)
    # XGrabKey failure is an async BadAccess and the default handler exits the
    # process, so ours is installed only around the grab, then restored.
    previous = lib.XSetErrorHandler(ctypes.cast(handler, ctypes.c_void_p))
    try:
        for variant in variants:
            lib.XGrabKey(display, keycode, variant, root, True, 1, 1)
        lib.XSelectInput(display, root, 1)  # KeyPressMask
        lib.XSync(display, False)
    finally:
        lib.XSetErrorHandler(previous)
    if errors:
        for variant in variants:
            lib.XUngrabKey(display, keycode, variant, root)
        lib.XCloseDisplay(display)
        _set_state(generation, 'failed', error=(
            'XGrabKey failed; the combo is probably already grabbed by another app'))
        return
    _set_state(generation, 'registered', registered=True)
    relevant = 1 | 4 | 8 | 64
    try:
        fd = lib.XConnectionNumber(display)
        while not stop_event.is_set():
            readable, _, _ = select.select([fd], [], [], 0.25)
            if not readable:
                continue
            while lib.XPending(display) > 0:
                # XNextEvent fills the whole 192-byte XEvent union; handing it
                # the smaller key struct alone overflows the heap (measured).
                buffer = (ctypes.c_char * 192)()
                lib.XNextEvent(display, buffer)
                event = ctypes.cast(buffer, ctypes.POINTER(_XKeyEvent)).contents
                if event.type == 2 and event.keycode == keycode \
                        and event.state & relevant == mask:
                    _fire()
    finally:
        for variant in variants:
            lib.XUngrabKey(display, keycode, variant, root)
        lib.XCloseDisplay(display)
        with _lock:
            if generation == _generation:
                _state['registered'] = False


def _stop_locked():
    global _thread, _stop_event, _thread_id
    thread, stop_event, thread_id = _thread, _stop_event, _thread_id
    _thread = _stop_event = _thread_id = None
    if stop_event is not None:
        stop_event.set()
    if thread is not None and thread.is_alive() and thread_id \
            and sys.platform.startswith('win'):
        try:
            ctypes.windll.user32.PostThreadMessageW(thread_id, 0x0012, 0, 0)
        except Exception:
            pass
    return thread


def start_listener(on_press=None, path=None, platform=None, env=None):
    """Start (or restart) the listener thread. Non-blocking, never raises."""
    global _started, _thread, _stop_event, _on_press, _generation
    settings = load_settings(path)
    name = platform_name(platform)
    with _lock:
        old_thread = _stop_locked()
        _generation += 1
        generation = _generation
        _started = True
        _on_press = on_press
        _state.update(state='registering', registered=False, error=None)
        _ready.clear()
    if old_thread is not None and old_thread is not threading.current_thread():
        old_thread.join(timeout=2)
    if not settings['enabled']:
        _set_state(generation, 'disabled')
        return status(path, platform, env)
    if settings['error']:
        _set_state(generation, 'failed', error=settings['error'])
        return status(path, platform, env)
    mods, key = parse_combo(settings['combo'])
    if name == 'linux' and linux_session(env) != 'x11':
        _set_state(generation, 'fallback', error=(
            'Wayland does not allow global hotkeys from normal clients; '
            'use a compositor shortcut instead'))
        return status(path, platform, env)
    if name not in ('windows', 'linux'):
        _set_state(generation, 'unsupported', error=f'No global hotkey on {name}')
        return status(path, platform, env)
    stop_event = threading.Event()
    loop = _windows_loop if name == 'windows' else _x11_loop
    thread = threading.Thread(target=loop, args=(generation, mods, key, stop_event),
                              daemon=True, name='hotkey')
    with _lock:
        if generation != _generation:
            return status(path, platform, env)
        _thread, _stop_event = thread, stop_event
    thread.start()
    _ready.wait(timeout=2)
    return status(path, platform, env)


def stop_listener():
    global _started, _generation
    with _lock:
        thread = _stop_locked()
        _generation += 1
        _started = False
        _state.update(state='not_started', registered=False, error=None)
    if thread is not None and thread is not threading.current_thread():
        thread.join(timeout=2)


def apply_settings(path=None):
    """Re-register after a settings change, but only if the host started us:
    a server-only or test process must not grab a global hotkey on a PUT."""
    with _lock:
        started, on_press = _started, _on_press
    if started:
        return start_listener(on_press=on_press, path=path)
    return status(path)
