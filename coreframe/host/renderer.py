"""Renderer sleep policy: leases and the audio probe decide when the WebView may park.

The launcher owns the COM calls (TrySuspendAsync, IsVisible, Resume); this module
owns the decision, so the policy is testable without a window. Suspending the
renderer is what releases its memory, and it also stops every script timer and
the page's audio output (pitfall 50), so a live extension has to be able to veto
it: a lease says "still working", the audio probe says "still playing".
"""
import threading
import time

DEFAULT_TTL_S = 600.0    # a lease the page forgot to release expires on its own
MAX_TTL_S = 7200.0


class LeaseRegistry:
    """Named leases with a deadline; empty means the renderer may sleep."""

    def __init__(self, clock=time.monotonic):
        self._clock = clock
        self._lock = threading.Lock()
        self._leases = {}          # id -> {'expires': float, 'reason': str}
        self._probe = {'audio': None, 'suspended': None, 'at': 0.0}
        self._state = 'awake'
        self._why = ''

    # ── leases ─────────────────────────────────────────────────────

    def claim(self, lease_id, ttl_s=DEFAULT_TTL_S, reason=''):
        lease_id = str(lease_id or '').strip()
        if not lease_id:
            return {}
        try:
            ttl = float(ttl_s)
        except (TypeError, ValueError):
            ttl = DEFAULT_TTL_S
        if ttl <= 0:
            return self.release(lease_id)
        ttl = min(max(ttl, 1.0), MAX_TTL_S)
        with self._lock:
            existing = self._leases.get(lease_id) or {}
            self._leases[lease_id] = {
                'expires': self._clock() + ttl,
                'reason': str(reason or existing.get('reason') or '')[:120],
            }
        return self.active()

    def release(self, lease_id):
        with self._lock:
            self._leases.pop(str(lease_id or '').strip(), None)
        return self.active()

    def active(self):
        now = self._clock()
        with self._lock:
            for key, value in list(self._leases.items()):
                if value['expires'] <= now:
                    del self._leases[key]
            return {k: dict(v) for k, v in self._leases.items()}

    # ── probe and state, written by the host ───────────────────────

    def set_probe(self, audio=None, suspended=None):
        with self._lock:
            if audio is not None:
                self._probe['audio'] = bool(audio)
            if suspended is not None:
                self._probe['suspended'] = bool(suspended)
            self._probe['at'] = time.time()

    def set_state(self, state, why=''):
        with self._lock:
            self._state = str(state)
            self._why = str(why or '')

    @property
    def state(self):
        with self._lock:
            return self._state

    def snapshot(self):
        leases = self.active()
        with self._lock:
            probe = dict(self._probe)
            state = self._state
            why = self._why
        return {
            'state': state,
            'why': why,
            'leases': {k: v.get('reason', '') for k, v in leases.items()},
            'audio': probe.get('audio'),
            'suspended': probe.get('suspended'),
            'probed_at': probe.get('at', 0.0),
        }


def sleep_decision(leases, audio_playing):
    """('live', reason) while anything still works, ('sleep', '') otherwise."""
    active = leases.active() if hasattr(leases, 'active') else dict(leases or {})
    if active:
        return 'live', 'lease: ' + ', '.join(sorted(active))
    if audio_playing:
        return 'live', 'audio playing'
    return 'sleep', ''


# One registry per process: the launcher writes the probe, the routes read it.
leases = LeaseRegistry()
