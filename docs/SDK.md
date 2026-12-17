# CoreFrame Extension SDK

The practical guide for building a third-party CoreFrame extension: from the
scaffold to a marketplace submission. This document is the *workflow*; the
reference material lives next to it and is linked, not repeated:

- [`EXTENSIONS.md`](EXTENSIONS.md) — manifest reference, widget payloads,
  permissions, HTTP API, frontend utilities.
- [`BRIDGE.md`](BRIDGE.md) — the JSON-RPC child-process protocol, for
  non-Python extensions and for understanding what the host does with yours.

## The mental model (read this first)

- **Your extension is its own OS process.** The host never imports your code.
  It spawns a child, applies your declared permission restrictions *before*
  importing `main.py`, and talks JSON-RPC over stdio. A crash, hang or native
  fault in your extension is killed and restarted; the dashboard stays up.
- **You cannot `import coreframe.*`.** There is no host package in the child
  (especially in the frozen `.exe`). Everything you get arrives through the
  `config` dict passed to `Extension.__init__` and through the HTTP API your
  frontend JS calls with `apiFetch`.
- **Code and data are separate trees.** Your folder is replaceable (install,
  update and rollback overwrite it). User data lives in `config['data_dir']`
  and survives every update. Anything you write into your own folder is
  disposable.
- **The frontend is shared.** Your `static/*.js` runs in the dashboard page,
  on the same main thread as every other widget. That is why the performance
  checklist at the end is not optional decoration.
- **Extensions keep their own license.** They are separate programs talking
  JSON-RPC over stdio, not derived works of the GPL-3.0-or-later core.

## Your first extension in 15 minutes

### 1. Copy the scaffold (2 min)

Copy `scaffolds/template-extension/` from the CoreFrame repo to a folder named
after your extension id, e.g. `hello_clock/`. You get:

```
hello_clock/
├── extension.json
├── main.py
└── static/
    ├── script.js
    └── style.css
```

### 2. Rename it everywhere (3 min)

The id is `snake_case`, unique, and appears in four places that must agree:

| Where | What to change |
|---|---|
| folder name | `hello_clock/` |
| `extension.json` | `"id": "hello_clock"`, plus `name`, `description`, `author`, `version` |
| `static/script.js` | `var EXT_ID = 'hello_clock';` |
| `static/style.css` | the selector `.ext-hello_clock .widget-body` |

The scaffold carries the two fields every new extension must declare (see
[Permissions](#permissions-0-5-and-consent) and
[Script scope](#script-scope-module-always)): `"permissions": { "level": "basic" }`
and `"script_scope": "module"`. Keep them when renaming.

An extension without a `permissions` field is treated as a legacy build: the
loader parks it in `pending_migration` and asks the user to migrate instead
of loading it. Declaring the lowest level that works avoids that entirely.

### 3. Make it do something (5 min)

Widgets are declared in the manifest; each widget's `action` names a method
on your `Extension` class. The scaffold already wires one:

```json
"widgets": [
  { "id": "my_widget", "type": "text", "label": "My Metric", "action": "my_action" }
]
```

```python
class Extension:
    def __init__(self, config):
        self.config = config

    def my_action(self):
        return {"value": 42}
```

Rename the widget id, label and method to yours. Keep the scaffold's
`on_stop()` discipline: join your threads and close your handles there. The
runner calls it on shutdown and gives you a short grace period; daemon
threads alone do not save you from a teardown crash.

### 4. Install it locally and look at it (5 min)

Extensions load from the data directory, not from the repo:

| Platform | Extensions folder |
|---|---|
| Windows | `~/Documents/CoreFrame/extensions/<id>/` |
| Linux | `~/.local/share/CoreFrame/extensions/<id>/` |

Copy your folder there and restart CoreFrame (or use the reload control in
Settings → Extensions). Your card appears in the grid; add it to a scene if
it is not visible. Then check the three surfaces that tell the truth:

1. **The card itself** — does it paint your value, or `--`?
2. **The browser console** — script errors, name collisions and failed
   fetches show up here first.
3. **Health** — `GET /api/extensions/health` reports load status, load time
   and the error when a load failed. A folder with `extension.json` but no
   `main.py` is listed with a `loadError` instead of vanishing.

Iterating: edit files in the installed folder, reload the extension, hard
refresh the window once if the frontend looks stale (extension JS/CSS are
served `no-store` with a cache buster, but a cached shell can outlive a
layout change).

## The manifest, field by field

`extension.json` is the whole contract. The authoritative table is in
[`EXTENSIONS.md`](EXTENSIONS.md#extensionjson); this is the short version
with the fields people actually get wrong marked.

| Field | Required | Notes |
|---|---|---|
| `id` | yes | `snake_case`, unique, matches the folder name. Changing it later makes you a different extension: new data dir, new consent, lost layout. |
| `name`, `description`, `author`, `icon`, `category` | name only | `icon` is a Feather icon name or an emoji. `category` is one of `system`, `ui`, `cybersecurity`, `media`, `fun`, `general`. |
| `version` | no (default `"1.0"`) | Bump it for every published build. The marketplace update button and the version dropdown key off this string; reusing a version for different code breaks rollback. |
| `language`, `main` | no | Defaults are `"python"` / `"main.py"`. `"node"` + `server.js` runs through the bridge instead ([`BRIDGE.md`](BRIDGE.md)). |
| `platforms` | no | `["windows"]`, `["linux"]` or both. Declare it honestly: a Windows-only extension offered on Linux is a support thread. |
| `grid_size` | no | Default card size on the 12-column grid, e.g. `{"w": 2, "h": 1}`. |
| `widgets` | yes | See [Widgets](#widgets-and-subwidgets). May be `[]` only for a menu-only extension. |
| `menu_items` | no | Sidebar entries, wired with `registerMenuHook` in your JS. |
| `js_modules`, `css_modules` | no | Filenames inside `static/`, loaded in declaration order, only when your card approaches the viewport. |
| `script_scope` | **declare it** | `"module"` for everything new. See below. |
| `permissions` | **declare it** | Lowest level that works. See below. |
| `realtime`, `refresh_interval` | no | `refresh_interval` is **milliseconds**. `0` means no polling. See [Realtime](#realtime-without-melting-the-dashboard). |
| `scroll`, `hideScrollbar`, `overlayable` | no | Card-body overflow behaviour. |
| `serve_data` | no | Publishes `data_dir` at `/ext-data/<id>/`. See [Data](#data_dir-and-serve_data). |
| `keep_alive` | no (default `true`) | Off-scene cards keep their decoded images/layout. Set `false` only if the widget must be genuinely torn down off-scene. |
| `scene_freeze` | no (default `true`) | Windows: your process tree is suspended while no widget is visible in the active scene. Set `false` for a background service or a global input hook — suspending a process that owns a `WH_MOUSE_LL`/`WH_KEYBOARD_LL` hook stalls input system-wide. |
| `appear_animation` | no | Pick a host-owned entrance by name (`fill-center`, `fill`, `rise`, `unfold`, `fade`, `none`). You cannot define your own. |
| `timeouts` | no | Per-method budget in seconds, e.g. `{"get_processes": 20}`. Declare it for a legitimately slow method instead of letting it die at the default budget. |

### Widgets and subwidgets

Each entry in `widgets[]` is one subwidget inside your card:

```json
{ "id": "cpu", "type": "chart", "label": "CPU", "action": "get_cpu" }
```

- `id` is unique **within your extension**; `label` is what the user reads.
- `action` names the Python method that produces the value. Omit it (or use
  `""`) for a static widget with no data.
- `click_action` wires a click on `badge`/`text`/`list` widgets to the same
  path as a menu item.
- `styles` declares swappable style names; your CSS implements them as
  `.widget-style-<name>` variable overrides.

Types and the exact payload each one expects (`text`, `badge`, `list`,
`chart`, `terminal`, `button`, `input`, `progress`, `form`, `dropdown`) are
documented with examples in
[`EXTENSIONS.md`](EXTENSIONS.md#widgets--types). Two rules cover most bugs:

- **Always return `{"value": ...}` or `{"error": "..."}`.** The bridge passes
  your dict through as-is when it has one of those keys.
- **Match the payload to the type.** A `badge` wants
  `{"status": "ok|warn|error", "text": "..."}`; a `list` wants
  `[{"label": ..., "value": ...}]`; a `chart` wants a number or
  `{"percent": n}`. A structure returned to a `text` widget renders as
  key/value rows (12 max), which is a fallback, not a design.

If your `js_modules` own the card's content, the core deliberately does not
drive your widgets: the poller and the refresh pass skip JS-owned cards so
your rendered table is never overwritten with the raw action payload. That
also means **you** own updating it.

## Actions

```python
def get_status(self):            # GET  /api/extension/<id>/get_status
    return {"value": "ok"}

def create(self, data):          # POST /api/extension/<id>/create  (JSON body)
    title = data.get("title", "Untitled")
    return {"value": title}
```

- GET calls `def action(self)`; POST passes the parsed JSON body as `data`.
- Method names starting with `_` are rejected (`Action not allowed`); unknown
  names return `404 Action <name> not found`. **Reserved by the bridge:**
  `start`, `stop`, `on_stop`, `config` and `ext_id` cannot be actions; a route
  with one of those names answers `reserved` and asks you to rename it (for
  example `start_recording`). Choose a public method name and keep lifecycle
  methods as `on_stop`/`on_start` only.
- **Budgets:** the well-known data-fetch methods (`get_config`,
  `get_entries`, `get_status`, `get_cpu`, `get_ram`, `get_gpu`, `get_disk`,
  `get_fortune`, `get_notes`, `get_ping`) time out after **0.8 s**; every
  other method after **30 s**. Three timeouts mark the widget `degraded`
  instead of blocking the dashboard. A slow method declares its budget in
  the manifest (`"timeouts": {"my_method": 20}`) — a budget below the
  method's real cost is a permanently red widget.
- Cache inside your process. The child stays alive between calls, so a
  module-level cache with a short TTL is the cheapest performance win there
  is. Recomputing the same expensive scan on every tick is how a widget
  earns a reputation.
- From JS, always call through the global `apiFetch` (it fetches the token
  and sends `X-CoreFrame-Token`). **It never rejects**: HTTP errors resolve
  as `{error: "..."}`, so check `data.error` instead of writing `try/catch`
  around it. Never use `alert()`/`confirm()`/`prompt()` — they are blocked
  in the host window and stall the caller; use `showToast` or a modal.

## Realtime, without melting the dashboard

```json
{ "realtime": true, "refresh_interval": 2000, "widgets": [ ... ] }
```

With `realtime: true` the host polls your widget actions server-side on a
dedicated thread and pushes values over the WebSocket; your extension is
then skipped by the HTTP poller. What the host already does for you:

- Fixed cadence with no drift accumulation, and a **50% duty cap**: a tick
  that overruns its interval pushes the next one at least as far away, so a
  slow action cannot pin a core.
- Updates are coalesced per extension (250 ms, latest wins) before they
  reach the page.
- Polling stops while your widget is hidden in every scene, and resumes
  when it becomes visible again. On Windows your whole process tree may
  also be scene-frozen (see `scene_freeze`).

Your side of the bargain:

- Pick the slowest interval that still feels alive. `2000`–`5000` ms is
  right for most metrics; `refresh_interval` is milliseconds, and treating
  it as seconds is the classic bug.
- Keep each tick cheap (see the CPU budget in the checklist). Do the
  expensive scan once, cache it, and let the tick read the cache.
- Do not add your own `setInterval` per widget in JS, and do not poll over
  HTTP what realtime already pushes. One timer per widget is a
  denial-of-service at dashboard scale.
- If work must survive a minimized window (playback, a conversion), hold a
  renderer lease with `cfKeepAlive(id, ttlMs, reason)` and release it when
  the work stops; if it must survive a scene switch, hold a scene lease
  with `cfKeepActive(extId, ttlMs, reason)` / `cfSceneLease(...)`. Leases
  buy back memory the host would otherwise release — they are for real
  work, never a default. Details in
  [`EXTENSIONS.md`](EXTENSIONS.md#global-frontend-utilities).

## Permissions 0–5 and consent

Declare the lowest level that does the job. Restrictions are enforced inside
your child process (file allowlist, socket blocking, subprocess blocking),
so code above its level gets `PermissionError`, not a warning.

| Level | Name | Can do | Consent |
|---|---|---|---|
| 0 | `basic` | UI only. No files, no network, no subprocess | no |
| 1 | `storage` | Read/write only its own `data/<id>/` | no |
| 2 | `user_files` | Own data + files the user picked (whitelist) | no |
| 3 | `network` | Outbound HTTP/HTTPS + read its own data | **yes** |
| 4 | `system` | System info, processes, any path, subprocesses | **yes** |
| 5 | `admin` | Full control: registry write, services, any file | **yes** |

```json
"permissions": {
  "level": "system",
  "requires": ["system_info"],
  "mediated": false,
  "escalation": {
    "admin": {
      "methods": ["registry_write", "service_control"],
      "description": "Disable startup entries"
    }
  }
}
```

- Levels 0–2 load silently. Levels 3–5 show a consent modal on first load,
  and again if a later version **raises** its level — the user re-consents
  at the new level, the extension is not hard-denied.
- `escalation.admin.methods` lists actions needing extra approval inside
  your base level. The user picks **Once** (consumed after one successful
  call) or **Always**. If denied, show a waiting state for 10 s with a
  cancel option, then a timeout message — never a red `Error: Escalation
  required`, and never retry in a loop (each retry fires another modal).
  The frontend flow is spelled out in
  [`EXTENSIONS.md`](EXTENSIONS.md#permissions).
- Admin operations go through `coreframe_helper.exe` (one UAC prompt), never
  by running CoreFrame as admin and never by direct `winreg`/`sc` calls.
  The helper pattern to copy into your own `main.py` is in the same section.
- Asking for `admin` when `storage` would do is the fastest way to fail
  marketplace review and to make users click "deny". Justify the level in
  your description: one sentence naming what it touches.

## Script scope: `module`, always

```json
{ "js_modules": ["script.js"], "script_scope": "module" }
```

Without it, your scripts are classic `<script>` tags in the page's **shared
global scope**: a top-level `function ensureCard()` in two extensions is one
function, and whichever loads last silently replaces the other. A
`let`/`const`/`class` collision is worse — the second declaration throws
`SyntaxError` and takes the whole script down. `"classic"` remains the
default only so extensions published before the field existed keep running.

With `"module"` your code gets its own top-level scope and strict mode. The
two consequences to design for:

- An inline handler in HTML you generate (`onclick="myFn()"`) cannot see a
  module-scoped function. Use `addEventListener`, or expose deliberately:
  `window.myExtApi = { ... }`.
- Nothing leaks to `window` unless you put it there. Prefix anything you do
  export with your extension id (`window.helloClockApi`), and name helpers
  as if there were no isolation anyway — it keeps stack traces readable and
  your code working if it ever lands in a classic page.

Full rationale and the migration notes are in
[`EXTENSIONS.md`](EXTENSIONS.md#script-scope).

## `data_dir` and `serve_data`

```python
import json, os

class Extension:
    def __init__(self, config):
        self.config = config
        self.data_dir = config.get('data_dir')   # .../CoreFrame/data/<id>/
        self.state_file = os.path.join(self.data_dir, 'state.json')

    def save(self, data):
        os.makedirs(self.data_dir, exist_ok=True)  # not created for you
        tmp = self.state_file + '.tmp'
        with open(tmp, 'w', encoding='utf-8') as f:
            json.dump(data, f)
        os.replace(tmp, self.state_file)          # atomic: no half-written state
        return {"value": "saved"}
```

- `data_dir` is the only place user data belongs: notes, configs, caches,
  downloads, media. It survives updates, rollbacks and reinstalls; your
  extension folder does not.
- The directory is **not created automatically** — create it when you first
  store something. At permission level 0 you cannot write there at all;
  storing anything means at least `storage`.
- Write state atomically (temp file + `os.replace`). A crash mid-write must
  not leave an empty file that the next boot reads as "no data".
- `"serve_data": true` publishes the data dir at `/ext-data/<id>/<path>`
  with Range/206 support, so `<audio>`/`<video>` can seek. Use it for local
  media and exports instead of putting them in the extension folder (which
  gets packaged and copied on install). Everything under `data_dir` becomes
  readable by the local page — do not store secrets there and then serve
  the folder.
- Your `static/` assets are served separately at `/ext-static/<id>/`.
  Images get immutable caching; `.js`/`.css`/`.html` are `no-store`.

## Libraries

Two ways to get a PyPI package, both ending in a plain `import`:

- **`requirements.txt`** in your extension folder (recommended). CoreFrame
  installs it into the shared `lib/` in the background on first load. The
  first call needing the package can race the install, so return a friendly
  `{"error": ...}` instead of crashing at import time.
- **A vendored `lib/` folder** inside the extension, copied into the shared
  lib on load. For offline or pinned packages.

Pin versions. `requirements.txt` understands environment markers, e.g.
`pywinpty==3.1.0; sys_platform == "win32"`; false markers are skipped before
CoreFrame asks pip to install anything. The shared lib is one interpreter's
wheels: if CoreFrame's Python changes, users may need to delete `lib/` and let
requirements reinstall — another reason to keep the list short.

### Windows frozen host: three rules from the field

1. **The frozen exe does not ship `_cffi_backend`.** A package that imports
   `cffi` (for example `vosk`) dies with `No module named '_cffi_backend'`.
   Use `ctypes` directly against the native library instead of importing the
   Python wrapper. CoreFrame's worker will not fix that import for you.
2. **CoreFrame installs with pip `--only-binary :all:` into one shared `lib/`.**
   A dependency that publishes only an sdist (for example `srt`, pulled by
   `vosk`) rejects the whole transaction, so nothing is installed and the
   extension never imports. Prefer zero pip dependencies on Windows for native
   libraries: download the exact binary with a pinned SHA-256 only when the
   user presses a button, and show its size first. Never download at import or
   in the background.
3. **Surface the real error.** Do not wrap imports or native calls in a bare
   `except` that returns "not available". Return the actual exception text
   (`type(e).__name__: e`) and, for Windows API calls, the return code
   (`waveInOpen rc=...`). A generic message hides the cause and the user can
   only report "it does not work".

## Packaging the zip (POSIX paths, always)

From the UI: **Package** button → select the extension → download the
`.zip`. Manually, the rule is one folder containing `extension.json` as the
only wrapper, or no wrapper at all — and **arcnames always use `/`**.

A zip packaged on Windows with backslash arcnames (`static\script.js`)
extracts as a folder on Windows and as one literal filename on Linux, where
`/ext-static/` then 404s. If you script the packaging, force POSIX names:

```python
import os, zipfile

src = 'hello_clock'
with zipfile.ZipFile('hello_clock-1.0.zip', 'w', zipfile.ZIP_DEFLATED) as z:
    for root, dirs, files in os.walk(src):
        dirs[:] = [d for d in dirs if d not in ('__pycache__', '.git')]
        for name in files:
            full = os.path.join(root, name)
            arc = os.path.relpath(full, os.path.dirname(src)).replace(os.sep, '/')
            z.write(full, arc)
```

Before uploading, list the archive and read it like a stranger:

- `extension.json` and `main.py` present, at the wrapper root.
- No `__pycache__/`, `.git/`, test fixtures, or your own `data/` — user data
  must never ship inside the package.
- No absolute paths, no `../`, no duplicate entries. The installer validates
  and rejects traversal, drive/UNC paths and collisions before touching the
  installed copy, so a bad archive fails loudly instead of half-installing.

`extension.json` must appear exactly once. The Package route skips the
on-disk manifest during the directory walk and writes the authoritative copy
once (with the `author` override); a hand-written script must do the same.
Six published marketplace zips carried it twice and every install failed with
`duplicate path in archive: extension.json collides with extension.json`.
- Install the exact zip you are about to publish into a clean CoreFrame and
  watch it load. The zip you tested is the zip you ship.

## Testing locally

Minimum pass before you call it done:

1. **Fresh install** from the packaged zip, not from your working folder.
2. **Consent from zero**: revoke the grant (Settings → Extensions, or
   `POST /api/extensions/<id>/permissions/revoke`) and confirm the modal
   appears at the level you declared — and does not appear at levels 0–2.
3. **A full dashboard**, not an empty one. Install it next to the extensions
   your users already have and open the console: a name collision looks
   like one widget painting another's data.
4. **Scene switches** with your card visible, off-scene, and back. Off-scene
   work must pause (or hold a lease on purpose); returning must repaint
   current values, not stale ones.
5. **Minimize and restore.** A parked renderer runs no JS and stops audio;
   if that breaks your extension, you need a `cfKeepAlive` lease, not a
   complaint.
6. **Kill it.** Make an action raise, hang, and return garbage. The widget
   should show an error or go `degraded`; the host and the other widgets
   must not notice.
7. **API smoke test** with curl, the way your JS calls it:

```bash
TOKEN=$(curl -s http://127.0.0.1:8420/api/token | jq -r .token)
curl -H "X-CoreFrame-Token: $TOKEN" http://127.0.0.1:8420/api/extensions/health
curl -H "X-CoreFrame-Token: $TOKEN" http://127.0.0.1:8420/api/extension/<id>/<action>
```

8. **Idle cost**: leave the dashboard open, untouched, for a minute and look
   at CPU per process (host, renderer, your child). Idle should cost
   ~nothing. If it does not, the checklist below is where the money went.

## Publishing to the marketplace

1. **Host the zip somewhere immutable** (GitHub Releases is the usual
   choice). Treat the asset as write-once: new code means a new `version`
   in `extension.json`, a new zip and a new URL. Never replace the bytes
   under an existing version — rollback and the update button both assume
   a version names one build.
2. **Compute the SHA-256 of the exact asset** and include it in your
   submission, so the registry can pin the bytes you published:

   ```bash
   sha256sum hello_clock-1.0.zip
   # Windows: Get-FileHash .\hello_clock-1.0.zip -Algorithm SHA256
   ```
3. **Open a submission issue** in the marketplace repo via
   <https://coreframe-marketplace.roftcore.work/> → "Submit an extension".
   Only the maintainer edits the registry, and every submission is reviewed
   first ([review checklist](https://github.com/RoftCore/coreframe-marketplace/blob/main/docs/VERIFY.md)).
   The registry format itself lives in that repo
   ([`docs/FORMAT.md`](https://github.com/RoftCore/coreframe-marketplace/blob/main/docs/FORMAT.md)) —
   check it at submission time; it is the schema of record.
4. **Versions**: the registry entry carries an optional `versions` array,
   newest first, feeding the version dropdown and the **Update** button:

   ```json
   {
     "id": "hello_clock",
     "version": "1.1",
     "versions": [
       { "version": "1.1", "download_url": ".../hello_clock-1.1.zip", "sha256": "<hex>" },
       { "version": "1.0", "download_url": ".../hello_clock-1.0.zip", "sha256": "<hex>" }
     ],
     "download_url": ".../hello_clock-1.1.zip"
   }
   ```

   Keep the flat `version` / `download_url` pair equal to the first array
   entry: older clients read only those two. Keep old versions downloadable
   — they are the rollback path.
5. **Raising your permission level in an update** re-asks consent at the new
   level. Say so in the release notes; a surprise modal reads as a bug.

## Quality and performance checklist

Budgets are measured on the dashboard your users actually run: many cards,
one main thread, a renderer that sleeps when minimized.

**Backend / CPU**

- [ ] A data-fetch action answers in **well under the 0.8 s budget** —
      target p95 < 200 ms; anything slower is cached, backgrounded, or
      declares a `timeouts` entry.
- [ ] Idle cost is ~0: no busy loops, no sub-second polling of the OS, no
      thread that wakes to check nothing changed. Realtime interval is the
      slowest that still feels alive (≥ 1000 ms unless the data truly moves
      faster).
- [ ] Payloads stay small: lists are capped by the core at 300 rows and
      terminal output at 100 KB, but shipping megabytes per tick to be
      truncated is still your CPU. Send deltas or summaries, not dumps.
- [ ] `on_stop()` joins threads and closes handles; the process exits
      cleanly on stdin EOF.

**Frontend / DOM**

- [ ] **Never touch the DOM when nothing changed.** Compare the new value
      with what is painted (keep the last string/number) and return early.
      A realtime tick that rewrites identical `innerHTML` every 2 s is a
      style recalc and layout on every tick, forever.
- [ ] Update text with `textContent`, not `innerHTML`, when the value is
      text. Build rows once and update cells; do not rebuild a whole table
      to change one number.
- [ ] No layout reads (`offsetWidth`, `getBoundingClientRect`) inside a
      write loop; batch reads, then writes. Prefer `transform`/`opacity`
      for animation — animating `top`/`left`/`width` forces layout per
      frame.
- [ ] No large-area `backdrop-filter: blur()` or permanent decorative
      animations on the card. Measured on real dashboards, widget blur was
      the difference between ~74% and ~15% of a core at idle; a 2 px
      animated line cost most of a GPU core. Decoration pays rent or goes.
- [ ] No per-widget `setInterval`; no HTTP polling for realtime data; pause
      your own timers when the card is off-scene or the window is hidden.
- [ ] Images: `decoding="async"`; do not put `loading="lazy"` on an image
      you draw into a canvas (late load = blank canvas). Size images to
      the card; a 4K photo in a 2×1 widget is decoded at 4K.
- [ ] Leases (`cfKeepAlive` / `cfKeepActive`) are held only while real
      work runs and released immediately after.

**Correctness / manners**

- [ ] `"script_scope": "module"`, exported names prefixed with your id.
- [ ] Lowest permission level that works, justified in the description.
- [ ] Errors return `{"error": "..."}` with a message a user can act on;
      escalation denial shows the waiting state, not a red error.
- [ ] No `alert()`/`confirm()`/`prompt()`; no `import coreframe.*`; no
      writing outside `data_dir` below level 4.
- [ ] Works next to a full dashboard, across scene switches, minimize and
      restart; tested from the packaged zip on a clean install.

## Common errors

| Symptom | Cause | Fix |
|---|---|---|
| Extension listed with `loadError: Module has no Extension class` | `main.py` defines no class named exactly `Extension` | Rename the class; the loader instantiates `Extension(config)` |
| Extension never loads, migration prompt instead | No `permissions` field (legacy manifest) | Declare `permissions.level`, even if it is `basic` |
| Consent modal on every start | Level ≥ 3 and the grant was revoked, or the version keeps raising the level | Grant once at a stable level; do not oscillate levels between versions |
| `PermissionError` on `socket` / `subprocess.Popen` | Level below `network` (3) / `system` (4); both are replaced with raisable classes in the child | Raise the declared level — and justify it — or remove the call |
| Widget shows `--` forever | Action returned a shape the widget cannot render, timed out, or the poller is parked because the card is hidden in every scene | Check the payload shape for the type, `/api/extensions/health`, and scene visibility |
| Widget marked `degraded`, `Timeout: ... no responde` | Action slower than its budget (0.8 s data-fetch / 30 s other) | Cache, background the work, or declare `"timeouts": {"method": seconds}` |
| Updates every 2000 seconds | `refresh_interval` treated as seconds | It is milliseconds: `2000` = 2 s |
| One widget paints another's data; `Identifier 'X' has already been declared` | Classic script scope name collision | `"script_scope": "module"` and prefix exported names |
| Inline `onclick` does nothing after switching to module | Module functions are not globals | `addEventListener`, or `window.myFn = myFn` deliberately |
| JS/CSS 404 on Linux, fine on Windows | Zip packaged with backslash arcnames (`static\script.js`) | Repackage with POSIX `/` arcnames (snippet above) |
| `FileNotFoundError` writing state | `data_dir` does not exist yet, or level 0 cannot write | `os.makedirs(data_dir, exist_ok=True)`; declare at least `storage` |
| `apiFetch` promise never rejects, error handling dead | It resolves `{error: "..."}` by design | Check `data.error` / match the message string |
| Escalation modal spam | Retrying the action in a loop while waiting for approval | One waiting UI, poll permissions, retry once when granted |
| `Access is denied` on registry/service operations | Direct `winreg`/`sc` from a non-admin process | Use the `coreframe_helper.exe` UAC pattern from `EXTENSIONS.md` |
| Import of a PyPI package fails on first load | `requirements.txt` install still running in the background | Return a friendly `{"error": ...}` and retry on the next call |
| Non-ASCII text arrives as `�` | Something in your chain is not UTF-8 (the host pipes are pinned UTF-8) | Open files with `encoding='utf-8'`; do not print to stdout — stdout is the protocol |
| Extension works from source, broken from the zip | The zip is missing files, has the wrong wrapper, or ships your dev `data/` | List the archive, install the exact zip clean, compare |

One last rule that prevents half of the table: **stdout is the protocol.**
In a Python extension, `print()` writes into the JSON-RPC pipe. Log to a
file under `data_dir` (or stderr, which the host captures and logs), never
to stdout.

### `eager_assets`

Assets normally load only when a card nears the viewport. An extension that
must listen globally (for example for the host hotkey event `host_hotkey`)
sets `"eager_assets": true` in its manifest so its JS/CSS load at startup
even if its card is hidden or off-screen. Use it sparingly: it costs startup
time for every user.
