"""Scene-scoped suspension of an extension's whole process tree.

Windows job membership follows detached grandchildren that a plain process tree
walk would lose after the launcher exits. The host refuses API calls while the
tree is parked and the health monitor skips it until a scene switch resumes it.
"""
import atexit
import json
import os
import threading
import time

from coreframe.config import DATA_DIR, WIDGET_STATE_PATH, log
from coreframe.extensions import winjob

STATE_PATH = os.path.join(DATA_DIR, 'scene_freeze.json')
TRIM_AFTER_S = 15.0


def active_scene_id(state):
    scenes = state.get('scenes') or {}
    active = state.get('activeScene')
    if active in scenes:
        return active
    if scenes:
        return next(iter(scenes))
    return None


def active_widgets(state):
    active = active_scene_id(state)
    scene = (state.get('scenes') or {}).get(active) if active else None
    return (scene or {}).get('widgets') or {}


def active_visible_ids(state):
    if not state.get('scenes'):
        return None
    return {
        ext_id for ext_id, pos in active_widgets(state).items()
        if isinstance(pos, dict) and not pos.get('hidden')
    }


def known_scene_ids(state):
    known = set()
    for scene in (state.get('scenes') or {}).values():
        if isinstance(scene, dict):
            known.update((scene.get('widgets') or {}).keys())
    return known


def should_freeze(ext_id, config, state, warm):
    if config is None:
        return False
    visible = active_visible_ids(state)
    if visible is None or ext_id in warm or ext_id not in known_scene_ids(state):
        return False
    if ext_id in visible:
        return False
    if not config.get('widgets') or config.get('scene_freeze') is False:
        return False
    return True


class SceneFreeze:
    def __init__(self, state_path=STATE_PATH, widget_state_path=WIDGET_STATE_PATH):
        self._state_path = state_path
        self._widget_state_path = widget_state_path
        self._lock = threading.RLock()
        self._entries = {}
        self._warm = set()
        self._pending = {}
        self._pending_roots = {}
        self._loaded = False
        self._recovered = False
        self._last_active = None
        self._last_written = None

    def _read_widget_state(self):
        try:
            with open(self._widget_state_path, encoding='utf-8') as handle:
                return json.load(handle)
        except Exception:
            return {}

    def _ensure_loaded(self):
        if self._loaded:
            return
        self._loaded = True
        try:
            with open(self._state_path, encoding='utf-8') as handle:
                blob = json.load(handle)
        except Exception:
            return
        processes = blob.get('processes') if isinstance(blob, dict) else None
        if not isinstance(processes, dict):
            return
        for ext_id, rows in processes.items():
            if not isinstance(rows, list):
                continue
            for row in rows:
                if not isinstance(row, list) or len(row) < 2:
                    continue
                try:
                    pid = int(row[0])
                    created = float(row[1])
                except (TypeError, ValueError):
                    continue
                if pid <= 0:
                    continue
                frozen = bool(row[2]) if len(row) > 2 else False
                role = str(row[3]) if len(row) > 3 else 'child'
                item = [pid, created, frozen, role]
                if role == 'root':
                    self._pending_roots.setdefault(str(ext_id), []).append(item)
                else:
                    self._pending.setdefault(str(ext_id), []).append(item)

    def recover(self):
        with self._lock:
            self._ensure_loaded()
            if self._recovered:
                return
            self._recovered = True
            resumed = 0
            for rows in list(self._pending.values()) + list(self._pending_roots.values()):
                for row in rows:
                    pid, created, frozen = row[0], row[1], row[2]
                    if not frozen:
                        continue
                    if not winjob.process_alive(pid):
                        continue
                    now_created = winjob.create_time(pid)
                    if now_created is None or abs(now_created - created) > 1.5:
                        continue
                    if winjob.resume_pid(pid):
                        row[2] = False
                        resumed += 1
            self._pending_roots.clear()
            if resumed:
                log.info("Scene freeze: resumed %d process(es) left frozen by the previous run", resumed)
                self._write()

    def register(self, ext_id, pid):
        if not winjob.IS_WIN or not ext_id or not pid:
            return
        with self._lock:
            self._ensure_loaded()
            self.recover()
            key = (ext_id, int(pid))
            if key in self._entries:
                return
            try:
                job = winjob.WinJob()
            except Exception as exc:
                log.debug("Scene freeze unavailable for %s: %s", ext_id, exc)
                return
            if not job.assign(pid):
                job.close()
                log.debug("Scene freeze could not attach to %s (pid %s)", ext_id, pid)
                return
            self._entries[key] = {
                'ext_id': ext_id, 'root_pid': int(pid), 'job': job,
                'ready': False, 'frozen': {}, 'trimmed': set(),
            }
            adopted = 0
            missed = 0
            self._pending_roots.pop(ext_id, None)
            for row in self._pending.pop(ext_id, []):
                child, created = row[0], row[1]
                if not winjob.process_alive(child):
                    missed += 1
                    continue
                now_created = winjob.create_time(child)
                if now_created is None or abs(now_created - created) > 1.5:
                    missed += 1
                    continue
                if job.assign(child):
                    adopted += 1
                else:
                    missed += 1
            if adopted:
                log.info("Scene freeze: adopted %d existing process(es) for %s", adopted, ext_id)
            if missed:
                log.info("Scene freeze: %d saved process(es) for %s were not adopted", missed, ext_id)
            self._write()

    def mark_ready(self, ext_id, pid):
        with self._lock:
            entry = self._entries.get((ext_id, int(pid)))
            if entry:
                entry['ready'] = True

    def unregister(self, ext_id, pid):
        with self._lock:
            entry = self._entries.get((ext_id, int(pid)))
            if not entry:
                return
            try:
                others = [p for p in entry['job'].pids() if p != int(pid)]
            except Exception:
                others = [True]
            if others:
                return
            entry['job'].close()
            self._entries.pop((ext_id, int(pid)), None)
            self._write()

    def wake(self, ext_id):
        with self._lock:
            self._warm.add(ext_id)
            resumed = 0
            for (eid, _), entry in list(self._entries.items()):
                if eid == ext_id:
                    resumed += self._thaw(entry)
            if resumed:
                log.info("Scene freeze: %s woken (%d process(es) resumed)", ext_id, resumed)
            self._write()

    def is_frozen(self, ext_id):
        with self._lock:
            return any(
                entry['ext_id'] == ext_id and entry['frozen']
                for entry in self._entries.values()
            )

    def frozen_extensions(self):
        with self._lock:
            return sorted({
                entry['ext_id'] for entry in self._entries.values() if entry['frozen']
            })

    def _thaw(self, entry):
        count = 0
        for pid in list(entry['frozen']):
            if winjob.resume_pid(pid):
                count += 1
            entry['frozen'].pop(pid, None)
        entry['trimmed'].clear()
        return count

    def _freeze_entry(self, entry, now):
        added = 0
        try:
            pids = entry['job'].pids()
        except Exception:
            return 0
        live = set(pids)
        for pid in list(entry['frozen']):
            if pid not in live:
                entry['frozen'].pop(pid, None)
                entry['trimmed'].discard(pid)
        for pid in pids:
            if pid in entry['frozen']:
                continue
            if winjob.suspend_pid(pid):
                entry['frozen'][pid] = now
                added += 1
        for pid, at in list(entry['frozen'].items()):
            if pid in entry['trimmed']:
                continue
            if now - at >= TRIM_AFTER_S and winjob.trim_pid(pid):
                entry['trimmed'].add(pid)
        return added

    def reconcile(self, state=None, registry=None):
        if not winjob.IS_WIN:
            return
        with self._lock:
            self._ensure_loaded()
            self.recover()
            if state is None:
                state = self._read_widget_state()
            active = active_scene_id(state)
            if active != self._last_active:
                self._last_active = active
                self._warm.clear()
            if registry is None:
                try:
                    from coreframe.extensions.runtime import extensions as registry
                except Exception:
                    registry = {}
            now = time.monotonic()
            for ext_id in sorted({entry['ext_id'] for entry in self._entries.values()}):
                loaded = registry.get(ext_id) if isinstance(registry, dict) else None
                config = (loaded.get('config') or {}) if loaded else None
                # A runner is not in the registry until its ready handshake returns.
                freeze = should_freeze(ext_id, config, state, self._warm)
                resumed = 0
                added = 0
                for (eid, _), entry in list(self._entries.items()):
                    if eid != ext_id:
                        continue
                    if freeze and entry['ready']:
                        added += self._freeze_entry(entry, now)
                    else:
                        resumed += self._thaw(entry)
                if added:
                    log.info("Scene freeze: %s suspended %d process(es)", ext_id, added)
                if resumed:
                    log.info("Scene freeze: %s resumed %d process(es)", ext_id, resumed)
            self._prune()
            self._write()

    def _prune(self):
        for key, entry in list(self._entries.items()):
            try:
                pids = entry['job'].pids()
            except Exception:
                pids = []
            if not pids:
                entry['job'].close()
                self._entries.pop(key, None)

    def thaw_all(self):
        with self._lock:
            resumed = 0
            for entry in self._entries.values():
                resumed += self._thaw(entry)
            if resumed:
                log.info("Scene freeze: resumed %d process(es) on shutdown", resumed)
            self._write()

    def _write(self):
        if not winjob.IS_WIN:
            return
        processes = {}
        known = set()
        for entry in self._entries.values():
            ext_id = entry['ext_id']
            known.add(ext_id)
            target = processes.setdefault(ext_id, {})
            try:
                pids = entry['job'].pids()
            except Exception:
                continue
            for pid in pids:
                created = winjob.create_time(pid)
                if created is None:
                    continue
                role = 'root' if pid == entry['root_pid'] else 'child'
                target[pid] = [pid, round(created, 3), pid in entry['frozen'], role]
        for ext_id, rows in self._pending.items():
            if ext_id not in known:
                target = processes.setdefault(ext_id, {})
                for row in rows:
                    target.setdefault(row[0], list(row))
        out = {
            ext_id: sorted(rows.values(), key=lambda row: (row[0], row[1]))
            for ext_id, rows in processes.items() if rows
        }
        try:
            blob = json.dumps({'version': 2, 'processes': out},
                              sort_keys=True, separators=(',', ':'))
        except Exception:
            return
        if blob == self._last_written:
            return
        try:
            os.makedirs(os.path.dirname(self._state_path), exist_ok=True)
            tmp = self._state_path + '.tmp'
            with open(tmp, 'w', encoding='utf-8') as handle:
                handle.write(blob)
            os.replace(tmp, self._state_path)
            self._last_written = blob
        except Exception as exc:
            log.debug("Scene freeze: could not save state: %s", exc)

    def snapshot(self):
        with self._lock:
            out = {}
            for entry in self._entries.values():
                item = out.setdefault(entry['ext_id'], {
                    'frozen': [], 'children': [], 'roots': [],
                    'warm': entry['ext_id'] in self._warm,
                    'ready': entry['ready'],
                })
                item['frozen'].extend(sorted(entry['frozen']))
                item['roots'].append(entry['root_pid'])
                try:
                    item['children'].extend(
                        p for p in entry['job'].pids() if p != entry['root_pid'])
                except Exception:
                    pass
            for item in out.values():
                item['frozen'] = sorted(set(item['frozen']))
                item['children'] = sorted(set(item['children']))
                item['roots'] = sorted(set(item['roots']))
            return {
                'supported': winjob.IS_WIN,
                'active_scene': self._last_active,
                'warm': sorted(self._warm),
                'extensions': out,
            }

    def reset(self):
        with self._lock:
            for entry in self._entries.values():
                self._thaw(entry)
                entry['job'].close()
            self._entries.clear()
            self._warm.clear()
            self._pending.clear()
            self._pending_roots.clear()
            self._loaded = True
            self._recovered = True
            self._last_active = None
            self._last_written = None


scene_freeze = SceneFreeze()


def thaw_all():
    scene_freeze.thaw_all()


atexit.register(thaw_all)
