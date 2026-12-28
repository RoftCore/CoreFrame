"""The HTTP surface: auth, health, scenes and widget state.

These run against the real application object, not a stub: the routes are
registered by importing coreframe.app, so a broken registration fails here.
"""


def test_token_is_served(client):
    response = client.get('/api/token')
    assert response.status_code == 200
    token = response.get_json()['token']
    assert isinstance(token, str)
    assert len(token) == 16


def test_public_endpoints_need_no_token(app_module):
    """`/api/token` and `/api/health` are open on purpose: the second-instance
    handshake and the connection dot poll them before a token exists."""
    anonymous = app_module.app.test_client()
    assert anonymous.get('/api/token').status_code == 200
    assert anonymous.get('/api/health').status_code == 200


def test_every_other_api_path_is_403_without_token(app_module):
    anonymous = app_module.app.test_client()
    for path in ('/api/extensions', '/api/scenes', '/api/widget-state',
                 '/api/marketplace/list', '/api/extensions/health'):
        assert anonymous.get(path).status_code == 403, path


def test_health_reports_version(client):
    from coreframe.config import APP_VERSION
    payload = client.get('/api/health').get_json()
    assert payload['status'] == 'ok'
    assert payload['version'] == APP_VERSION
    assert 'extensions' in payload
    assert 'clients' in payload


def test_extensions_endpoint_returns_an_object(client):
    payload = client.get('/api/extensions').get_json()
    assert isinstance(payload, dict)


def test_engine_route_offers_and_selects_native_shell(client, app_module):
    host = app_module
    old_get = getattr(host, '_engine_get_callback', None)
    old_set = getattr(host, '_engine_set_callback', None)
    seen = []

    def fake_get():
        return {
            'engine': 'webview2', 'mode': 'native', 'active': 'webview2',
            'active_mode': 'webview2', 'native': {'available': True},
            'blitz': {'available': True}, 'servo': {'available': False},
            'restart_required': True,
        }

    def fake_set(engine):
        seen.append(engine)

    host._engine_get_callback = fake_get
    host._engine_set_callback = fake_set
    try:
        shown = client.get('/api/engine').get_json()
        assert shown['mode'] == 'native'
        assert shown['native']['available'] is True

        selected = client.post('/api/engine', json={'engine': 'native'})
        assert selected.status_code == 200
        assert seen == ['native']
        assert selected.get_json()['mode'] == 'native'

        blitz = client.post('/api/engine', json={'engine': 'blitz'})
        assert blitz.status_code == 200
        assert seen == ['native', 'blitz']

        def refuse(_engine):
            raise RuntimeError('cf-native binary not found')

        host._engine_set_callback = refuse
        refused = client.post('/api/engine', json={'engine': 'native'})
        assert refused.status_code == 400
        assert 'not found' in refused.get_json()['error']
        assert client.post('/api/engine', json={'engine': 'nope'}).status_code == 400
    finally:
        host._engine_get_callback = old_get
        host._engine_set_callback = old_set


def test_scene_roundtrip(client):
    created = client.post('/api/scenes').get_json()
    assert created['ok'] is True
    assert created['id'].startswith('scene_')

    scenes = client.get('/api/scenes').get_json()
    assert created['id'] in scenes['scenes']
    assert scenes['scenes'][created['id']]['cols'] == 12
    assert scenes['active'] in scenes['scenes']


def test_extension_payload_carries_description():
    """The native shell's generic card renders the manifest description,
    so the one payload builder must not drop it."""
    from coreframe.routes.api.status import _ext_payload
    payload = _ext_payload('demo', {'name': 'Demo', 'description': 'Does things',
                                    'icon': 'cpu', 'widgets': [],
                                    'menu_items': [{'label': 'Go', 'action': 'go'}]},
                           {'level': 0})
    assert payload['description'] == 'Does things'
    assert payload['icon'] == 'cpu'
    assert payload['menu_items'][0]['action'] == 'go'


def test_scene_icon_size_and_delete(client):
    """The native context menu drives exactly these three calls."""
    created = client.post('/api/scenes').get_json()
    sid = created['id']
    assert client.put(f'/api/scenes/{sid}',
                      json={'label': 'cpu', 'image': None}).status_code == 200
    assert client.put(f'/api/scenes/{sid}',
                      json={'cols': 8, 'rows': 4}).status_code == 200
    scene = client.get('/api/scenes').get_json()['scenes'][sid]
    assert scene['label'] == 'cpu'
    assert (scene['cols'], scene['rows']) == (8, 4)
    assert client.delete(f'/api/scenes/{sid}').status_code == 200
    assert sid not in client.get('/api/scenes').get_json()['scenes']
    # The default scene is never deletable.
    assert client.delete('/api/scenes/default').status_code == 400


def test_widget_state_roundtrip(client):
    payload = {
        'scenes': {'only': {'label': 'home', 'name': 'Only', 'cols': 12, 'rows': 6, 'widgets': {}}},
        'activeScene': 'only',
        'sceneOrder': ['only'],
    }
    assert client.post('/api/widget-state', json=payload).status_code == 200

    back = client.get('/api/widget-state').get_json()
    assert back['activeScene'] == 'only'
    assert 'only' in back['scenes']


def test_unknown_extension_action_is_404(client):
    response = client.get('/api/extension/not_installed/get_value')
    assert response.status_code == 404


def test_blitz_bridge_requires_its_query_token(app_module):
    anonymous = app_module.app.test_client()
    response = anonymous.get('/api/blitz/call', query_string={
        'path': '/api/health', 'method': 'GET'})
    assert response.status_code == 403


def test_blitz_bridge_replays_get_and_post(client):
    import json
    from coreframe.auth import get_token
    token = get_token()
    headers = json.dumps({'Content-Type': 'application/json'})

    health = client.get('/api/blitz/call', query_string={
        'token': token, 'path': '/api/health', 'method': 'GET',
        'headers': headers, 'body': ''})
    assert health.status_code == 200
    wrapped = health.get_json()
    assert wrapped['status'] == 200
    assert 'version' in json.loads(wrapped['body'])

    body = json.dumps({'id': 'blitz-test', 'ttl': 30, 'reason': 'probe'})
    lease = client.get('/api/blitz/call', query_string={
        'token': token, 'path': '/api/window/keepalive', 'method': 'POST',
        'headers': headers, 'body': body})
    assert lease.status_code == 200
    inner = lease.get_json()
    assert inner['status'] == 200
    assert json.loads(inner['body'])['ok'] is True


def test_blitz_bridge_rejects_paths_outside_the_api(client):
    from coreframe.auth import get_token
    token = get_token()
    for path in ('/ext-static/x/y.js', 'https://evil.example/api/x',
                 '/api/blitz/call', '/api/../api/health'):
        response = client.get('/api/blitz/call', query_string={
            'token': token, 'path': path, 'method': 'GET'})
        assert response.status_code == 400, path


def test_blitz_realtime_returns_latest_updates(client):
    data = client.get('/api/blitz/realtime').get_json()
    assert isinstance(data, dict)


def test_blitz_reload_route_invokes_callback(client, app_module):
    old = getattr(app_module, '_blitz_reload_callback', None)
    seen = []
    app_module._blitz_reload_callback = lambda: seen.append(1)
    try:
        response = client.post('/api/blitz/reload')
        assert response.status_code == 200
        assert response.get_json()['ok'] is True
        assert seen == [1]
    finally:
        if old is None:
            try:
                del app_module._blitz_reload_callback
            except AttributeError:
                pass
        else:
            app_module._blitz_reload_callback = old


def test_blitz_file_dialog_returns_host_file(client, tmp_path, monkeypatch):
    import base64
    sample = tmp_path / 'sample.txt'
    sample.write_bytes(b'hello blitz')
    monkeypatch.setenv('COREFRAME_BLITZ_TEST_FILES', str(sample))
    response = client.post('/api/blitz/file_dialog', json={'multiple': True})
    assert response.status_code == 200
    files = response.get_json()['files']
    assert files[0]['name'] == 'sample.txt'
    assert base64.b64decode(files[0]['data']) == b'hello blitz'
