"""Workspaces v1: named snapshots of the whole dashboard layout.

A workspace stores the full widget state (scenes, active scene, scene order
and every other layout key) in DATA_DIR/workspaces.json. Restoring writes
that state back and emits ``workspace_restored`` so the page reloads its
layout. Operating-system windows are deliberately out of scope for v1: only
CoreFrame's own scenes and widget layout are saved and restored.
"""
import copy
import json
import os
import re
import threading
import uuid
from datetime import datetime, timezone

from flask import request, jsonify

from coreframe.config import log, DATA_DIR
from coreframe.routes.widgets import load_widget_state, save_widget_state

WORKSPACES_PATH = os.path.join(DATA_DIR, 'workspaces.json')
MAX_WORKSPACES = 50
MAX_NAME_LENGTH = 80
_ID_RE = re.compile(r'^ws_[0-9a-f]{12}$')
_lock = threading.Lock()


class _CorruptStore(Exception):
    pass


def _now():
    return datetime.now(timezone.utc).isoformat(timespec='seconds')


def _validate_name(raw):
    if not isinstance(raw, str):
        return None
    name = raw.strip()
    if not name or len(name) > MAX_NAME_LENGTH:
        return None
    if any(ord(ch) < 0x20 or ord(ch) == 0x7f for ch in name):
        return None
    return name


def _load_store():
    try:
        with open(WORKSPACES_PATH, encoding='utf-8') as f:
            store = json.load(f)
    except FileNotFoundError:
        return {'version': 1, 'workspaces': []}
    except (OSError, ValueError) as e:
        raise _CorruptStore(str(e))
    if not isinstance(store, dict) or not isinstance(store.get('workspaces'), list):
        raise _CorruptStore('unexpected shape')
    store['workspaces'] = [w for w in store['workspaces'] if isinstance(w, dict)]
    return store


def _save_store(store):
    # Atomic replace: a crash mid-write must not truncate the only copy.
    os.makedirs(os.path.dirname(WORKSPACES_PATH), exist_ok=True)
    tmp = WORKSPACES_PATH + '.tmp'
    with open(tmp, 'w', encoding='utf-8') as f:
        json.dump(store, f, indent=2, ensure_ascii=False)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, WORKSPACES_PATH)


def _summary(ws):
    snapshot = ws.get('snapshot') if isinstance(ws.get('snapshot'), dict) else {}
    scenes = snapshot.get('scenes') if isinstance(snapshot.get('scenes'), dict) else {}
    return {
        'id': ws.get('id'),
        'name': ws.get('name'),
        'created': ws.get('created'),
        'updated': ws.get('updated'),
        'scene_count': len(scenes),
        'activeScene': snapshot.get('activeScene'),
    }


def _find(store, ws_id):
    for ws in store['workspaces']:
        if ws.get('id') == ws_id:
            return ws
    return None


def _name_taken(store, name, exclude_id=None):
    folded = name.casefold()
    return any(
        isinstance(w.get('name'), str) and w['name'].casefold() == folded
        and w.get('id') != exclude_id
        for w in store['workspaces']
    )


def _snapshot_current():
    state = load_widget_state()
    if not isinstance(state, dict):
        state = {}
    scenes = state.get('scenes')
    if not isinstance(scenes, dict) or not scenes:
        return None
    active = state.get('activeScene')
    if active not in scenes:
        active = next(iter(scenes))
    order = [sid for sid in state.get('sceneOrder') or [] if sid in scenes]
    order += [sid for sid in scenes if sid not in order]
    return {
        'scenes': copy.deepcopy(scenes),
        'activeScene': active,
        'sceneOrder': order,
        'widget_state': copy.deepcopy(state),
    }


def _apply_snapshot(snapshot):
    if not isinstance(snapshot, dict):
        return False
    scenes = snapshot.get('scenes')
    if not isinstance(scenes, dict) or not scenes:
        return False
    active = snapshot.get('activeScene')
    if active not in scenes:
        active = next(iter(scenes))
    state = snapshot.get('widget_state')
    restored = copy.deepcopy(state) if isinstance(state, dict) else {}
    restored['scenes'] = copy.deepcopy(scenes)
    restored['activeScene'] = active
    order = snapshot.get('sceneOrder')
    if isinstance(order, list):
        restored['sceneOrder'] = [sid for sid in order if sid in scenes]
    save_widget_state(restored)
    return True


def register_workspace_routes(app, socketio=None):

    def corrupt():
        return jsonify({'error': 'Workspaces file is corrupt; refusing to overwrite it'}), 500

    def lookup(ws_id):
        # Returns (store, workspace, error_response); exactly one of the last two is set.
        if not _ID_RE.match(ws_id or ''):
            return None, None, (jsonify({'error': 'Invalid workspace id'}), 400)
        try:
            store = _load_store()
        except _CorruptStore:
            return None, None, corrupt()
        ws = _find(store, ws_id)
        if ws is None:
            return None, None, (jsonify({'error': 'Workspace not found'}), 404)
        return store, ws, None

    @app.route('/api/workspaces')
    def api_list_workspaces():
        with _lock:
            try:
                store = _load_store()
            except _CorruptStore:
                return corrupt()
            return jsonify({'workspaces': [_summary(w) for w in store['workspaces']]})

    @app.route('/api/workspaces', methods=['POST'])
    def api_create_workspace():
        data = request.get_json(silent=True) or {}
        name = _validate_name(data.get('name'))
        if name is None:
            return jsonify({'error': 'Name must be 1-%d characters' % MAX_NAME_LENGTH}), 400
        with _lock:
            try:
                store = _load_store()
            except _CorruptStore:
                return corrupt()
            if len(store['workspaces']) >= MAX_WORKSPACES:
                return jsonify({'error': 'Workspace limit reached (%d)' % MAX_WORKSPACES}), 409
            if _name_taken(store, name):
                return jsonify({'error': 'A workspace with that name already exists'}), 409
            snapshot = _snapshot_current()
            if snapshot is None:
                return jsonify({'error': 'No layout to save yet: open the dashboard first'}), 400
            now = _now()
            ws = {
                'id': 'ws_' + uuid.uuid4().hex[:12],
                'name': name,
                'created': now,
                'updated': now,
                'snapshot': snapshot,
            }
            store['workspaces'].append(ws)
            _save_store(store)
            return jsonify({'ok': True, 'workspace': _summary(ws)}), 201

    @app.route('/api/workspaces/<ws_id>/restore', methods=['POST'])
    def api_restore_workspace(ws_id):
        with _lock:
            store, ws, error = lookup(ws_id)
            if error:
                return error
            if not _apply_snapshot(ws.get('snapshot')):
                return jsonify({'error': 'Workspace snapshot is invalid'}), 400
            summary = _summary(ws)
        if socketio is not None:
            try:
                socketio.emit('workspace_restored',
                              {'id': summary['id'], 'name': summary['name']})
            except Exception as e:
                log.warning('workspace_restored emit failed: %s', e)
        return jsonify({'ok': True, 'workspace': summary})

    @app.route('/api/workspaces/<ws_id>/rename', methods=['POST'])
    def api_rename_workspace(ws_id):
        data = request.get_json(silent=True) or {}
        name = _validate_name(data.get('name'))
        if name is None:
            return jsonify({'error': 'Name must be 1-%d characters' % MAX_NAME_LENGTH}), 400
        with _lock:
            store, ws, error = lookup(ws_id)
            if error:
                return error
            if _name_taken(store, name, exclude_id=ws_id):
                return jsonify({'error': 'A workspace with that name already exists'}), 409
            ws['name'] = name
            ws['updated'] = _now()
            _save_store(store)
            return jsonify({'ok': True, 'workspace': _summary(ws)})

    @app.route('/api/workspaces/<ws_id>', methods=['DELETE'])
    def api_delete_workspace(ws_id):
        with _lock:
            store, ws, error = lookup(ws_id)
            if error:
                return error
            store['workspaces'] = [w for w in store['workspaces'] if w.get('id') != ws_id]
            _save_store(store)
            return jsonify({'ok': True})
