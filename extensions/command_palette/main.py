"""Command Palette + Clipboard Vault + Snippets.

Permission `system` (level 4) because opening folders / running predefined
commands needs subprocess, blocked below that level. User text is never
executed: actions are a fixed allowlist without a shell. Clipboard and
snippets live in data_dir/palette.json. Workspaces are core state and are
handled by the frontend through /api/workspaces, not here.
"""
import json
import os
import platform
import shutil
import subprocess
import sys
import uuid
from datetime import datetime

MAX_CLIPBOARD = 200
MAX_TEXT = 20000

SEED_SNIPPETS = [
    {"title": "Today's date", "trigger": ";date", "body": "{date}"},
    {"title": "Date and time", "trigger": ";now", "body": "{datetime}"},
    {"title": "SentinelGD signature", "trigger": ";sign",
     "body": "— SentinelGD\nMade with CoreFrame."},
    {"title": "Devlog template", "trigger": ";devlog",
     "body": "Devlog {date}\n\nWhat changed:\n- \n\nNext step:\n- "},
    {"title": "Friendly reply", "trigger": ";thanks",
     "body": "Thanks for trying it! If something breaks, tell me what you "
             "expected and what happened, and I will look into it."},
]


def _home():
    return os.path.expanduser("~")


def _folder(name):
    # ~/Downloads exists on Windows and most Linux setups; home otherwise.
    p = os.path.join(_home(), name)
    return p if os.path.isdir(p) else _home()


ACTIONS = [
    {"id": "open_home", "title": "Open home folder",
     "hint": "File explorer", "keywords": "home folder files explorer carpeta"},
    {"id": "open_downloads", "title": "Open Downloads",
     "hint": "File explorer", "keywords": "downloads folder descargas carpeta"},
    {"id": "open_documents", "title": "Open Documents",
     "hint": "File explorer", "keywords": "documents folder documentos carpeta"},
    {"id": "copy_date", "title": "Copy today's date",
     "hint": "YYYY-MM-DD", "keywords": "date today copy fecha hoy"},
    {"id": "copy_datetime", "title": "Copy date and time",
     "hint": "YYYY-MM-DD HH:MM", "keywords": "date time datetime now copy fecha hora"},
    {"id": "copy_uuid", "title": "Copy a new UUID",
     "hint": "Unique identifier", "keywords": "uuid guid id copy"},
    {"id": "sys_info", "title": "System info",
     "hint": "OS, Python, user and host", "keywords": "system info whoami hostname sistema"},
    {"id": "disk_free", "title": "Free disk space",
     "hint": "Home folder disk", "keywords": "disk space free disco espacio"},
]


class Extension:
    def __init__(self, config):
        self.config = config or {}
        data_dir = self.config.get("data_dir") or os.path.dirname(
            os.path.abspath(__file__))
        self.data_dir = data_dir
        self.store_file = os.path.join(data_dir, "palette.json")
        os.makedirs(data_dir, exist_ok=True)

    # ── store ────────────────────────────────────────────────────────
    def _load(self):
        try:
            with open(self.store_file, encoding="utf-8") as f:
                store = json.load(f)
        except Exception:
            store = {}
        store.setdefault("clipboard", [])
        if "snippets" not in store:
            now = datetime.now().isoformat(timespec="seconds")
            store["snippets"] = [
                dict(s, id=i + 1, created=now)
                for i, s in enumerate(SEED_SNIPPETS)
            ]
            self._save(store)
        return store

    def _save(self, store):
        tmp = self.store_file + ".tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            json.dump(store, f, indent=2, ensure_ascii=False)
        os.replace(tmp, self.store_file)

    def _state(self, store=None):
        store = store if store is not None else self._load()
        return {
            "actions": ACTIONS,
            "clipboard": store["clipboard"],
            "snippets": store["snippets"],
            "clipboard_backend": self._clipboard_backend(),
        }

    def get_state(self):
        return {"value": self._state()}

    # ── actions (allowlist, no shell) ───────────────────────────────
    def run_action(self, data=None):
        action_id = (data or {}).get("id", "")
        now = datetime.now()
        if action_id in ("open_home", "open_downloads", "open_documents"):
            path = {"open_home": _home(),
                    "open_downloads": _folder("Downloads"),
                    "open_documents": _folder("Documents")}[action_id]
            ok, msg = self._open_path(path)
            return {"value": {"ok": ok, "message": msg}}
        if action_id == "copy_date":
            return self._copy_result(now.strftime("%Y-%m-%d"))
        if action_id == "copy_datetime":
            return self._copy_result(now.strftime("%Y-%m-%d %H:%M"))
        if action_id == "copy_uuid":
            return self._copy_result(str(uuid.uuid4()))
        if action_id == "sys_info":
            text = "%s %s · Python %s · %s@%s" % (
                platform.system(), platform.release(),
                platform.python_version(),
                os.environ.get("USERNAME") or os.environ.get("USER", "?"),
                platform.node())
            return {"value": {"ok": True, "message": text, "copy_text": text}}
        if action_id == "disk_free":
            usage = shutil.disk_usage(_home())
            text = "%.1f GB free of %.1f GB" % (
                usage.free / 1e9, usage.total / 1e9)
            return {"value": {"ok": True, "message": text, "copy_text": text}}
        return {"error": "Unknown action: %s" % action_id}

    def _copy_result(self, text):
        ok, msg = self._set_system_clipboard(text)
        return {"value": {"ok": True, "copy_text": text,
                          "system_clipboard": ok,
                          "message": "Copied: %s" % text if ok else
                                     "Ready to copy: %s (%s)" % (text, msg)}}

    def _open_path(self, path):
        try:
            if sys.platform.startswith("win"):
                os.startfile(path)  # noqa: S606 - fixed allowlist path
            elif sys.platform == "darwin":
                subprocess.Popen(["open", path])
            else:
                opener = shutil.which("xdg-open")
                if not opener:
                    return False, "No xdg-open on this system (headless?)"
                subprocess.Popen([opener, path],
                                 stdout=subprocess.DEVNULL,
                                 stderr=subprocess.DEVNULL)
            return True, "Opening %s" % path
        except Exception as e:
            return False, "Could not open %s: %s" % (path, e)

    # ── system clipboard (best effort) ──────────────────────────────
    def _clipboard_backend(self):
        if sys.platform.startswith("win"):
            return "windows"
        for tool in ("wl-copy", "xclip", "xsel"):
            if shutil.which(tool):
                return tool
        return None  # headless: the UI uses manual entry + paste

    def _set_system_clipboard(self, text):
        backend = self._clipboard_backend()
        if backend is None:
            return False, "no system clipboard (headless)"
        try:
            if backend == "windows":
                return self._win_set_clipboard(text)
            cmd = {"wl-copy": ["wl-copy"],
                   "xclip": ["xclip", "-selection", "clipboard"],
                   "xsel": ["xsel", "--clipboard", "--input"]}[backend]
            subprocess.run(cmd, input=text.encode("utf-8"), timeout=3,
                           check=True)
            return True, backend
        except Exception as e:
            return False, str(e)

    def _win_set_clipboard(self, text):
        import ctypes
        CF_UNICODETEXT = 13
        GMEM_MOVEABLE = 0x0002
        user32, kernel32 = ctypes.windll.user32, ctypes.windll.kernel32
        if not user32.OpenClipboard(None):
            return False, "OpenClipboard failed"
        try:
            user32.EmptyClipboard()
            data = text.encode("utf-16-le") + b"\x00\x00"
            handle = kernel32.GlobalAlloc(GMEM_MOVEABLE, len(data))
            ptr = kernel32.GlobalLock(handle)
            ctypes.memmove(ptr, data, len(data))
            kernel32.GlobalUnlock(handle)
            if not user32.SetClipboardData(CF_UNICODETEXT, handle):
                return False, "SetClipboardData failed"
            return True, "windows"
        finally:
            user32.CloseClipboard()

    def set_clipboard(self, data=None):
        text = (data or {}).get("text", "")
        ok, msg = self._set_system_clipboard(text)
        return {"value": {"ok": ok, "message": msg, "copy_text": text}}

    # ── Clipboard Vault ─────────────────────────────────────────────
    def clipboard_add(self, data=None):
        text = ((data or {}).get("text") or "").strip()
        if not text:
            return {"error": "Empty text"}
        text = text[:MAX_TEXT]
        store = self._load()
        items = [i for i in store["clipboard"] if i.get("text") != text]
        pinned = any(i.get("text") == text and i.get("pinned")
                     for i in store["clipboard"])
        next_id = max([i.get("id", 0) for i in store["clipboard"]],
                      default=0) + 1
        items.insert(0, {
            "id": next_id, "text": text, "pinned": pinned,
            "source": (data or {}).get("source", "manual"),
            "created": datetime.now().isoformat(timespec="seconds"),
        })
        # Trim from the end, keeping pinned entries.
        while len(items) > MAX_CLIPBOARD:
            for i in range(len(items) - 1, -1, -1):
                if not items[i].get("pinned"):
                    del items[i]
                    break
            else:
                break
        store["clipboard"] = items
        self._save(store)
        return {"value": self._state(store)}

    def clipboard_delete(self, data=None):
        store = self._load()
        store["clipboard"] = [i for i in store["clipboard"]
                              if i.get("id") != (data or {}).get("id")]
        self._save(store)
        return {"value": self._state(store)}

    def clipboard_pin(self, data=None):
        store = self._load()
        for i in store["clipboard"]:
            if i.get("id") == (data or {}).get("id"):
                i["pinned"] = not i.get("pinned")
        store["clipboard"].sort(key=lambda i: not i.get("pinned"))
        self._save(store)
        return {"value": self._state(store)}

    def clipboard_clear(self, data=None):
        store = self._load()
        store["clipboard"] = [i for i in store["clipboard"] if i.get("pinned")]
        self._save(store)
        return {"value": self._state(store)}

    # ── Snippets ────────────────────────────────────────────────────
    def snippet_create(self, data=None):
        data = data or {}
        title = (data.get("title") or "").strip()
        body = (data.get("body") or "").strip()
        if not title or not body:
            return {"error": "Title and text are required"}
        store = self._load()
        next_id = max([s.get("id", 0) for s in store["snippets"]],
                      default=0) + 1
        store["snippets"].append({
            "id": next_id, "title": title[:80],
            "trigger": (data.get("trigger") or "").strip()[:40],
            "body": body[:MAX_TEXT],
            "created": datetime.now().isoformat(timespec="seconds"),
        })
        self._save(store)
        return {"value": self._state(store)}

    def snippet_delete(self, data=None):
        store = self._load()
        store["snippets"] = [s for s in store["snippets"]
                             if s.get("id") != (data or {}).get("id")]
        self._save(store)
        return {"value": self._state(store)}

    def search(self, data=None):
        q = ((data or {}).get("q") or "").lower()
        state = self._state()
        if q:
            state["actions"] = [a for a in state["actions"] if q in
                                (a["title"] + " " + a["keywords"]).lower()]
            state["clipboard"] = [i for i in state["clipboard"]
                                  if q in i["text"].lower()]
            state["snippets"] = [s for s in state["snippets"] if q in
                                 (s["title"] + " " + s["trigger"] + " " +
                                  s["body"]).lower()]
        return {"value": state}
