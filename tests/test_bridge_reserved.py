import importlib

import pytest

from coreframe.extensions import bridge


def test_bridge_reserved_names_are_reported():
    assert bridge.is_reserved_action('start')
    assert bridge.is_reserved_action('stop')
    assert bridge.is_reserved_action('on_stop')
    assert bridge.is_reserved_action('_private')
    assert not bridge.is_reserved_action('start_recording')


def test_bridge_getattr_refuses_reserved_names():
    b = object.__new__(bridge.SubprocessBridge)
    with pytest.raises(AttributeError):
        getattr(b, 'start')
    assert callable(getattr(b, 'start_recording'))


def test_action_route_explains_reserved_name(client, monkeypatch):
    actions = importlib.import_module('coreframe.routes.api.actions')

    class FakeBridge:
        pass

    monkeypatch.setattr(actions, 'extensions', {
        'fake_ext': {
            'config': {'name': 'Fake', 'permissions': {'level': 'basic'}},
            'instance': FakeBridge(),
        },
    })
    response = client.get('/api/extension/fake_ext/start')
    assert response.status_code == 404
    payload = response.get_json()
    assert payload.get('reserved') is True
    assert 'reserved by the bridge' in payload['error']

    missing = client.get('/api/extension/fake_ext/no_such_action')
    assert missing.status_code == 404
    assert 'reserved' not in (missing.get_json() or {})
    assert 'not found' in missing.get_json()['error']
