"""Window state and renderer leases.

A suspended renderer runs no JS and stops its audio (pitfall 50), so an
extension doing live work holds a lease through /api/window/keepalive and the
host parks the window only when no lease is held and no audio is playing.
The lease store lives in coreframe.host.renderer so the policy is testable
without a window.
"""
from flask import jsonify, request


def register_window_routes(app, socketio):
    from coreframe.host.renderer import leases

    @app.route('/api/window/renderer')
    def api_window_renderer():
        return jsonify(leases.snapshot())

    @app.route('/api/window/metrics', methods=['GET', 'POST'])
    def api_window_metrics():
        """The page reports its viewport: the shell measures servoshell's chrome."""
        from coreframe.host import servo_shell
        if request.method == 'GET':
            return jsonify(dict(servo_shell.PAGE_METRICS))
        data = request.get_json(silent=True) or {}
        servo_shell.PAGE_METRICS.clear()
        servo_shell.PAGE_METRICS.update({
            'innerHeight': data.get('innerHeight'),
            'innerWidth': data.get('innerWidth'),
            'dpr': data.get('dpr') or 1,
            'focusPoint': data.get('focusPoint') or {'x': 8, 'y': 8},
        })
        return jsonify({'ok': True})

    @app.route('/api/window/minimize', methods=['POST'])
    def api_window_minimize():
        """Minimize the window; the shim calls this when there is no pywebview."""
        try:
            from coreframe import app as _host
            cb = getattr(_host, '_minimize_callback', None)
            if cb:
                cb()
        except Exception:
            pass
        return jsonify({'ok': True})

    @app.route('/api/window/mode', methods=['POST'])
    def api_window_mode():
        """Window mode for renderers without a JS bridge; applied is a bool."""
        data = request.get_json(silent=True) or {}
        mode = data.get('mode')
        if mode not in ('windowed', 'frameless', 'fullscreen'):
            return jsonify({'error': 'Invalid mode'}), 400
        applied = True
        try:
            from coreframe import app as _host
            cb = getattr(_host, '_mode_callback', None)
            if cb:
                applied = bool(cb(mode))
        except Exception:
            applied = False
        return jsonify({'ok': True, 'applied': applied})

    @app.route('/api/engine', methods=['GET', 'POST'])
    def api_engine():
        """GET: saved/active engine and native availability. POST: select one."""
        from coreframe import app as _host
        if request.method == 'POST':
            data = request.get_json(silent=True) or {}
            engine = data.get('engine')
            if engine not in ('webview2', 'servo', 'blitz', 'native'):
                return jsonify({'error': 'Invalid engine'}), 400
            cb = getattr(_host, '_engine_set_callback', None)
            if not cb:
                return jsonify({'error': 'Engine switch not available'}), 503
            try:
                cb(engine)
            except Exception as exc:
                return jsonify({'error': str(exc)}), 400
        get_cb = getattr(_host, '_engine_get_callback', None)
        info = get_cb() if get_cb else {
            'engine': 'webview2', 'mode': 'webview2', 'active': 'webview2',
            'active_mode': 'webview2', 'servo': {'available': False},
            'blitz': {'available': False}, 'native': {'available': False},
            'restart_required': False,
        }
        return jsonify(info)

    @app.route('/api/window/keepalive', methods=['POST', 'DELETE'])
    def api_window_keepalive():
        data = request.get_json(silent=True) or {}
        lease_id = data.get('id') or ''
        try:
            ttl = float(data.get('ttl') or 0)
        except (TypeError, ValueError):
            ttl = 0.0
        if request.method == 'DELETE' or data.get('release') or ttl <= 0:
            leases.release(lease_id)
        else:
            leases.claim(lease_id, ttl, data.get('reason') or '')
        return jsonify({'ok': True, 'active': sorted(leases.active()), 'state': leases.state})
