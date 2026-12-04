"""Renderer sleep policy: a lease or playing audio keeps the WebView awake.

Suspending the renderer is what releases its memory, but it also stops every
script timer and the page's audio output (pitfall 50). An extension with live
work holds a lease; the policy decides, so it is tested here without a window.
"""

from coreframe.host.renderer import LeaseRegistry, sleep_decision


class Clock:
    """A monotonic clock the test moves by hand."""

    def __init__(self):
        self.now = 100.0

    def __call__(self):
        return self.now


def test_empty_registry_lets_the_renderer_sleep():
    assert sleep_decision(LeaseRegistry(clock=Clock()), None) == ('sleep', '')


def test_a_lease_keeps_it_awake_until_released():
    registry = LeaseRegistry(clock=Clock())
    registry.claim('spotzero:audio', 600, 'playing')
    verdict, why = sleep_decision(registry, None)
    assert verdict == 'live'
    assert 'spotzero:audio' in why
    registry.release('spotzero:audio')
    assert sleep_decision(registry, None)[0] == 'sleep'


def test_a_lease_expires_on_its_own():
    clock = Clock()
    registry = LeaseRegistry(clock=clock)
    registry.claim('forgotten', 5)
    clock.now += 4
    assert list(registry.active()) == ['forgotten']
    clock.now += 2
    assert registry.active() == {}


def test_audio_keeps_it_awake_without_a_lease():
    registry = LeaseRegistry(clock=Clock())
    assert sleep_decision(registry, True) == ('live', 'audio playing')
    assert sleep_decision(registry, False)[0] == 'sleep'


def test_unknown_audio_does_not_pin_the_window():
    """A runtime without IsDocumentPlayingAudio must not block every minimize."""
    assert sleep_decision(LeaseRegistry(clock=Clock()), None)[0] == 'sleep'


def test_ttl_is_clamped_and_zero_releases():
    clock = Clock()
    registry = LeaseRegistry(clock=clock)
    registry.claim('long', 10 ** 9)   # clamped to the 2 h ceiling
    clock.now += 7199
    assert 'long' in registry.active()
    clock.now += 1
    assert registry.active() == {}

    registry.claim('now', 600)
    registry.claim('now', 0)
    assert registry.active() == {}


def test_snapshot_reports_state_and_probe():
    registry = LeaseRegistry(clock=Clock())
    registry.claim('x', 60, 'converting')
    registry.set_probe(audio=True, suspended=True)
    registry.set_state('live', 'lease: x')
    snap = registry.snapshot()
    assert snap['state'] == 'live'
    assert snap['why'] == 'lease: x'
    assert snap['leases'] == {'x': 'converting'}
    assert snap['audio'] is True
    assert snap['suspended'] is True


def test_keepalive_route_claims_and_releases(client):
    from coreframe.host.renderer import leases
    lease_id = 'tests:keepalive'
    try:
        claimed = client.post('/api/window/keepalive',
                              json={'id': lease_id, 'ttl': 60, 'reason': 'test'})
        assert claimed.status_code == 200
        assert lease_id in claimed.get_json()['active']
        assert leases.active()[lease_id]['reason'] == 'test'

        state = client.get('/api/window/renderer').get_json()
        assert lease_id in state['leases']
        assert state['state'] in ('awake', 'pending', 'live', 'asleep')

        released = client.post('/api/window/keepalive', json={'id': lease_id, 'ttl': 0})
        assert lease_id not in released.get_json()['active']
        assert lease_id not in leases.active()
    finally:
        leases.release(lease_id)


def test_keepalive_route_delete_releases(client):
    from coreframe.host.renderer import leases
    lease_id = 'tests:delete'
    try:
        client.post('/api/window/keepalive', json={'id': lease_id, 'ttl': 60})
        assert lease_id in leases.active()
        client.delete('/api/window/keepalive', json={'id': lease_id})
        assert lease_id not in leases.active()
    finally:
        leases.release(lease_id)


def test_window_routes_need_the_token(app_module):
    anonymous = app_module.app.test_client()
    assert anonymous.get('/api/window/renderer').status_code == 403
    assert anonymous.post('/api/window/keepalive', json={'id': 'x', 'ttl': 60}).status_code == 403
