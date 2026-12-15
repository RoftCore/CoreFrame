# Extension Guide — CoreFrame

## Table of Contents

1. [Extension Structure](#structure)
2. [extension.json — Complete Reference](#extensionjson)
3. [main.py — Python API](#mainpy)
4. [Widgets — Types and Configuration](#widgets--types)
5. [Custom Styles](#styles)
6. [JavaScript and CSS](#javascript-and-css)
7. [Menus and Actions](#menus-and-actions)
8. [Global Frontend Utilities](#global-frontend-utilities)
9. [Data Storage](#data-storage)
10. [Libraries (PyPI packages)](#libraries-pypi-packages)
11. [HTTP API reference](#http-api-reference)
12. [Real-time (WebSocket)](#real-time)
13. [Publishing an Extension](#publishing)
14. [Multi-language (Bridge)](#multi-language)

---

## Structure

```
extensions/mi_extension/
├── extension.json        # Required — configuration and widgets
├── main.py               # Required (Python) — logic
├── server.js             # Alternative if language != python
├── static/
│   ├── script.js         # Optional — JS injected in the frontend
│   └── style.css         # Optional — CSS injected in the frontend
└── lib/                  # Optional — shared dependencies
```

---

## extension.json

| Field | Type | Default | Required | Description |
|-------|------|---------|----------|-------------|
| `id` | string | — | ✅ | Unique identifier (snake_case) |
| `name` | string | — | ✅ | Display name |
| `icon` | string | `"extension"` | ❌ | Feather icon or emoji |
| `description` | string | — | ❌ | Short description |
| `version` | string | `"1.0"` | ❌ | Semantic version |
| `author` | string | — | ❌ | Author name |
| `category` | string | `"general"` | ❌ | Category (system, ui, cybersecurity, media, fun, general) |
| `language` | string | `"python"` | ❌ | `"python"` or `"node"` |
| `main` | string | `"main.py"` | ❌ | Main script based on language |
| `platforms` | string[] | all | ❌ | `["windows"]`, `["linux"]` or both |
| `grid_size` | object | `{"w":2,"h":1}` | ❌ | Default size in the grid |
| `overlayable` | bool | `false` | ❌ | Can overlap with other widgets |
| `realtime` | bool | `false` | ❌ | Uses WebSocket for push updates |
| `refresh_interval` | int | `5000` | ❌ | Polling interval in ms (0 = no polling) |
| `scroll` | string/bool | — | ❌ | `"x"`, `"y"`, `"both"` to enable overflow scroll on widget body. `false` or omit = no scroll |
| `hideScrollbar` | string/bool | `false` | ❌ | `true`/`"both"`, `"x"`, or `"y"` — hides scrollbar visually but keeps scroll functionality (WebKit: per-axis; Firefox: only `"both"`) |
| `menu_items` | array | `[]` | ❌ | Items in the side menu |
| `js_modules` | string[] | `[]` | ❌ | JS files in `static/` |
| `css_modules` | string[] | `[]` | ❌ | CSS files in `static/` |
| `script_scope` | string | `"classic"` | — | How `js_modules` are injected: `"classic"` (default) is a plain `<script>` in the page's **shared global scope**, which is what published extensions expect; `"module"` gives the extension its own top-level scope, so two extensions may declare the same function name without one overwriting the other. **Recommended for every new extension** — see [Script scope](#script-scope) for the tradeoffs (strict mode, inline handlers, `window.X = X`) |
| `widgets` | array | `[]` | ✅ | Array of widget definitions |
| `permissions` | object | — | ❌ | Permission declaration (see [Permissions](#permissions)) |
| `serve_data` | bool | `false` | — | Publishes the extension's **data dir** over `/ext-data/<id>/` (with Range/206, so `<audio>`/`<video>` can seek). Use it to serve local media, sessions or exports without putting them in the extension folder, which gets packaged and copied on install |
| `keep_alive` | bool | `true` | — | Keeps off-scene widgets alive (decoded images and layout preserved) by moving them off-viewport instead of `display:none`. Set `false` only if the widget must be genuinely torn down while its scene is inactive |
| `scene_freeze` | bool | `true` | — | Windows: when no widget of this extension is visible in the active scene, its runner and child processes are suspended and woken on return. Set `false` for a service that must keep working in the background (the manifest is still a normal extension; the value is generic host policy) |
| `appear_animation` | string | `"fill-center"` | — | Entrance animation when the card appears. **Owned by the host**: the animations are defined in `static/css/components.css` and the extension only picks one by name. Omit it and every extension gets the same default, which is what keeps the dashboard reading as one surface. Values: `"fill-center"` (default, a circle growing from the card's own centre, revealing the content), `"fill"` (same from the left edge), `"rise"`, `"unfold"`, `"fade"`, `"none"`. An unknown value silently falls back to the default. Extensions cannot define their own animation — that would make the grid inconsistent and there is no safe way to let extension CSS reach the host shell |

### permissions

CoreFrame 1.1.0 introduces a 6-level permission system with subprocess isolation. Every Python extension runs in its own OS process (`--ext-runner` embebido) with file/network/subprocess restrictions enforced at the OS level.

| Level | Name | Value | Description | Needs consent | Escalation |
|-------|------|-------|-------------|---------------|------------|
| `basic` | Básico | 0 | UI only, no file/network access | No | — |
| `storage` | Almacenamiento | 1 | Only `data_dir` (own files) | No | — |
| `user_files` | Archivos del usuario | 2 | Whitelisted files only (mediated via file dialog) | No | — |
| `network` | Red | 3 | Outbound HTTP/HTTPS + read `data_dir` | **Yes** | — |
| `system` | Sistema | 4 | Read system info, processes, registry (read-only) | **Yes** | `registry_write` → admin |
| `admin` | Admin | 5 | Full control: registry write, services, files | **Yes** | — |

Declare in `extension.json`:

```json
{
  "permissions": {
    "level": "system",
    "requires": ["system_info"],
    "mediated": false,
    "escalation": {
      "admin": {
        "methods": ["registry_write", "service_control", "delete_file", "toggle"],
        "description": "Deshabilitar entradas de inicio"
      }
    }
  }
}
```

- `level` < 3 loads without modal. `network`/`system`/`admin` show a consent modal on first load.
- If an extension later **raises its level** (e.g. `network` → `system`) while the user granted the old one, CoreFrame does NOT hard-deny. It re-asks consent at the new level (`needs_consent`), so the modal appears and the user can grant it.
- `escalation.admin.methods` lists actions that require **extra** admin approval even if base level is `system`. When the frontend calls one of those methods, CoreFrame shows a second modal: **Once** (single use, consumed after one successful call) vs **Always** (permanent). If denied, the widget must stay in waiting state for **10s** (cancellable) and then show a CoreFrame timeout message, not an error.

### What each level enforces (child process)

| Level | Files (`open`) | Network (`socket`) | Subprocess (`Popen`/`run`/`system`) |
|-------|----------------|--------------------|-------------------------------------|
| 0 `basic` | Nothing (only `TEMP` + own folder + exe internals) | Blocked | Blocked |
| 1 `storage` | Only own `data/<id>/` | Blocked | Blocked |
| 2 `user_files` | Own data + whitelisted files | Blocked | Blocked |
| 3 `network` | Own data (read-oriented) | **Allowed** | Blocked |
| 4 `system` | Any path (`/` = any absolute path on Windows) | Allowed | **Allowed** |
| 5 `admin` | Any path | Allowed | Allowed |

Implementation notes (so you understand the errors you may see):

- `socket` is replaced with a raisable **class** — libraries that only *import* it still load; creating a connection raises `PermissionError`.
- `subprocess.Popen` is replaced with a raisable **class** (`BlockedPopen`), not a function — libraries that *subclass* `Popen` at import time (e.g. `yt_dlp`) still import cleanly; only *spawning* raises `PermissionError`. (A plain-function replacement broke those imports with `TypeError: function() argument 'code' must be code, not str`.)
- `DATA_DIR` and `SHARED_LIB_DIR` are injected into your config as `config['_coreframe']`.
- Methods `get_config`, `get_entries`, `get_status`, `get_cpu`, `get_ram`, `get_gpu`, `get_disk`, `get_fortune`, `get_notes`, `get_ping` time out after **0.8s**; any other method after **30s**. After 3 timeouts the widget is marked `degraded` instead of blocking CoreFrame.

### Admin elevation (the right way)

Your extension runs isolated and can **never** `import coreframe.*` — there is no `from coreframe... import` available in the child process (especially in the frozen `.exe`). To perform an admin operation, ship the helper call **inside your own `main.py`** using temp JSON files + UAC (pattern used by `windows_autoruns`):

```python
import ctypes, json, os, sys, tempfile

def _get_helper_path():
    if getattr(sys, 'frozen', False):
        base = os.path.dirname(sys.executable)
    else:
        base = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    p = os.path.join(base, "coreframe_helper.exe")
    if os.path.isfile(p):
        return p
    return os.path.join(os.path.expanduser("~"), "Documents", "CoreFrame", "coreframe_helper.exe")

def _elevated_via_helper(op_type, params, timeout=20):
    """Returns (ok, result). Triggers ONE Windows UAC prompt."""
    helper = _get_helper_path()
    tmp = tempfile.gettempdir()
    ts = int(__import__('time').time() * 1000)
    op_file = os.path.join(tmp, f"my_op_{ts}.json")
    res_file = os.path.join(tmp, f"my_res_{ts}.json")
    with open(op_file, 'w', encoding='utf-8') as f:
        json.dump({"type": op_type, "params": params}, f)
    ret = ctypes.windll.shell32.ShellExecuteW(None, "runas", helper, f'"{op_file}" "{res_file}"', None, 0)
    if ret <= 32:
        return False, f"UAC failed/cancelled (code {ret})"
    for _ in range(int(timeout * 10)):
        if os.path.exists(res_file):
            break
        __import__('time').sleep(0.1)
    if not os.path.exists(res_file):
        return False, "Helper timeout - no response"
    with open(res_file, 'r', encoding='utf-8') as f:
        res = json.load(f)
    for p in (op_file, res_file):
        try: os.remove(p)
        except Exception: pass
    if res.get('error'):
        return False, res['error']
    return True, res

# Usage:
ok, res = _elevated_via_helper("service_control", {"service": "SunshineService", "action": "disable"})
```

Helper operation types (`coreframe_helper.py` `HANDLERS`): `registry_write`, `system_command` (aliases: `bash`, `exec`), `write_file`, `edit_file` / `replace_file`, `delete_file`, `create_directory`, `service_control` (`status`/`start`/`stop`/`restart`/`enable`/`disable`), `adapter_control`, `batch` (multiple ops, single UAC prompt).

If you do direct `winreg`/`sc` without the helper, it fails with `Access is denied` unless CoreFrame itself runs as admin. With the helper, Windows shows **one UAC prompt** (blue screen) and most antiviruses whitelist `coreframe_helper.exe`.

### Frontend permission flow

Always use the global `apiFetch` (fetches `/api/token` itself and sends `X-CoreFrame-Token`). Important: it **never rejects** — HTTP errors resolve as `{error: "..."}` and the extra 403 fields are lost, so match on the message string:

```javascript
const r = await apiFetch('/api/extension/my_ext/toggle', {method:'POST', body:JSON.stringify({id})});
if (r.error && r.error.includes('Escalation')) {
  // Show ONE waiting UI for 10s with Cancel — do NOT retry toggle in a loop
  // (each retry fires another modal = spam).
  // Poll GET /api/extensions/my_ext/permissions every ~100ms until
  // granted_escalations includes your method, then retry toggle ONCE.
}
```

Rules:

- Never show `Error: Escalation required` in red. Show a waiting message (`Esperando permiso... 10s` + Cancel); on timeout show `CoreFrame: tiempo de espera agotado`, not `Error`.
- `Once` is consumed after **one successful call** — the next call asks again. `Always` persists in `permissions_consent.json`.
- Useful endpoints: `GET /api/extensions/<id>/permissions` (granted level + escalations), `POST .../permissions/grant` (`{level, escalations[]}`), `POST .../permissions/escalation` (`{method, grant, once}`), `POST .../permissions/revoke`, `GET /api/extensions/pending_consent` (startup polling).

### widgets[]

Each widget is an object:

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `id` | string | ✅ | Unique identifier within the extension |
| `type` | string | ✅ | Widget type (see [types](#widgets)) |
| `label` | string | ✅ | Visible label |
| `action` | string | ❌* | Python method to call for data retrieval |
| `click_action` | string | ❌ | Action when clicking the widget |
| `styles` | object | ❌ | Swappable styles (see [styles](#styles)) |

\* Required except for static widgets without data (`action: ""`)

---

## main.py

### Basic Structure

```python
class Extension:
    def __init__(self, config):
        self.config = config  # Dict with the extension.json content

    def mi_accion(self):
        return {"value": 42}
```

### How actions are called

- **GET** `/api/extension/<id>/<action>` calls `def action(self)` — no arguments. Use for reads.
- **POST** with a JSON body calls `def action(self, data)` — `data` is the parsed body dict. Use for writes.

```python
def get_notes(self):
    return {"value": [...]}

def create(self, data):          # POST {"title": ..., "body": ...}
    title = data.get("title", "Untitled")
    ...
    return {"value": [...]}
```

Method names starting with `_` are rejected (`Method not allowed`). Unknown methods return `Unknown method`.

### Response Format

Every action must return a dict. Accepted formats:

```python
# Simple value
return {"value": "texto"}                      # → widget text
return {"value": 42}                           # → widget text (numeric)
return {"value": {"status": "ok", "text": "VPN Connected"}}  # → widget badge
return {"value": [{"label": "Puerto", "value": "8080"}, ...]}  # → widget list

# Error
return {"error": "No se pudo conectar"}
```

The bridge returns your dict as-is when it already has `value`/`error` keys, so always wrap in one of the two shapes above. Keep data-fetch methods fast: they time out after **0.8s** (other methods: 30s).

### Lifecycle

```python
class Extension:
    def __init__(self, config):
        # Setup: load config, initialize connections, etc.
        pass

    def on_stop(self):
        # Cleanup when closing CoreFrame (optional)
        pass
```

### Accessing the Active Scene

```python
import json, os
# Global state is in widget_state.json
# But for most cases it's not needed — each action is independent
```

---

## Widgets — Types

### text

Displays a numeric value or text. Ideal for simple metrics.

```json
{ "id": "ping", "type": "text", "label": "Ping", "action": "get_ping" }
```

```python
def get_ping(self):
    return {"value": "23 ms"}
```

The value may also be a structure. With `label` the widget shows that; without it, the core renders the
fields as key/value rows (max 12, then `+N more`), so a payload is never dropped on the floor:

```python
def get_ping(self):
    return {"value": {"avg": "23 ms", "jitter": "4 ms"}}
```

A scalar string stays the better answer when one number is all the widget has room for.

### badge

Status indicator with color dot.

```json
{ "id": "vpn", "type": "badge", "label": "VPN", "action": "check_vpn" }
```

```python
def check_vpn(self):
    return {"value": {"status": "ok", "text": "Connected"}}
```

Statuses: `ok` (green), `warn` (yellow), `error` (red).

### list

List of key/value items.

```json
{ "id": "puertos", "type": "list", "label": "Puertos", "action": "get_ports" }
```

```python
def get_ports(self):
    return {"value": [
        {"label": "HTTP", "value": "80 (open)"},
        {"label": "HTTPS", "value": "443 (open)"}
    ]}
```

### chart

Line chart (sparkline) with history of up to 30 values.

```json
{ "id": "cpu", "type": "chart", "label": "CPU", "action": "get_cpu" }
```

```python
def get_cpu(self):
    return {"value": {"percent": 45.2}}
```

Or a number directly: `return {"value": 45.2}`.

Colors are assigned as follows:
- `cpu` → `--accent-cyan` (`#00d4ff`)
- `ram` → `--accent-purple` (`#6644ff`)
- `disk` → `--accent-green` (`#00ff88`)
- `gpu` → `--accent-yellow` (`#ffbb00`)
- others → `--accent-blue` (`#0088ff`)

### terminal

Monospace text output, useful for logs or commands.

```json
{ "id": "log", "type": "terminal", "label": "Log", "action": "get_log" }
```

```python
def get_log(self):
    return {"value": "Line 1\nLine 2\nLine 3"}
```

### button

Button executes an action (no automatic visual feedback).

```json
{ "id": "btn", "type": "button", "label": "Reiniciar", "action": "do_restart" }
```

### input

Text field + submit button. Sends the value to the server.

```json
{
  "id": "buscar",
  "type": "input",
  "label": "Buscar",
  "action": "do_search",
  "placeholder": "Escribe...",
  "button_label": "Ir",
  "input_type": "text",
  "input_name": "query"
}
```

```python
def do_search(self, data):
    query = data.get("query", "")
    return {"value": f"Resultados para: {query}"}
```

### progress

Progress bar with polling. Useful for long processes.

```json
{
  "id": "dl",
  "type": "progress",
  "label": "Descarga",
  "action": "get_progress",
  "poll_interval": 800
}
```

The action must return:
```python
{
    "value": {
        "status": "running",        # running | completed | error | idle
        "progress": 7,
        "total": 10,
        "current": "song.mp3",
        "error": ""
    }
}
```

### form

Dynamic form generated from config. Requires `config_action` and `save_action`.

```json
{
  "id": "config",
  "type": "form",
  "label": "Config",
  "config_action": "get_config",
  "save_action": "save_config",
  "fields": [
    { "id": "host", "label": "Host", "type": "text", "default": "localhost" },
    { "id": "port", "label": "Port", "type": "text", "default": "8080" },
    { "id": "ssl", "label": "SSL", "type": "checkbox", "default": false }
  ]
}
```

Field types: `text`, `select`, `checkbox`. For `select` add `"options": [{"label": "Op1", "value": "op1"}]`.

### dropdown

Dropdown menu with actions.

```json
{
  "id": "menu",
  "type": "dropdown",
  "label": "",
  "icon": "⚙",
  "position": "top-right",
  "items": [
    { "label": "Acción 1", "action": "do_thing" },
    { "type": "separator" },
    { "label": "Acción 2", "action": "do_other", "method": "POST", "data": {"key": "val"} }
  ]
}
```

---

## Styles

### In extension.json

```json
{
  "id": "cpu",
  "type": "chart",
  "label": "CPU",
  "styles": {
    "neon": { "label": "Neon" },
    "ocean": { "label": "Ocean" },
    "custom": { "label": "Mi Estilo" }
  }
}
```

### In CSS

```css
/* Extension's style.css */
.widget-style-neon {
  --accent-blue: #ff00ff;
  --accent-cyan: #ff00aa;
  --border-color: #3a0040;
  --bg-widget: rgba(13, 0, 21, 0.85);
}
```

Available variables:

| Variable | Default | Affects |
|----------|---------|---------|
| `--accent-blue` | `#0088ff` | Main color |
| `--accent-cyan` | `#00d4ff` | Secondary color, values, hover borders |
| `--accent-green` | `#00ff88` | Badge ok |
| `--border-color` | `#1a1a3e` | Widget borders |
| `--bg-widget` | `rgba(8,12,30,0.75)` | Widget background |

To extend core styles, use the extension selector:

```css
.ext-mi_extension.widget-style-custom {
  --accent-blue: #ff6600;
  --accent-cyan: #ffaa44;
}
```

---

## JavaScript and CSS

Files in `static/` are served from `/ext-static/<id>/` and injected when the extension's card approaches the viewport, not at page load: with a thousand extensions, loading every stylesheet up front is the most expensive thing the page does. A card keeps its skeleton until its assets land, and a scene switch prefetches the cards it is about to show, so nothing is missing on screen.

```javascript
// static/script.js
(function() {
  const extId = 'mi_extension';

  // Wait for data to be ready
  function wait() {
    if (typeof extensionsData !== 'undefined' && extensionsData[extId]) {
      init();
      return;
    }
    setTimeout(wait, 200);
  }

  function init() {
    // Your logic here
    document.querySelector('.ext-' + extId + ' .widget-body')
      .addEventListener('click', () => {
        apiFetch('/api/extension/' + extId + '/mi_accion');
      });
  }

  wait();
})();
```

### Script scope

`js_modules` are injected as classic `<script>` tags unless you say otherwise, and **classic scripts share the page's global scope**: a top-level `function ensureCard()` declared by two extensions is *one* function, and whichever loads last replaces the other. This is not theoretical. It bit `dirsync` and `razer_mouse`, which both declared `ensureCard` and `markInteraction`, so one of them silently ran the other's code. A `let`/`const`/`class` collision is worse than a silent overwrite: the second declaration throws `SyntaxError: Identifier 'X' has already been declared` and takes that entire script down.

**New extensions should set `"script_scope": "module"`.** It loads your scripts as ES modules, each with its own top-level scope:

```json
{
  "js_modules": ["script.js"],
  "script_scope": "module"
}
```

What you get:

- Two extensions may use the same helper name without fighting.
- Your `let`/`const`/`class` cannot collide with anyone.
- Nothing you declare leaks to `window`, so you cannot break another widget by accident.
- No cost: the core never reads an extension's globals (0 references), so isolation is free.

What changes:

- Your code runs in **strict mode**. Assigning to an undeclared variable throws instead of creating a global.
- An inline handler in HTML you generate (`onclick="myFn()"`) cannot see a module-scoped function. Use `addEventListener`, or expose it deliberately: `window.myFn = myFn`.
- Anything the host or another script must reach has to be assigned explicitly: `window.myExtApi = {...}`.

Keep `"classic"` only when your own HTML uses inline `on*` attributes bound to your functions and you are not going to change it. `ideas_canvas` is that case here: it declares `var IC` and renders `onclick="IC.addNode(...)"`, so under `module` it needs `window.IC = IC;` first. Extensions published before the field existed default to `classic`, so nothing breaks; the recommendation is for new work.

**Name things as if there were no isolation anyway.** Prefix whatever you export or share with your extension id (`ds*`, `rz*`, `sz*`), keep helpers inside your own scope, and never assume a global you did not create exists. That is what keeps your code working if a user drops it into a `classic` page, and it makes stack traces readable.

---

## Menus and Actions

```json
"menu_items": [
  { "label": "Abrir panel", "action": "open_panel" }
]
```

Menu actions are executed via the hook system in `menu.js`:

```javascript
registerMenuHook('mi_extension', 'open_panel', async function(extId, action, label) {
  // Show panel, open URL, etc.
});
```

---

## Global Frontend Utilities

These functions are available globally in any extension's JS module without importing anything.

### showToast(message)

Shows a transient notification at the bottom of the screen. Disappears after 2.5s.

```javascript
showToast('Hello from extension');
showToast('Note saved');
```

### apiFetch(url, options)

Thin wrapper around `fetch()`. Fetches `/api/token` itself and sends `X-CoreFrame-Token`; sets `Content-Type: application/json` automatically for string bodies; aborts after 90s (configurable via `options.timeout`).

**It never rejects**: HTTP errors resolve as `{error: "..."}` (extra 403 fields like `needs_escalation` are lost — match on the message string).

```javascript
apiFetch('/api/extension/mi_ext/mi_accion').then(function(data) {
  if (data.error) { /* e.g. 'Escalation required', 'Unauthorized' */ return; }
  console.log(data.value);
});

apiFetch('/api/extension/mi_ext/create', {
  method: 'POST',
  body: JSON.stringify({ title: 'Test' })
}).then(function(data) {
  if (data && data.value) { /* success */ }
});
```

### cfKeepAlive(id, ttlMs, reason) / cfReleaseKeepAlive(id)

A minimized window parks the WebView renderer to release its memory, and a parked renderer **runs no JS and stops its audio**. That is fine for a dashboard sitting in the taskbar and wrong for an extension that is playing, streaming or converting. Hold a lease while the work is real and release it the moment it stops:

```javascript
cfKeepAlive('mi_ext:export', 600000, 'exporting');   // 10 min backstop
// ... work happening ...
cfReleaseKeepAlive('mi_ext:export');
```

- The host parks the window only when **no lease is held and no audio is playing**; playing audio is detected on its own, so a media player does not need a lease to survive a minimize — it needs one to survive the gap between two tracks.
- Re-claiming an id is cheap and idempotent (the page renews every 60 s while the lease exists); `ttlMs` is a backstop against a page that dies without releasing.
- The visual cost of a live lease is zero — nothing is painted while the window is minimized — but the renderer's memory is not released until the lease ends. That is the trade: live work keeps its process, idle work gives it back.

`GET /api/window/renderer` reports `{state, why, leases, audio, suspended}` for debugging, where `state` is `awake`, `pending`, `live` or `asleep`.

### cfKeepActive(extId, ttlMs, reason) / cfReleaseActive(extId)

On Windows, CoreFrame also parks the whole process tree of an extension when none of its widgets is visible in the active scene (see the `scene_freeze` manifest field). An extension that is doing real work while its scene is inactive - a running job, a stream, a tool that must finish - holds a scene lease so the tree is not parked:

```javascript
cfKeepActive('mi_ext', 600000, 'exporting');   // 10 min lease
// ... work happening ...
cfReleaseActive('mi_ext');
```

Omit `ttlMs` (or use the context menu's **Keep active**) for a pin that lasts until released or CoreFrame exits. The host API is `POST /api/extensions/<id>/active` with `{"ttl": 600, "reason": "..."}` or `{"pinned": true|false}`; `GET` returns `{active, pinned, expires_in, reason}` and `DELETE` releases. Leases are runtime-only: they do not survive closing CoreFrame, and closing CoreFrame parks surviving service children rather than leaving them running. 
> **Input hooks and scene freeze (Windows):** an extension that installs a global low-level input hook (`WH_MOUSE_LL` / `WH_KEYBOARD_LL`, e.g. `razer_mouse` for button blocking) must set `"scene_freeze": false` in its manifest. Suspending the process that owns the hook stalls every mouse or keyboard event system-wide until the process is resumed or killed; that is the OS waiting for the hook, not a CoreFrame bug. CoreFrame skips such an extension when it is opted out.
**`cfSceneLease(extId, key, working, ttlMs, reason)`** is the easy form for extensions whose work starts and stops: it holds the lease while `working` is true, renews it at a third of `ttlMs`, combines several work sources (`key`: `audio`, `download`, `sync`...) under one extension lease, and releases it when the last one ends. Call it from the same poll loop that already reports the job state:

```javascript
cfSceneLease('spotzero', 'audio', isPlaying, 600000, 'playing');
cfSceneLease('spotzero', 'bulk', jobRunning, 600000, 'download');
```

If the extension dies without releasing, the TTL expires on its own. A background service that must keep working no matter which scene is open (Syncthing, the DSH server) is better served by `"scene_freeze": false` in the manifest: it never parks on a scene change, and it is still parked when CoreFrame closes.

### Result Panel (Modal)

The built-in overlay modal. Open it by adding the `open` class to `#result-panel` and `#overlay`.

```javascript
var panelTitle = document.getElementById('result-panel-title');
var panelBody = document.getElementById('result-panel-body');
panelTitle.textContent = 'My Extension';
panelBody.innerHTML = '<p>Any HTML content</p>';
document.getElementById('result-panel').classList.add('open');
document.getElementById('overlay').classList.add('open');
```

To close: `closeResultPanel()` or click outside the panel.

### Spinner Overlay

For long operations, show a centered spinner with a message:

```javascript
showInstallOverlay('Processing...');
// ... later:
hideInstallOverlay();
```

---

## Data Storage

Extensions receive a `data_dir` path in their config where they can store persistent user data (notes, configs, downloads, etc.). This directory is located at:

| Platform | Path |
|----------|------|
| Windows | `~/Documents/CoreFrame/data/<ext_id>/` |
| Linux | `~/.local/share/CoreFrame/data/<ext_id>/` |

```python
class Extension:
    def __init__(self, config):
        self.config = config
        data_dir = config.get('data_dir')           # e.g. ~/Documents/CoreFrame/data/my_extension/
        self.data_file = os.path.join(data_dir, 'data.json')
        os.makedirs(data_dir, exist_ok=True)         # create if you need it
```

The directory is **not created automatically** — your extension must create it when it actually needs to store data.

Frontend code can access the same location via API calls that read/write from `data_dir`.

---

## Libraries (PyPI packages)

Your extension runs isolated but shares one library directory with all extensions. Two ways to get a package (both end up importable with a plain `import`):

**Option A — `requirements.txt` (recommended).** Drop it in the extension folder:

```
trimesh
numpy
scipy
```

On first load CoreFrame installs it in the background (`pip install --prefix <DATA_DIR>/lib ...`). No restart needed — but the first call needing the lib can fail while install is still running, so return a friendly `{"error": ...}` in that case.

**Option B — ship a `lib/` folder** inside the extension. On load it is copied into the shared lib and removed from the extension. Useful for vendored or offline packages.

**Where they live and how imports resolve.** Shared lib paths:

| Platform | Shared lib | `pip --prefix` layout |
|----------|-----------|----------------------|
| Windows | `~/Documents/CoreFrame/lib/` | `lib/` + `lib/Lib/site-packages/` |
| Linux | `~/.local/share/CoreFrame/lib/` | `lib/` + `lib/python3.13/site-packages/` |

The child process `sys.path` already includes, in order: your extension folder, the shared lib, and its `site-packages` subdir. So this just works:

```python
import yt_dlp  # installed via A or B, no sys.path hacks needed
```

> Real case: `pip --prefix` on Windows puts packages under `lib/Lib/site-packages`, not `lib/` directly. If your `import` fails right after install, you are probably hitting a stale process — restart CoreFrame so the child picks up the new `sys.path`.

---

## HTTP API reference

Base URL `http://127.0.0.1:8420`. Auth: `GET /api/token` (no auth) → send `X-CoreFrame-Token` header on everything else under `/api/` (`/api/health`, `/api/debug` exempt; missing/invalid token → `403 Unauthorized`).

| Method | Endpoint | Description |
|--------|----------|-------------|
| GET | `/api/extensions` | All extensions: config, widgets, `js/css_modules`, permission info, consent state |
| GET/POST | `/api/extension/<id>/<action>` | Call a method. GET calls `def action(self)`; POST passes the JSON body as `def action(self, data)`. Returns `{"value": ...}` or `{"error": ...}` |
| GET | `/api/extensions/health` | Load status, load time, errors per extension |
| GET/POST | `/api/widget-state` | Scene + widget layout JSON |
| GET/POST | `/api/scenes`, PUT/DELETE `/api/scenes/<id>` | Scene CRUD |
| GET | `/api/extensions/<id>/permissions` | Granted level + escalations |
| POST | `/api/extensions/<id>/permissions/grant` | Body `{level, escalations[]}` |
| POST | `/api/extensions/<id>/permissions/revoke` | Revoke all (widget becomes paperweight, stays in picker) |
| POST | `/api/extensions/<id>/permissions/escalation` | Body `{method, grant, once}` |
| GET | `/api/extensions/pending_consent` | Extensions waiting for a user decision (startup polling) |
| POST | `/api/extensions/<id>/load`, `/unload` | Re-check a loaded extension (reports the load error when it failed) / free its process |
| POST | `/api/install_extension` | Install a `.zip` |
| DELETE | `/api/extensions/<id>` | Uninstall |
| GET | `/ext-static/<id>/<file>` | Frontend files from the extension's `static/` folder |
| GET | `/ext-data/<id>/<path>` | Files from the extension's data dir. Only served when the manifest sets `serve_data: true`; Range requests get `206` so `<audio>`/`<video>` can seek |

```bash
TOKEN=$(curl -s http://127.0.0.1:8420/api/token | jq -r .token)
curl -H "X-CoreFrame-Token: $TOKEN" http://127.0.0.1:8420/api/extensions
curl -X POST -H "X-CoreFrame-Token: $TOKEN" -H "Content-Type: application/json" \
  -d '{"title":"Hi"}' http://127.0.0.1:8420/api/extension/<ext_id>/create
```

---

## Real-time

For widgets that update continuously without client polling:

```json
{
  "realtime": true,
  "refresh_interval": 2000,
  "widgets": [...]
}
```

In `main.py`:
```python
def get_cpu(self):
    return {"value": psutil.cpu_percent()}
```

The server polls at the same `refresh_interval` and emits via WebSocket to all connected clients.

---

## Publishing

Before you upload, three things that cost nothing and save a support thread:

- **`"script_scope": "module"`** in `extension.json`, unless you need `classic` for inline handlers (see [Script scope](#script-scope)).
- **Unique names** for anything that leaves your scope, prefixed with your extension id. Two extensions with the same top-level helper name is a bug that shows up on someone else's machine, not yours, because it depends on load order.
- **Test with a full dashboard**, not an empty one: install it next to the extensions your users already have and open the console. A name collision appears as one widget painting another's data, which looks like your bug.

1. From the interface: **Package** button → select extension → download `.zip`
2. Or manually: compress the extension folder, with the folder containing `extension.json` as the only wrapper (or no wrapper at all)
3. Upload to GitHub Releases or any host, and treat the asset as immutable: new code means a new version and a new URL
4. Open a submission issue in the marketplace repo: <https://coreframe-marketplace.roftcore.work/> → "Submit an extension". Only the maintainer edits the registry, and every submission is reviewed first ([checklist](https://github.com/RoftCore/coreframe-marketplace/blob/main/docs/VERIFY.md))

The registry entry takes an optional `versions` array, newest first. It is what feeds the version dropdown and the **Update** button in the marketplace:

```json
{
  "id": "console",
  "version": "3.1",
  "versions": [
    {"version": "3.1", "download_url": ".../console-3.1/console.zip"},
    {"version": "3.0", "download_url": ".../console-1.1/console.zip"}
  ],
  "download_url": ".../console-3.1/console.zip"
}
```

Keep the flat `version` / `download_url` pair equal to the first array entry: older clients read only those two, and the card header shows that version. An extension without `versions` still installs, but the card offers a single version and no dropdown.

---

## Multi-language

See [`BRIDGE.md`](BRIDGE.md) for the complete extension protocol in Node.js, Go, Rust, etc.
