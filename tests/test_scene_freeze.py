"""Scene freezing: policy, job membership and the real Windows suspend round-trip."""
import subprocess
import sys
import time

import pytest

from coreframe.extensions.scene_freeze import (
    SceneFreeze, active_visible_ids, known_scene_ids, should_freeze,
)
from coreframe.extensions import winjob


def state(active, scenes):
    return {'activeScene': active, 'scenes': scenes}


CFG = {'widgets': [{'id': 'x'}]}


def test_policy_uses_the_active_scene_not_any_scene():
    data = state('a', {
        'a': {'widgets': {'x': {'hidden': False}, 'y': {'hidden': True}}},
        'b': {'widgets': {'z': {'hidden': False}}},
    })
    assert active_visible_ids(data) == {'x'}
    assert known_scene_ids(data) == {'x', 'y', 'z'}
    assert should_freeze('x', CFG, data, set()) is False
    assert should_freeze('y', CFG, data, set()) is True
    assert should_freeze('z', CFG, data, set()) is True
    assert should_freeze('unplaced', CFG, data, set()) is False


def test_opt_out_no_widgets_and_wake_keep_processes_running():
    data = state('a', {'a': {'widgets': {'x': {'hidden': True}}}})
    assert should_freeze('x', CFG, data, set()) is True
    assert should_freeze('x', {'widgets': []}, data, set()) is False
    assert should_freeze('x', {'widgets': [{'id': 'x'}], 'scene_freeze': False}, data, set()) is False
    assert should_freeze('x', CFG, data, {'x'}) is False


def test_unknown_state_never_freezes():
    assert active_visible_ids({}) is None
    assert should_freeze('x', CFG, {}, set()) is False
    assert should_freeze('x', None, state('a', {'a': {'widgets': {'x': {'hidden': True}}}}), set()) is False


def test_active_route_is_a_pin_or_a_ttl_lease(client):
    from coreframe.extensions.scene_freeze import scene_freeze
    ext_id = 'test_active_route'
    try:
        assert client.get(f'/api/extensions/{ext_id}/active').get_json()['active'] is False
        pinned = client.post(f'/api/extensions/{ext_id}/active',
                             json={'pinned': True, 'reason': 'tests'}).get_json()
        assert pinned['active'] and pinned['pinned'] and pinned['reason'] == 'tests'
        leased = client.post(f'/api/extensions/{ext_id}/active',
                             json={'ttl': 30, 'reason': 'job'}).get_json()
        assert leased['active'] and not leased['pinned'] and leased['expires_in'] > 0
        released = client.post(f'/api/extensions/{ext_id}/active',
                               json={'pinned': False}).get_json()
        assert released['active'] is False
    finally:
        scene_freeze.release_active(ext_id)


@pytest.mark.skipif(not winjob.IS_WIN, reason='Windows job objects and NtSuspendProcess')
def test_windows_freeze_stops_work_and_resume_restarts_it(tmp_path):
    marker = tmp_path / 'ticks.bin'
    leaf = (
        'import sys, time\n'
        'with open(sys.argv[1], "ab", buffering=0) as handle:\n'
        '    while True:\n'
        '        handle.write(b"x")\n'
        '        time.sleep(0.02)\n'
    )
    script = (
        'import subprocess, sys, time\n'
        'time.sleep(0.4)\n'
        'subprocess.Popen([sys.executable, "-c", %r, sys.argv[1]],\n'
        '    creationflags=0x08000000 | 0x00000008,\n'
        '    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,\n'
        '    stdin=subprocess.DEVNULL)\n'
        'time.sleep(60)\n'
    ) % leaf
    child = subprocess.Popen([
        sys.executable, '-c', script, str(marker),
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    manager = SceneFreeze(
        state_path=str(tmp_path / 'freeze.json'),
        widget_state_path=str(tmp_path / 'widget_state.json'),
    )
    frozen = state('a', {'a': {'widgets': {'probe': {'hidden': True}}},
                         'b': {'widgets': {'probe': {'hidden': False}}}})
    registry = {'probe': {'config': CFG}}
    try:
        manager.register('probe', child.pid)
        manager.reconcile(state=frozen, registry=registry)
        assert not manager.is_frozen('probe'), 'a starting runner must not be parked'
        manager.mark_ready('probe', child.pid)
        deadline = time.time() + 5
        while not marker.exists() or marker.stat().st_size < 3:
            assert time.time() < deadline, 'child did not start writing'
            time.sleep(0.05)

        manager.reconcile(state=frozen, registry=registry)
        assert manager.is_frozen('probe')
        manager.claim_active('probe', pinned=True)
        assert manager.active_state('probe')['pinned'] is True
        assert not manager.is_frozen('probe')
        manager.release_active('probe')
        manager.reconcile(state=frozen, registry=registry)
        assert manager.is_frozen('probe')
        manager.thaw_all()
        assert not manager.is_frozen('probe')
        assert manager.park_after_stop() >= 1
        assert manager.is_frozen('probe')
        frozen_pids = manager.snapshot()['extensions']['probe']['frozen']
        assert child.pid in frozen_pids
        assert len(frozen_pids) >= 2
        time.sleep(0.25)
        first = marker.stat().st_size
        time.sleep(0.35)
        assert marker.stat().st_size == first, 'a frozen process kept working'

        visible = state('b', {'a': {'widgets': {'probe': {'hidden': True}}},
                               'b': {'widgets': {'probe': {'hidden': False}}}})
        manager.reconcile(state=visible, registry=registry)
        assert not manager.is_frozen('probe')
        time.sleep(0.35)
        assert marker.stat().st_size > first, 'a resumed process did not continue'
        manager.reconcile(state=frozen, registry=registry)
        assert manager.is_frozen('probe')
    finally:
        manager.reset()
        if child.poll() is None:
            subprocess.run(['taskkill', '/F', '/T', '/PID', str(child.pid)],
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


@pytest.mark.skipif(not winjob.IS_WIN, reason='Windows job objects')
def test_job_keeps_a_detached_grandchild_after_its_launcher_exits():
    leaf = (
        'import time\n'
        'while True:\n'
        '    time.sleep(0.2)\n'
    )
    spawner = (
        'import subprocess, sys, time\n'
        'subprocess.Popen([sys.executable, "-c", %r],\n'
        '    creationflags=0x08000000 | 0x00000008,\n'
        '    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,\n'
        '    stdin=subprocess.DEVNULL)\n'
        'time.sleep(0.3)\n'
    ) % leaf
    job = winjob.WinJob()
    launcher = subprocess.Popen([
        sys.executable, '-c', spawner,
    ], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        assert job.assign(launcher.pid)
        launcher.wait(timeout=10)
        deadline = time.time() + 5
        pids = []
        while time.time() < deadline:
            pids = [pid for pid in job.pids() if winjob.process_alive(pid)]
            if pids:
                break
            time.sleep(0.1)
        assert pids, 'the detached grandchild escaped the job'
    finally:
        for pid in job.pids():
            if winjob.process_alive(pid):
                subprocess.run(['taskkill', '/F', '/PID', str(pid)],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        job.close()
