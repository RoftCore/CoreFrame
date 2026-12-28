"""HTTP bridge for the Blitz viewer, whose JS fetch is GET-only.

The page's fetch shim turns any API call into one GET to /api/blitz/call and
replays it here through Flask's test client. The bridge authenticates with the
same per-boot token as every other /api route and returns the inner response as
JSON. It is deliberately limited to local /api paths.
"""
from __future__ import annotations

import hmac
import importlib
import json
from urllib.parse import urlsplit

from flask import jsonify, request

from coreframe.auth import get_token

_ALLOWED_METHODS = {'GET', 'POST', 'PUT', 'DELETE', 'PATCH'}
_MAX_BODY = 2 * 1024 * 1024
_SKIP_HEADERS = {'host', 'content-length', 'x-coreframe-token', 'connection'}


def _token_ok():
    provided = request.args.get('token', '')
    expected = get_token()
    return bool(isinstance(provided, str) and isinstance(expected, str)
                and hmac.compare_digest(provided, expected))


def _headers(raw):
    try:
        data = json.loads(raw or '{}')
    except (TypeError, ValueError):
        return None
    if not isinstance(data, dict):
        return None
    result = {}
    for key, value in data.items():
        if not isinstance(key, str) or not isinstance(value, str):
            return None
        if key.lower() in _SKIP_HEADERS:
            continue
        result[key] = value
    return result


def _target(raw):
    if not isinstance(raw, str) or not raw.startswith('/api/'):
        return None
    parts = urlsplit(raw)
    if parts.scheme or parts.netloc or not parts.path.startswith('/api/'):
        return None
    segments = parts.path.split('/')
    if any(seg in ('..', '.') for seg in segments) or '%2e' in parts.path.lower():
        return None
    if parts.path.startswith('/api/blitz/call'):
        return None
    return parts.path + (('?' + parts.query) if parts.query else '')


def register_blitz_routes(app, socketio):
    @app.route('/api/blitz/call')
    def api_blitz_call():
        if not _token_ok():
            return jsonify({'error': 'Unauthorized'}), 403
        target = _target(request.args.get('path'))
        if not target:
            return jsonify({'error': 'Invalid path'}), 400
        method = (request.args.get('method') or 'GET').upper()
        if method not in _ALLOWED_METHODS:
            return jsonify({'error': 'Invalid method'}), 400

        headers = _headers(request.args.get('headers'))
        if headers is None:
            return jsonify({'error': 'Invalid headers'}), 400
        headers = {k: v for k, v in headers.items() if k.lower() not in _SKIP_HEADERS}
        headers['X-CoreFrame-Token'] = get_token()

        body = request.args.get('body') or ''
        if len(body) > _MAX_BODY:
            return jsonify({'error': 'Body too large'}), 413
        data = body.encode('utf-8') if method not in ('GET', 'HEAD') else None

        module = importlib.import_module('coreframe.app')
        response = module.app.test_client().open(
            target, method=method, headers=headers, data=data)
        return jsonify({
            'status': response.status_code,
            'content_type': response.headers.get('Content-Type', ''),
            'body': response.get_data(as_text=True),
        })

    @app.route('/api/blitz/realtime')
    def api_blitz_realtime():
        from coreframe.websocket import latest_update
        return jsonify(dict(latest_update))

    @app.route('/api/blitz/reload', methods=['POST'])
    def api_blitz_reload():
        module = importlib.import_module('coreframe.app')
        callback = getattr(module, '_blitz_reload_callback', None)
        if not callback:
            return jsonify({'error': 'Reload not available'}), 503
        try:
            callback()
        except Exception as exc:
            return jsonify({'error': str(exc)}), 500
        return jsonify({'ok': True})

    @app.route('/api/blitz/file_dialog', methods=['POST'])
    def api_blitz_file_dialog():
        from coreframe.host import blitz_files
        data = request.get_json(silent=True) or {}
        files = blitz_files.pick_files(
            bool(data.get('multiple')), str(data.get('accept') or ''))
        return jsonify({'files': files})
