import os
import sys
import hashlib
import signal
import threading
import time

from flask import Flask, jsonify
from flask_socketio import SocketIO

from coreframe.config import log, STATIC_DIR, EXTENSIONS_DIR, REGISTRY_PATH
from coreframe.auth import init_auth, register_auth_routes
from coreframe.extensions import _ext_isolation, load_extensions
from coreframe.routes import (
    register_api_routes, register_install_routes, register_marketplace_routes,
    register_scene_routes, register_widget_routes, register_static_routes,
)
from coreframe.routes.workspaces import register_workspace_routes
from coreframe.websocket import register_websocket_handlers
from coreframe.routes.widgets import load_widget_state

import shutil

# ── Extract bundled extensions ─────────────────────────────────────

if getattr(sys, 'frozen', False):
    from coreframe.config import BASE_DIR, DATA_DIR
    _bundled_ext_dir = os.path.join(BASE_DIR, 'extensions')
    if os.path.isdir(_bundled_ext_dir):
        for _name in os.listdir(_bundled_ext_dir):
            _src = os.path.join(_bundled_ext_dir, _name)
            _dst = os.path.join(EXTENSIONS_DIR, _name)
            if os.path.isdir(_src) and not os.path.exists(_dst):
                shutil.copytree(_src, _dst, ignore_dangling_symlinks=True)
                log.info("Extracted bundled extension: %s", _name)

# ── Flask + SocketIO ──────────────────────────────────────────────

# Host window-destroy hook, set by run_coreframe.pyw; called by /api/quit.
_shutdown_callback = None

# /api/window/focus wakes the host directly: a suspended renderer runs no JS (pitfall 50).
_focus_callback = None
# The other two window operations (the JS shim uses these when the renderer is
# servoshell) and the engine setting, all bound by the launcher.
_minimize_callback = None
_mode_callback = None
_engine_get_callback = None
_engine_set_callback = None

app = Flask(__name__, static_folder=STATIC_DIR)
app.config['SECRET_KEY'] = hashlib.sha256(os.urandom(32)).hexdigest()
socketio = SocketIO(app, async_mode='threading', cors_allowed_origins=["http://127.0.0.1:8420", "http://localhost:8420"])

# ── Auth ───────────────────────────────────────────────────────────

_LOCAL_TOKEN = init_auth(app)

# ── Register routes ────────────────────────────────────────────────

register_auth_routes(app)
register_api_routes(app, socketio)
register_install_routes(app, socketio)
register_marketplace_routes(app, socketio)
register_scene_routes(app)
register_widget_routes(app)
register_workspace_routes(app, socketio)
register_static_routes(app)
register_websocket_handlers(socketio, _ext_isolation)

# ── Registry ───────────────────────────────────────────────────────

from coreframe.extensions import extensions


def _save_registry():
    # Merge, never overwrite: rebuilding from memory alone wiped extensions.json on boot.
    import json
    from coreframe.extensions.state import read_json, write_json, is_disabled
    registry = read_json(REGISTRY_PATH)
    for ext_id, ext_data in list(extensions.items()):
        cfg = ext_data['config']
        registry[ext_id] = {
            'name': cfg.get('name', ext_id),
            'version': cfg.get('version', '1.0'),
            'author': cfg.get('author', ''),
            'category': cfg.get('category', 'general'),
            # Truth comes from extensions.state.json. Reading it back from the file being rewritten is what dropped four flags when the heal ran.
            'disabled': is_disabled(ext_id),
        }
    # Heal: adopt extension dirs present on disk but missing from registry.
    try:
        for name in os.listdir(EXTENSIONS_DIR):
            if name in registry:
                continue
            cfg_path = os.path.join(EXTENSIONS_DIR, name, 'extension.json')
            try:
                with open(cfg_path, encoding='utf-8-sig') as f:
                    cfg = json.load(f)
            except (OSError, ValueError):
                continue
            if not isinstance(cfg, dict):
                continue
            ext_id = cfg.get('id', name)
            registry[ext_id] = {
                'name': cfg.get('name', name),
                'version': cfg.get('version', '1.0'),
                'author': cfg.get('author', ''),
                'category': cfg.get('category', 'general'),
                'disabled': is_disabled(ext_id),
            }
    except OSError:
        pass
    new_content = json.dumps(registry, indent=2)
    try:
        with open(REGISTRY_PATH, encoding='utf-8') as f:
            old_content = f.read()
    except (FileNotFoundError, OSError):
        old_content = ''
    if new_content != old_content:
        if not write_json(REGISTRY_PATH, registry):
            return
        log.info("Registry saved: %d extensions", len(registry))
    else:
        log.info("Registry unchanged")


# ── Restart / Quit ─────────────────────────────────────────────────

_restart_lock = threading.Lock()
_exit_lock = threading.Lock()
_exit_parked = False


@app.route('/api/restart', methods=['POST'])
def api_restart():
    if not _restart_lock.acquire(blocking=False):
        return jsonify({'ok': False, 'error': 'restart already in progress'}), 409
    # Answer before the 5.8 s drain; the button used to spin and look dead (pitfall 14).
    threading.Thread(target=_restart_worker, daemon=True, name='restart').start()
    return jsonify({'ok': True, 'status': 'reloading'}), 202


def _restart_worker():
    try:
        _do_restart()
    except Exception as e:
        log.exception("Restart failed: %s", e)
    finally:
        try:
            _restart_lock.release()
        except Exception:
            pass


def _do_restart():
    import time as _time
    log.info("Restart: instant reload triggered")

    try:
        from coreframe.extensions.scene_freeze import scene_freeze
        scene_freeze.thaw_all()
    except Exception:
        pass
    _ext_isolation.stop_monitor()

    # 1. Stop realtime pollers first so no orphan thread survives the reload.
    try:
        from coreframe.extensions.loader import stop_all_polls
        stop_all_polls()
    except Exception:
        pass

    # Clear the registry before the drain so a reload mid-restart paints skeletons, not dying cards.
    old = list(extensions.items())
    for ext_id, _ in old:
        _ext_isolation.mark_dead(ext_id, 'Restart')
    extensions.clear()
    from coreframe.extensions import failed_extensions
    failed_extensions.clear()
    from coreframe.websocket import latest_update
    latest_update.clear()

    # Drain old children first: parallel and bounded, so restarts never overlap.
    def _stop_one(ext_data):
        inst = ext_data.get('instance')
        if hasattr(inst, 'on_stop'):
            try:
                inst.on_stop()
            except Exception:
                pass
    stops = []
    for ext_data in old:
        t = threading.Thread(target=_stop_one, args=(ext_data,), daemon=True)
        t.start()
        stops.append(t)
    deadline = _time.monotonic() + 10.0
    for t in stops:
        remaining = deadline - _time.monotonic()
        if remaining <= 0:
            break
        t.join(timeout=remaining)
    # Grace so dying threads unwind: printing a torn-down frame segfaults (pitfall 28).
    _time.sleep(2.0)
    try:
        from coreframe.extensions.bridge import SubprocessBridge
        left = SubprocessBridge.reap_all_children(timeout=5.0)
        if left:
            log.warning("Restart: %d orphan children survived drain", left)
    except Exception:
        pass

    mods_to_del = [k for k in list(sys.modules.keys()) if k.startswith('extensions.')]
    for k in mods_to_del:
        del sys.modules[k]

    _ext_isolation.stop_monitor()
    _ext_isolation.__init__()
    # __init__ resets _socketio and only this rebind restores it: without it every realtime widget froze after one Reload click while /api/debug/pollers still said healthy.
    _ext_isolation.set_socketio(socketio)
    _ext_isolation.start_monitor()
    load_extensions()

    threading.Thread(target=_save_registry, daemon=True).start()

    log.info("Restart: %d extensions loading behind the response", len(extensions))


def stop_extensions_and_park():
    """Stop runners, then leave surviving service children frozen for the next start."""
    global _exit_parked
    # /api/quit destroys the window, whose finally also reaches here; the first
    # caller owns the parking and the second must not thaw the parked services.
    with _exit_lock:
        if _exit_parked:
            return
        _exit_parked = True
        try:
            from coreframe.extensions.scene_freeze import scene_freeze
            scene_freeze.begin_exit()
            scene_freeze.thaw_all()
        except Exception:
            pass
        for ext in list(extensions.values()):
            inst = ext.get('instance')
            if hasattr(inst, 'on_stop'):
                try:
                    inst.on_stop()
                except Exception as e:
                    print(f"[-] Extension cleanup error: {e}")
        try:
            from coreframe.extensions.scene_freeze import scene_freeze
            scene_freeze.park_after_stop()
        except Exception as e:
            log.debug("Scene freeze exit park skipped: %s", e)


@app.route('/api/quit', methods=['POST'])
def api_quit():
    log.info("Shutting down gracefully...")
    try:
        socketio.stop()
    except RuntimeError as e:
# The frozen host owns the server, so socketio has nothing to stop; uncaught it 500'd.
        log.debug("socketio.stop skipped: %s", e)
    time.sleep(0.5)
    stop_extensions_and_park()
    # The host registers a window-destroy callback; use it before signalling.
    if _shutdown_callback:
        try:
            _shutdown_callback()
        except Exception as e:
            log.warning("Shutdown callback failed: %s", e)
    import signal
    os.kill(os.getpid(), signal.SIGTERM)


# ── Startup ────────────────────────────────────────────────────────

def _sigint_handler(signum, frame):
    log.info("Shutting down...")
    try:
        stop_extensions_and_park()
    except Exception:
        pass
    _ext_isolation.stop_monitor()
    os._exit(0)


def start_server(host='127.0.0.1', port=8420, debug=False):
    import logging as _logging
    if threading.current_thread() is threading.main_thread():
        signal.signal(signal.SIGINT, _sigint_handler)

    _logging.getLogger('socketio').setLevel(_logging.WARNING)
    _logging.getLogger('engineio').setLevel(_logging.WARNING)
    _logging.getLogger('socketio.server').setLevel(_logging.WARNING)
    _logging.getLogger('engineio.server').setLevel(_logging.WARNING)
    _logging.getLogger('werkzeug').setLevel(_logging.DEBUG if debug else _logging.WARNING)

    log.info("Starting server (instant mode)...")
    try:
        from coreframe.extensions.scene_freeze import scene_freeze
        scene_freeze.recover()
    except Exception:
        pass
    def _initial_load_worker():
        # Held until the frontend asks, so the host can reserve the grid while loading; the timeout covers minimized mode.
        from coreframe.extensions.loader import wait_for_load_gate
        if not wait_for_load_gate():
            log.info("No frontend asked for extensions; starting load on timeout")
        load_extensions()
    threading.Thread(target=_initial_load_worker, daemon=True, name='ext-initial-load').start()
    _save_registry()
    from coreframe.websocket import realtime_broadcast
    rt_thread = threading.Thread(target=realtime_broadcast, daemon=True)
    rt_thread.start()
    log.info("Server running at http://%s:%s", host, port)
    try:
        socketio.run(app, host=host, port=port, debug=debug, use_reloader=False, allow_unsafe_werkzeug=True, log_output=False)
    except (KeyboardInterrupt, SystemExit):
        log.info("Shutting down...")
        _ext_isolation.stop_monitor()
        os._exit(0)


if __name__ == '__main__':
    start_server(debug=True)
