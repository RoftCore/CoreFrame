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
