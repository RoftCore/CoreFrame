from flask import jsonify, request
from coreframe.config import APP_VERSION
from coreframe.host import hotkey
from coreframe.extensions import extensions, failed_extensions, _ext_isolation
from coreframe.extensions.permissions import get_permission_manager

def _ext_payload(ext_id, cfg, perm_info, **extra):
    """Single builder for every extension state, so a manifest field cannot be added to the loaded list and forgotten in the others."""
    payload = {
        'id': ext_id,
        'name': cfg.get('name', ext_id),
        'icon': cfg.get('icon', ''),
        # The native shell's generic card shows this; the web card does not
        # read it, but the manifest field belongs in the one payload builder.
        'description': cfg.get('description', ''),
        'category': cfg.get('category', 'general'),
        'menu_items': cfg.get('menu_items', []),
        'widgets': cfg.get('widgets', []),
        'hide_header': cfg.get('hide_header', False),
        'dialogs': cfg.get('dialogs', {}),
        'grid_size': cfg.get('grid_size'),
        'overlayable': cfg.get('overlayable', False),
        'keep_alive': cfg.get('keep_alive', True),
        'realtime': cfg.get('realtime', False),
        'refresh_interval': cfg.get('refresh_interval', 5000),
        'platforms': cfg.get('platforms'),
        'js_modules': cfg.get('js_modules', []),
        'css_modules': cfg.get('css_modules', []),
        # "module" isolates the extension's script in its own scope; "classic" is the
        # old shared global scope, kept as the default so published extensions still run.
        'script_scope': cfg.get('script_scope', 'classic'),
        # Global listeners (hotkey palettes) cannot wait for their card to scroll into view.
        'eager_assets': bool(cfg.get('eager_assets', False)),
        'author': cfg.get('author', ''),
        'version': cfg.get('version', '1.0'),
        'language': cfg.get('language', 'python'),
        'main': cfg.get('main', 'main.py'),
        'scroll': cfg.get('scroll'),
        'hideScrollbar': cfg.get('hideScrollbar', False),
# Core-owned entrance animation: absent means "use the default", so extensions only pick or opt out.
        'appear_animation': cfg.get('appear_animation'),
        'permissions': perm_info,
    }
    payload.update(extra)
    return payload


def register_status_routes(app, socketio):
    """Register the status API routes."""
    @app.route('/api/extensions')
    def api_extensions():
        from coreframe.extensions.loader import denied_consent
        # Opens the load gate so the host receives "pending" entries and can reserve the grid while loading.
        try:
            from coreframe.extensions.loader import request_initial_load
            request_initial_load()
        except Exception:
            pass
        perm = get_permission_manager()
        result = {}
        # Snapshot before iterating: live iteration raises "changed size" -> 500.
        for ext_id, ext_data in list(extensions.items()):
            cfg = ext_data['config']
            result[ext_id] = _ext_payload(
                ext_id, cfg, perm.get_permission_info(cfg),
                consent_granted=perm.has_consent(ext_id))
        for ext_id, ext_data in list(failed_extensions.items()):
            cfg = ext_data.get('config', {})
            perm_info = perm.get_permission_info(cfg) if cfg else {'level': -1, 'level_name': 'unknown'}
            result[ext_id] = {
                'id': ext_id,
                'name': ext_data.get('name', ext_id),
                'loadError': ext_data.get('loadError', 'Unknown error'),
                'widgets': [],
                'permissions': perm_info,
                'consent_granted': False,
            }
        # Still loading: report the manifest so the host reserves the grid slot immediately.
        from coreframe.extensions.loader import pending_manifests
        for ext_id, cfg in pending_manifests().items():
            if ext_id in result:
                continue
            payload = _ext_payload(ext_id, cfg,
                                   perm.get_permission_info(cfg),
                                   consent_granted=perm.has_consent(ext_id))
            payload['pending'] = True
            result[ext_id] = payload
# Disabled extensions are registered but not running, listed with empty widgets.
        from coreframe.extensions.loader import disabled_extensions as _disabled
        for ext_id, info in list(_disabled.items()):
            if ext_id in result:
                continue
            cfg = info.get('config', {})
            payload = _ext_payload(ext_id, cfg,
                                   perm.get_permission_info(cfg) if cfg else {'level': -1, 'level_name': 'unknown'},
                                   consent_granted=perm.has_consent(ext_id))
            payload['disabled'] = True
            payload['widgets'] = []
            result[ext_id] = payload

        # Denied and pending extensions are listed too: not loaded, still visible
        from coreframe.extensions.loader import pending_consent as _pending
        for source in (denied_consent, _pending):
            for ext_id, info in source.items():
                if ext_id in result:
                    continue
                cfg = info.get('config', {})
                result[ext_id] = _ext_payload(
                    ext_id, cfg, perm.get_permission_info(cfg),
                    consent_granted=False, consent_denied=True,
                    loadError='Consent denied by user')

        # Installed but impossible to load (no main.py, broken manifest). These were invisible everywhere; a red card that can be deleted is better.
        from coreframe.extensions.loader import unloadable_candidates
        for ext_id, cfg, reason in unloadable_candidates():
            if ext_id in result:
                continue
            payload = _ext_payload(ext_id, cfg,
                                   perm.get_permission_info(cfg) if cfg else {'level': -1, 'level_name': 'unknown'})
            payload['widgets'] = []
            payload['loadError'] = reason
            result[ext_id] = payload
        return jsonify(result)

    @app.route('/api/health')
    def api_health():
        from coreframe.websocket import _client_count
        return jsonify({
            'status': 'ok',
            'version': APP_VERSION,
            'extensions': len(extensions),
            'clients': _client_count,
        })

    @app.route('/api/debug/pollers')
    def api_debug_pollers():
        """Which realtime pollers are alive and when they last emitted."""
        from coreframe.extensions.loader import pollers_status
        return jsonify(pollers_status())

    @app.route('/api/extensions/health')
    def api_extensions_health():
        health_data = _ext_isolation.get_all_status()
        result = {}
        for ext_id, health in health_data.items():
            ext_info = extensions.get(ext_id, {}).get('config', {})
            failed_info = failed_extensions.get(ext_id, {})
            result[ext_id] = {
                'id': ext_id,
                'name': ext_info.get('name', ext_id) or failed_info.get('name', ext_id),
                'status': health['status'],
                'load_time': health.get('load_time', 0),
                'error_count': health.get('error_count', 0),
                'last_error': health.get('last_error', ''),
                'restart_count': health.get('restart_count', 0),
                'loaded': ext_id in extensions,
                'load_error': failed_info.get('loadError'),
            }
        return jsonify(result)

    @app.route('/api/extension/<ext_id>/heartbeat', methods=['POST'])
    def api_extension_heartbeat(ext_id):
        if ext_id not in extensions:
            return jsonify({'error': 'Extension not loaded'}), 404
        _ext_isolation.heartbeat(ext_id)
        return jsonify({'ok': True})

    @app.route('/api/window/focus', methods=['POST'])
    def api_window_focus():
# Host-side wake first: while minimized the renderer is suspended and cannot run JS. The socket emit below stays as the relay for the frontend's own focus handling.
        try:
            from coreframe import app as _host
            _cb = getattr(_host, '_focus_callback', None)
            if _cb:
                _cb()
        except Exception:
            pass
        socketio.emit('focus_window')
        return jsonify({'ok': True})

    @app.route('/api/window/palette', methods=['POST'])
    def api_window_palette():
        # Global-hotkey / --palette entry point. Token-protected like focus:
        # callers fetch the token from /api/token first, no auth exception.
        # The pending action covers a suspended renderer that misses the emit;
        # the page collects it from /api/window/pending-action on wake/load.
        hotkey.set_pending('palette')
        try:
            from coreframe import app as _host
            _cb = getattr(_host, '_focus_callback', None)
            if _cb:
                _cb()
        except Exception:
            pass
        socketio.emit('host_hotkey', {'action': 'palette'})
        return jsonify({'ok': True, 'action': 'palette'})

    @app.route('/api/window/pending-action')
    def api_window_pending_action():
        pending = hotkey.take_pending()
        if pending is None:
            return jsonify({'action': None, 'pending': False})
        return jsonify({'action': pending['action'], 'pending': True,
                        'timestamp': pending['timestamp']})

    @app.route('/api/settings/hotkey', methods=['GET', 'PUT'])
    def api_settings_hotkey():
        if request.method == 'PUT':
            data = request.get_json(silent=True)
            if not isinstance(data, dict):
                return jsonify({'error': 'JSON body required'}), 400
            current = hotkey.load_settings()
            enabled = data.get('enabled', current['enabled'])
            combo = data.get('combo', current['combo'])
            if not isinstance(enabled, bool):
                return jsonify({'error': 'enabled must be a boolean'}), 400
            try:
                combo = hotkey.normalize_combo(combo)
            except ValueError as exc:
                return jsonify({'error': str(exc)}), 400
            hotkey.save_settings(enabled, combo)
            hotkey.apply_settings()
        return jsonify(hotkey.status())

