"""Global hotkey: combo parsing, config, palette routes, Linux fallback.

RegisterHotKey/XGrabKey are never exercised here: the listener is only
started in its disabled and Wayland-fallback states, which grab nothing.
"""
import json

import pytest

from coreframe.host import hotkey


@pytest.fixture(autouse=True)
def clean_hotkey_state():
    hotkey.stop_listener()
    hotkey.clear_pending()
    yield
    hotkey.stop_listener()
    hotkey.clear_pending()


@pytest.fixture()
def config_path(tmp_path, monkeypatch):
    """Point the settings routes at a throwaway DATA_DIR."""
    monkeypatch.setattr('coreframe.config.DATA_DIR', str(tmp_path))
    return tmp_path / 'coreframe.json'


# ── Combo parsing ───────────────────────────────────────────────────────────

@pytest.mark.parametrize('combo,expected', [
    ('alt+space', 'alt+space'),
    ('ctrl+space', 'ctrl+space'),
    ('alt+grave', 'alt+grave'),
    ('ctrl+alt+space', 'ctrl+alt+space'),
    ('Alt+Space', 'alt+space'),
    ('space+alt', 'alt+space'),
    ('shift+ctrl+k', 'ctrl+shift+k'),
    ('win+space', 'win+space'),
    ('super+`', 'win+grave'),
    ('control+f5', 'ctrl+f5'),
])
def test_parse_supported_combos(combo, expected):
    assert hotkey.normalize_combo(combo) == expected


@pytest.mark.parametrize('combo', [
    '', 'space', 'alt', 'alt+', 'alt+alt+space', 'hyper+space',
    'alt+space+tab', 'alt+unknownkey', None, 42,
])
def test_parse_rejects_unusable_combos(combo):
    with pytest.raises(ValueError):
        hotkey.normalize_combo(combo)


def test_platform_codes_for_default_combo():
    mods, key = hotkey.parse_combo('alt+space')
    assert hotkey.windows_codes(mods, key) == (0x0001, 0x20)
    assert hotkey.x11_codes(mods, key) == (8, 0x20)
    mods, key = hotkey.parse_combo('ctrl+alt+grave')
    assert hotkey.windows_codes(mods, key) == (0x0003, 0xC0)
    assert hotkey.x11_codes(mods, key) == (12, 0x60)


# ── Config ──────────────────────────────────────────────────────────────────

def test_config_defaults_when_file_missing(tmp_path):
    settings = hotkey.load_settings(str(tmp_path / 'coreframe.json'))
    assert settings == {'enabled': True, 'combo': 'alt+space', 'error': None}


def test_config_save_preserves_other_keys_and_can_disable(tmp_path):
    path = tmp_path / 'coreframe.json'
    path.write_text(json.dumps({'window_mode': 'frameless', 'engine': 'servo'}),
                    encoding='utf-8')
    hotkey.save_settings(False, 'ctrl+space', str(path))
    data = json.loads(path.read_text(encoding='utf-8'))
    assert data['window_mode'] == 'frameless'
    assert data['engine'] == 'servo'
    assert data['hotkey'] == {'enabled': False, 'combo': 'ctrl+space'}
    assert hotkey.load_settings(str(path))['enabled'] is False


def test_config_invalid_stored_combo_is_reported(tmp_path):
    path = tmp_path / 'coreframe.json'
    path.write_text(json.dumps({'hotkey': {'enabled': True, 'combo': 'banana'}}),
                    encoding='utf-8')
    settings = hotkey.load_settings(str(path))
    assert settings['combo'] == 'banana'
    assert settings['error']
    status = hotkey.status(str(path), platform='windows')
    assert status['state'] == 'failed'
    assert status['registered'] is False


# ── Pending action ──────────────────────────────────────────────────────────

def test_pending_action_is_taken_once():
    hotkey.set_pending('palette')
    pending = hotkey.take_pending()
    assert pending['action'] == 'palette'
    assert pending['timestamp'] > 0
    assert hotkey.take_pending() is None


def test_stale_pending_action_is_dropped():
    hotkey.set_pending('palette')
    hotkey._pending['timestamp'] -= hotkey.PENDING_TTL_SECONDS + 1
    assert hotkey.take_pending() is None


# ── Listener states that grab nothing ───────────────────────────────────────

def test_linux_wayland_is_fallback_with_instructions(tmp_path):
    status = hotkey.start_listener(
        path=str(tmp_path / 'coreframe.json'), platform='linux',
        env={'WAYLAND_DISPLAY': 'wayland-1', 'DISPLAY': ':0'})
    assert status['state'] == 'fallback'
    assert status['registered'] is False
    assert 'coreframe --palette' in status['fallback_instructions']


def test_linux_without_display_is_fallback(tmp_path):
    status = hotkey.status(str(tmp_path / 'coreframe.json'),
                           platform='linux', env={})
    assert status['state'] == 'fallback'
    assert status['platform'] == 'linux'
    assert 'coreframe --palette' in status['fallback_instructions']


def test_disabled_hotkey_starts_no_listener(tmp_path):
    path = str(tmp_path / 'coreframe.json')
    hotkey.save_settings(False, 'alt+space', path)
    status = hotkey.start_listener(path=path, platform='windows')
    assert status['state'] == 'disabled'
    assert status['enabled'] is False
    assert status['registered'] is False
    assert hotkey._thread is None


def test_post_palette_sends_token_header(monkeypatch):
    calls = []

    class FakeResponse:
        status = 200

        def __init__(self, payload=b''):
            self._payload = payload

        def read(self):
            return self._payload

        def __enter__(self):
            return self

        def __exit__(self, *args):
            return False

    def fake_urlopen(req, timeout=None):
        url = req.full_url if hasattr(req, 'full_url') else req
        calls.append(req)
        if url.endswith('/api/token'):
            return FakeResponse(b'{"token": "abc123"}')
        return FakeResponse(b'{"ok": true}')

    monkeypatch.setattr(hotkey.urllib.request, 'urlopen', fake_urlopen)
    assert hotkey.post_palette() is True
    assert calls[1].full_url == 'http://127.0.0.1:8420/api/window/palette'
    assert calls[1].get_header('X-coreframe-token') == 'abc123'


# ── Routes ──────────────────────────────────────────────────────────────────

def test_palette_route_wakes_host_emits_and_pends(client, app_module, monkeypatch):
    focused = []
    emitted = []
    monkeypatch.setattr(app_module, '_focus_callback', lambda: focused.append(1))
    monkeypatch.setattr(app_module.socketio, 'emit',
                        lambda event, data=None: emitted.append((event, data)))
    response = client.post('/api/window/palette')
    assert response.status_code == 200
    assert response.get_json() == {'ok': True, 'action': 'palette'}
    assert focused == [1]
    assert emitted == [('host_hotkey', {'action': 'palette'})]

    pending = client.get('/api/window/pending-action').get_json()
    assert pending['action'] == 'palette'
    assert pending['pending'] is True
    assert client.get('/api/window/pending-action').get_json()['action'] is None


def test_hotkey_routes_need_the_token(app_module):
    anonymous = app_module.app.test_client()
    assert anonymous.post('/api/window/palette').status_code == 403
    assert anonymous.get('/api/window/pending-action').status_code == 403
    assert anonymous.get('/api/settings/hotkey').status_code == 403
    assert anonymous.put('/api/settings/hotkey', json={}).status_code == 403


def test_settings_route_roundtrip(client, config_path):
    status = client.get('/api/settings/hotkey').get_json()
    assert status['enabled'] is True
    assert status['combo'] == 'alt+space'
    assert status['platform'] in ('windows', 'linux', 'other')
    assert status['registered'] is False
    assert 'fallback_instructions' in status

    # The test process never started the listener, so a PUT must not grab one.
    updated = client.put('/api/settings/hotkey',
                         json={'enabled': False, 'combo': 'ctrl+alt+space'})
    assert updated.status_code == 200
    payload = updated.get_json()
    assert payload['enabled'] is False
    assert payload['combo'] == 'ctrl+alt+space'
    assert payload['state'] == 'disabled'
    assert hotkey._thread is None
    saved = json.loads(config_path.read_text(encoding='utf-8'))
    assert saved['hotkey'] == {'enabled': False, 'combo': 'ctrl+alt+space'}


def test_settings_route_rejects_bad_input(client, config_path):
    assert client.put('/api/settings/hotkey',
                      json={'combo': 'banana'}).status_code == 400
    assert client.put('/api/settings/hotkey',
                      json={'enabled': 'yes'}).status_code == 400
    assert client.put('/api/settings/hotkey', data='nope',
                      content_type='application/json').status_code == 400
