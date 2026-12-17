"""Workspaces v1: CRUD, restore, validation and on-disk persistence."""
import json
from pathlib import Path

import pytest

STATE_A = {
    'scenes': {
        'default': {'label': 'home', 'name': 'Default', 'image': None,
                    'cols': 12, 'rows': 6,
                    'widgets': {'fortune_cookie': {'col': 1, 'row': 1, 'w': 2, 'h': 1, 'hidden': False}}},
        'focus': {'label': 'target', 'name': 'Focus', 'image': None,
                  'cols': 12, 'rows': 6, 'widgets': {}},
    },
    'activeScene': 'focus',
    'sceneOrder': ['focus', 'default'],
    'customLayoutKey': {'kept': True},
}

STATE_B = {
    'scenes': {
        'default': {'label': 'home', 'name': 'Default', 'image': None,
                    'cols': 12, 'rows': 6, 'widgets': {}},
    },
    'activeScene': 'default',
    'sceneOrder': ['default'],
}


@pytest.fixture(autouse=True)
def workspace_files(data_dir):
    """Isolate workspaces.json + widget_state.json, restoring whatever was there."""
    paths = [data_dir / 'workspaces.json', data_dir / 'widget_state.json']
    saved = {p: p.read_bytes() if p.exists() else None for p in paths}
    for p in paths:
        p.unlink(missing_ok=True)
    yield
    for p, content in saved.items():
        if content is None:
            p.unlink(missing_ok=True)
        else:
            p.write_bytes(content)


def write_state(data_dir, state):
    (data_dir / 'widget_state.json').write_text(json.dumps(state), encoding='utf-8')


def create(client, name='Morning'):
    res = client.post('/api/workspaces', json={'name': name})
    assert res.status_code == 201, res.get_json()
    return res.get_json()['workspace']


def test_create_list_and_snapshot_on_disk(client, data_dir):
    write_state(data_dir, STATE_A)
    ws = create(client)
    assert ws['name'] == 'Morning'
    assert ws['scene_count'] == 2
    assert ws['activeScene'] == 'focus'
    assert 'snapshot' not in ws

    listed = client.get('/api/workspaces').get_json()['workspaces']
    assert [w['id'] for w in listed] == [ws['id']]

    store = json.loads((data_dir / 'workspaces.json').read_text(encoding='utf-8'))
    snapshot = store['workspaces'][0]['snapshot']
    assert snapshot['scenes'] == STATE_A['scenes']
    assert snapshot['activeScene'] == 'focus'
    assert snapshot['sceneOrder'] == ['focus', 'default']
    assert snapshot['widget_state'] == STATE_A
    assert not (data_dir / 'workspaces.json.tmp').exists()


def test_restore_applies_state_and_emits(client, data_dir, app_module, monkeypatch):
    write_state(data_dir, STATE_A)
    ws = create(client)
    write_state(data_dir, STATE_B)

    emitted = []
    monkeypatch.setattr(app_module.socketio, 'emit',
                        lambda event, payload=None, **kw: emitted.append((event, payload)))
    res = client.post(f"/api/workspaces/{ws['id']}/restore")
    assert res.status_code == 200, res.get_json()
    assert emitted == [('workspace_restored', {'id': ws['id'], 'name': 'Morning'})]

    restored = client.get('/api/widget-state').get_json()
    assert restored == STATE_A
    scenes = client.get('/api/scenes').get_json()
    assert scenes['active'] == 'focus'
    assert set(scenes['scenes']) == {'default', 'focus'}


def test_rename_and_delete(client, data_dir):
    write_state(data_dir, STATE_A)
    ws = create(client)
    other = create(client, 'Evening')

    res = client.post(f"/api/workspaces/{ws['id']}/rename", json={'name': '  Deep work  '})
    assert res.status_code == 200
    assert res.get_json()['workspace']['name'] == 'Deep work'

    res = client.post(f"/api/workspaces/{ws['id']}/rename", json={'name': 'evening'})
    assert res.status_code == 409

    assert client.delete(f"/api/workspaces/{other['id']}").status_code == 200
    names = [w['name'] for w in client.get('/api/workspaces').get_json()['workspaces']]
    assert names == ['Deep work']
    assert client.delete(f"/api/workspaces/{other['id']}").status_code == 404


def test_name_validation(client, data_dir):
    write_state(data_dir, STATE_A)
    for bad in ('', '   ', 'x' * 81, 'a\nb', 42, None):
        res = client.post('/api/workspaces', json={'name': bad})
        assert res.status_code == 400, (bad, res.get_json())
    assert client.post('/api/workspaces', json={}).status_code == 400

    create(client, 'Morning')
    assert client.post('/api/workspaces', json={'name': 'MORNING'}).status_code == 409


def test_id_validation(client, data_dir):
    write_state(data_dir, STATE_A)
    for bad_id in ('nope', 'ws_xyz', 'ws_123', 'ws_' + 'A' * 12):
        assert client.post(f'/api/workspaces/{bad_id}/restore').status_code == 400
        assert client.delete(f'/api/workspaces/{bad_id}').status_code == 400
    unknown = 'ws_' + '0' * 12
    assert client.post(f'/api/workspaces/{unknown}/restore').status_code == 404
    assert client.post(f'/api/workspaces/{unknown}/rename',
                       json={'name': 'X'}).status_code == 404
    assert client.delete(f'/api/workspaces/{unknown}').status_code == 404


def test_create_without_layout_is_rejected(client, data_dir):
    assert client.post('/api/workspaces', json={'name': 'Empty'}).status_code == 400
    write_state(data_dir, {'scenes': {}, 'activeScene': None})
    assert client.post('/api/workspaces', json={'name': 'Empty'}).status_code == 400
    assert client.get('/api/workspaces').get_json()['workspaces'] == []


def test_workspace_limit(client, data_dir):
    from coreframe.routes.workspaces import MAX_WORKSPACES
    write_state(data_dir, STATE_A)
    store = {'version': 1, 'workspaces': [
        {'id': 'ws_%012x' % i, 'name': 'W%d' % i, 'created': None, 'updated': None,
         'snapshot': {'scenes': STATE_A['scenes'], 'activeScene': 'focus',
                      'sceneOrder': [], 'widget_state': STATE_A}}
        for i in range(MAX_WORKSPACES)
    ]}
    (data_dir / 'workspaces.json').write_text(json.dumps(store), encoding='utf-8')
    assert client.post('/api/workspaces', json={'name': 'One more'}).status_code == 409


def test_corrupt_store_is_never_overwritten(client, data_dir):
    write_state(data_dir, STATE_A)
    path = data_dir / 'workspaces.json'
    path.write_text('{not json', encoding='utf-8')
    assert client.get('/api/workspaces').status_code == 500
    assert client.post('/api/workspaces', json={'name': 'Morning'}).status_code == 500
    assert path.read_text(encoding='utf-8') == '{not json'


def test_persistence_across_reload(client, data_dir):
    write_state(data_dir, STATE_A)
    ws = create(client)
    # A fresh read from disk (what a restart sees) carries the same workspace.
    from coreframe.routes import workspaces
    store = workspaces._load_store()
    assert [w['id'] for w in store['workspaces']] == [ws['id']]
    assert Path(workspaces.WORKSPACES_PATH) == data_dir / 'workspaces.json'


def test_workspaces_require_auth(app_module):
    bare = app_module.app.test_client()
    assert bare.get('/api/workspaces').status_code == 403
