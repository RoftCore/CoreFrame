import io
import os
import sys
import json
import time
import shutil
import tempfile
import zipfile
import threading
from flask import request, jsonify

from coreframe.config import log, EXTENSIONS_DIR, REGISTRY_PATH
from coreframe.utils import (_normalize_archive_member, _plan_archive_extraction,
                             _extract_archive_plan)
from coreframe.extensions import (
    extensions, failed_extensions, _ext_isolation,
    _load_single_extension, _sync_extension_lib, _start_polling,
)
from coreframe.extensions.deps import _ensure_extension_deps_sync
from coreframe.extensions.loader import _load_extension_core, pending_consent, pending_migration
from coreframe.extensions.permissions import get_permission_manager, PERMISSION_LEVELS
from coreframe.extensions import state as ext_state


def _install_dbg(ext_id, msg):
    """Direct file marker that bypasses logging, for installs that die before the log."""
    try:
        with open(os.path.join(tempfile.gettempdir(), 'cf_install_dbg.log'),
                  'a', encoding='utf-8') as f:
            f.write(f'{time.time():.0f} {ext_id} {msg}\n')
    except Exception:
        pass


def _rollback_install(ext_id, ext_path):
    """Remove extracted files and the registry entry after a failed install."""
    log.info("Rollback starting for %s (%s)", ext_id, ext_path)
    clean = True
    try:
        if os.path.isdir(ext_path):
            shutil.rmtree(ext_path, ignore_errors=True)
            if os.path.exists(ext_path):
                log.error("Rollback incomplete, files remain: %s", ext_path)
                clean = False
            else:
                log.info("Rollback removed dir for %s", ext_id)
        else:
            log.info("Rollback: dir already gone for %s", ext_id)
    except Exception as e:
        log.error("Rollback rmtree failed for %s: %s", ext_id, e)
        clean = False
    try:
        registry = ext_state.read_json(REGISTRY_PATH)
        if ext_id in registry:
            del registry[ext_id]
            ext_state.write_json(REGISTRY_PATH, registry)
        # A leftover flag would silently refuse to load the next install.
        ext_state.set_disabled(ext_id, False)
    except FileNotFoundError:
        pass
    except Exception as e:
        log.error("Rollback registry cleanup failed for %s: %s", ext_id, e)
        clean = False
    return clean


def register_install_routes(app, socketio):

    @app.route('/api/install_extension', methods=['POST'])
    def api_install_extension():
        if 'extension' not in request.files:
            return jsonify({'error': 'No file uploaded'}), 400
        f = request.files['extension']
        if not f.filename.endswith('.zip'):
            return jsonify({'error': 'File must be a .zip'}), 400
        try:
            zf = zipfile.ZipFile(io.BytesIO(f.read()))
            # Normalized names: a Windows-packed zip writes static\script.js,
            # which must land in static/ on Linux too, wrapper included.
            members = [(n, _normalize_archive_member(n)) for n in zf.namelist()]
            has_subdir = any('/' in rel and rel.split('/')[-1] == 'extension.json'
                             for _n, rel in members)
            ext_config = None
            ext_config_rel = None
            ext_main = None
            for n, rel in members:
                base = rel.split('/')[-1]
                if base == 'extension.json':
                    ext_config = n
                    ext_config_rel = rel
                elif base == 'main.py':
                    ext_main = n
            if not ext_config or not ext_main:
                return jsonify({'error': 'Extension must contain extension.json and main.py'}), 400
            cfg_data = json.loads(zf.read(ext_config))
            ext_id = cfg_data.get('id')
            if not ext_id:
                parts = ext_config_rel.split('/')
                ext_id = parts[0] if len(parts) >= 2 else f.filename.replace('.zip', '')
            ext_name = cfg_data.get('name', ext_id)
            static_assets_install = set()
            for asset in cfg_data.get('js_modules', []) + cfg_data.get('css_modules', []):
                try:
                    static_assets_install.add(_normalize_archive_member(asset))
                except ValueError:
                    continue
            prefix = ''
            if has_subdir and '/' in ext_config_rel:
                prefix = ext_config_rel.rsplit('/', 1)[0] + '/'

            def _map_rel(rel):
                if prefix and rel.startswith(prefix):
                    rel = rel[len(prefix):]
                elif has_subdir:
                    parts = rel.split('/')
                    rel = '/'.join(parts[1:]) if len(parts) >= 2 else parts[-1]
                if rel in static_assets_install and not rel.startswith('static/'):
                    rel = 'static/' + rel
                return rel or None

            # Validate the whole archive before the installed copy is removed,
            # so a hostile zip never disturbs a working extension.
            plan = _plan_archive_extraction(zf, _map_rel)
            target = os.path.join(EXTENSIONS_DIR, ext_id)
            existing_cfg = os.path.join(target, 'extension.json')
            if os.path.exists(existing_cfg):
                try:
                    with open(existing_cfg, encoding='utf-8-sig') as _f:
                        _existing = json.load(_f)
                    if _existing.get('id') == ext_id:
                        return jsonify({'exists': True, 'message': f'Extension "{ext_name}" has already been imported before and cannot be imported again.'})
                except Exception:
                    pass
                shutil.rmtree(target, ignore_errors=True)
            elif os.path.exists(target):
                shutil.rmtree(target, ignore_errors=True)
            _extract_archive_plan(zf, target, plan)
            zf.close()
            registry = ext_state.read_json(REGISTRY_PATH)
            registry[ext_id] = {
                'name': ext_name,
                'version': cfg_data.get('version', '1.0'),
                'author': cfg_data.get('author', ''),
                'category': cfg_data.get('category', 'general'),
                # An explicit install means "run it": clear any stale flag or the loader refuses.
                'disabled': False,
            }
            if not ext_state.write_json(REGISTRY_PATH, registry):
                raise OSError('Could not write the extension registry')
            ext_state.set_disabled(ext_id, False)

            # ── Check permissions before background load ────────────
            perm = get_permission_manager()
            required_level = perm.get_required_level(cfg_data)
            needs_consent = required_level >= 3 and not perm.has_consent(ext_id)
            is_legacy = required_level == -1

            def _bg_install(ext_id, ext_path):
                _install_dbg(ext_id, 'thread-start')
                def _fail(msg):
# Roll back files + registry so a failed install leaves no invisible ghost.
                    rolled_back = _rollback_install(ext_id, ext_path)
                    if not rolled_back:
                        from coreframe.extensions import failed_extensions as _failed
                        _failed[ext_id] = {'name': ext_name, 'loadError': msg}
                    detail = msg if rolled_back else (msg + ' (rollback incomplete, see Extensions panel)')
                    socketio.emit('extension_install_progress', {'id': ext_id, 'name': ext_name, 'step': 'error', 'error': detail})

                try:
                    socketio.emit('extension_install_progress', {'id': ext_id, 'name': ext_name, 'step': 'syncing'})
                    _sync_extension_lib(ext_path)
                    socketio.emit('extension_install_progress', {'id': ext_id, 'name': ext_name, 'step': 'deps'})
                    _install_dbg(ext_id, 'pre-pip')
                    deps_ok, deps_err = _ensure_extension_deps_sync(ext_path, ext_id)
                    _install_dbg(ext_id, f'post-pip ok={deps_ok} err={deps_err[:120]}')
                    if not deps_ok:
                        log.error("Install deps failed for %s: %s", ext_id, deps_err)
                        _fail(f"Failed to install dependencies: {deps_err}")
                        return

                    if is_legacy:
                        socketio.emit('extension_install_progress', {'id': ext_id, 'name': ext_name, 'step': 'needs_migration'})
                        return

                    if needs_consent:
                        socketio.emit('extension_install_progress', {'id': ext_id, 'name': ext_name, 'step': 'needs_consent'})
                        return

                    socketio.emit('extension_install_progress', {'id': ext_id, 'name': ext_name, 'step': 'loading'})
                    if _load_single_extension(ext_id):
                        ext_data = extensions.get(ext_id)
                        if ext_data:
                            _start_polling(ext_id, ext_data)
                        socketio.emit('extension_install_progress', {'id': ext_id, 'name': ext_name, 'step': 'done'})
                    else:
                        err_msg = failed_extensions.get(ext_id, {}).get('loadError', 'Unknown error')
                        socketio.emit('extension_install_progress', {'id': ext_id, 'name': ext_name, 'step': 'error', 'error': err_msg})
                except Exception as e:
                    log.error("Background install failed for %s: %s", ext_id, e)
                    _install_dbg(ext_id, f'except-Exception {type(e).__name__}: {e}'[:200])
                    _fail(f"Install failed: {e}")
                except BaseException as e:
# SystemExit/KeyboardInterrupt bypass `except Exception` and kill threads silently.
                    try:
                        log.error("Background install aborted for %s: %s %s", ext_id, type(e).__name__, e)
                    except Exception:
                        pass
                    _install_dbg(ext_id, f'except-BaseException {type(e).__name__}: {e}'[:200])
                    try:
                        _fail(f"Install aborted: {type(e).__name__}: {e}")
                    except Exception:
                        pass
                    return

            t = threading.Thread(target=_bg_install, args=(ext_id, target), daemon=True)
            t.start()
            return jsonify({'status': 'installing', 'id': ext_id, 'name': ext_name})
        except Exception as e:
            return jsonify({'error': str(e)}), 500

    @app.route('/api/extensions/<ext_id>', methods=['DELETE'])
    def api_delete_extension(ext_id):
        from coreframe.config import WIDGET_STATE_PATH, DATA_DIR
        ext_path = os.path.join(EXTENSIONS_DIR, ext_id)
        if not os.path.isdir(ext_path):
            return jsonify({'error': 'Extension not found'}), 404

# Stop the child before touching its files: Windows rmtree fails on an open handle.
        from coreframe.extensions.loader import _poll_stop_events
        stop_evt = _poll_stop_events.pop(ext_id, None)
        if stop_evt:
            stop_evt.set()

        ext_data = extensions.pop(ext_id, None)
        failed_extensions.pop(ext_id, None)
        pending_consent.pop(ext_id, None)
        pending_migration.pop(ext_id, None)
        mod_name = f"extensions.{ext_id}"
        if mod_name in sys.modules:
            del sys.modules[mod_name]

        inst = (ext_data or {}).get('instance')
        if inst is not None:
# cleanup() first: it may need the child alive to flush; on_stop() then kills it.
            cleanup = getattr(inst, 'cleanup', None)
            if cleanup:
                try:
                    cleanup()
                except Exception as e:
                    log.warning("Cleanup failed for %s: %s", ext_id, e)
            stop = getattr(inst, 'on_stop', None) or getattr(inst, 'stop', None)
            if stop:
                try:
                    stop()
                except Exception as e:
                    log.warning("Stop failed for %s: %s", ext_id, e)
# Without this the isolation monitor keeps heartbeating and restarting a gone folder.
        _ext_isolation.mark_dead(ext_id, 'Deleted')

        last_err = None
        for attempt in range(8):
            try:
                shutil.rmtree(ext_path)
                last_err = None
                break
            except Exception as e:
                last_err = str(e)
                if attempt < 7:
                    time.sleep(0.4)
        if last_err:
# Silent failures here only reached the toast, never the log.
            log.error("Delete failed for %s (%s): %s", ext_id, ext_path, last_err)
            return jsonify({'error': f'Failed to delete extension files: {last_err}'}), 500

        # Revoke permissions
        perm = get_permission_manager()
        perm.revoke(ext_id)

        try:
            from coreframe.extensions.loader import _load_extension_core
            from coreframe.routes.widgets import load_widget_state, save_widget_state
            state = load_widget_state()
            scenes = state.get('scenes')
            if scenes:
                changed = False
                for sid, scene in scenes.items():
                    if isinstance(scene, dict) and ext_id in scene.get('widgets', {}):
                        del scene['widgets'][ext_id]
                        changed = True
                if changed:
                    state['scenes'] = scenes
                    save_widget_state(state)
                    log.info("Cleaned up %s widgets from all scenes", ext_id)
        except Exception as e:
            log.warning("Failed to clean up widgets for %s: %s", ext_id, e)

        try:
            registry = ext_state.read_json(REGISTRY_PATH)
            registry.pop(ext_id, None)
            ext_state.write_json(REGISTRY_PATH, registry)
            # Deleting removes the decision too: nothing to remember.
            ext_state.set_disabled(ext_id, False)
        except Exception:
            pass

        log.info("Extension deleted: %s", ext_id)
        return jsonify({'ok': True, 'id': ext_id})

    @app.route('/api/package_extension/<ext_id>')
    def api_package_extension(ext_id):
        ext_path = os.path.join(EXTENSIONS_DIR, ext_id)
        if not os.path.isdir(ext_path):
            return jsonify({'error': 'Extension not found'}), 404

        author = request.args.get('author', '').strip()

        config_path = os.path.join(ext_path, 'extension.json')
        config = {}
        try:
            with open(config_path, encoding='utf-8') as f:
                config = json.load(f)
        except Exception:
            pass

        try:
            from flask import send_file
            buf = io.BytesIO()
            static_assets = set(config.get('js_modules', []) + config.get('css_modules', []))
            seen = set()
            with zipfile.ZipFile(buf, 'w', zipfile.ZIP_DEFLATED) as zf:
                for root, dirs, files in os.walk(ext_path):
                    dirs[:] = [d for d in dirs if d not in ('__pycache__', 'Downloads_playlists') and not d.startswith('.')]
                    for f in files:
                        if f == 'extension.json':
                            continue
                        if f.endswith(('.pyc', '.pyo', '.zip', '.mp3', '.webp', '.jpg', '.jpeg', '.png')):
                            continue
                        if f in ('config.json',):
                            continue
                        full = os.path.join(root, f)
                        # Zip arcnames are POSIX paths: relpath on Windows
                        # would pack static\script.js, which no Linux
                        # installer could serve from static/.
                        rel = os.path.relpath(full, ext_path).replace(os.sep, '/')
                        if rel in static_assets and not rel.startswith('static/'):
                            rel = 'static/' + rel
                        key = rel.casefold()
                        if key in seen:
                            raise ValueError(f'duplicate path in archive: {rel}')
                        seen.add(key)
                        zf.write(full, rel)

                if author:
                    config['author'] = author
                zf.writestr('extension.json', json.dumps(config, indent=2))

            buf.seek(0)
            return send_file(buf, mimetype='application/zip', as_attachment=True, download_name=f'{ext_id}.zip')
        except Exception as e:
            return jsonify({'error': str(e)}), 500
