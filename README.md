# CoreFrame

**A desktop control center whose extensions are real OS processes.** Grid widgets, scenes and a
Python/Node extension system where each extension runs isolated - its own process, its own declared
permission level - so it can reach the actual machine without being able to take the app down.

<p align="center">
  <img src="https://img.shields.io/github/v/release/RoftCore/CoreFrame?label=release&color=blue" alt="Latest release">
  <img src="https://img.shields.io/badge/python-3.13-blue" alt="Python">
  <img src="https://img.shields.io/badge/platform-windows%20%7C%20linux-lightgrey" alt="Platform">
  <img src="https://img.shields.io/badge/license-GPLv3-blue" alt="License">
</p>

<table>
  <tr>
    <td style="border: 2px solid white; padding: 0;">
      <img src="https://github.com/user-attachments/assets/46f292dd-f620-4290-9d20-4dc199c2f86f" width="400">
    </td>
    <td style="border: 2px solid white; padding: 0;">
      <img src="https://github.com/user-attachments/assets/1270c893-23cd-461e-a295-f682203b476d" width="400">
    </td>
  </tr>
</table>

**Why this and not another dashboard.** Web dashboards (Homepage, Dashy, Homarr) *draw* widgets;
CoreFrame *runs* them. Every extension is a separate OS process talking JSON-RPC over stdio, with a
permission level enforced inside that child:

- **Isolation** - a crashed, hung or hostile extension is killed and restarted; the host stays up and the other extensions keep working.
- **Six levels** - `basic`, `storage`, `user_files`, `network`, `system`, `admin`, with a consent modal before anything above `network`.
- **Real OS reach** - HID devices, a real PTY, Win32 windows, processes, services: things a browser tab cannot touch.
- **Marketplace** - a versioned catalog with install, update and rollback from the UI.

Some extensions are Windows-only because they talk to Windows hardware (`razer_mouse`,
`overlay_windows`, `win_tweaker`, `windows_autoruns`, and the PTY under `console`). The core, the
widget engine, the marketplace and the psutil-based extensions are not, and there is a Linux build
that CI boots under Xvfb on every push: it is not a compile-only promise.

---

## Table of Contents

- [Installation](#installation)
  - [Windows](#windows)
  - [Linux](#linux)
  - [Running from source](#running-from-source)
  - [Release files](#release-files)
  - [Updating](#updating)
  - [Dependencies](#dependencies)
  - [Building from source](#building-from-source)
- [How it works](#how-it-works)
- [Permissions](#permissions)
- [Using the API](#using-the-api)
- [Installing libraries](#installing-libraries)
- [Usage & options](#usage--options)
  - [Extensions](#extensions)
  - [Options](#options)
  - [Marketplace](#marketplace)
  - [Creating an extension](#creating-an-extension)
- [License](#license)

---

## Installation

### Windows

1. Download **`CoreFrame-Windows.exe`** from the [latest release](https://github.com/RoftCore/CoreFrame/releases).
2. Run it. Windows shows **"Windows protected your PC"** because the binary is not code-signed yet:
   click **More info -> Run anyway**. Every release also ships `SHA256SUMS.txt`, so you can check
   the file first with `Get-FileHash .\CoreFrame-Windows.exe -Algorithm SHA256`.
3. The first launch deploys the program into `%USERPROFILE%\Documents\CoreFrame\bin\host` and opens
   the dashboard; later launches reuse that tree (~3.6 s to ready) and nothing is written to `%TEMP%`.
4. To update, replace the `.exe`. Extensions, scenes, consents and data live in `Documents\CoreFrame`
   and are never touched.

Portable, no installer, no Python, no pip, no terminal.

### Linux

**Debian 13+ / Ubuntu 24.04+ (recommended):** download **`CoreFrame-Linux.deb`** and install it.
The package pulls the GTK3 and WebKit2GTK runtime it needs, puts the binary in
`/opt/coreframe`, a `coreframe` launcher on your `PATH`, and the entry and icon in your
application menu.

```bash
sudo apt install ./CoreFrame-Linux.deb   # apt resolves the dependencies
coreframe                                # or launch it from the menu
```

The PyGObject binding travels inside the binary, so **the system Python version does not
matter** (3.11, 3.12, 3.13, whatever the distro ships). The toolkit does not: GLib, GTK and
WebKitGTK come from the distribution, so the floor is a distro with
`libgirepository-1.0-1`, `libgtk-3-0` and `gir1.2-webkit2-4.1` — Debian 13 and Ubuntu 24.04
or newer. Debian 12 and Ubuntu 22.04 are too old (their GLib predates what the bundled
binding links against).

Your data lives in `~/.local/share/CoreFrame/` and survives updates and removal. Start on
boot writes `~/.config/autostart/coreframe.desktop`.

**Any other distribution:** the window needs the WebKit2GTK runtime and its typelibs (the
PyGObject binding travels inside the binary, so the system Python is irrelevant):

- Fedora: `sudo dnf install webkit2gtk4.1`
- Arch: `sudo pacman -S webkit2gtk-4.1`

Then download **`CoreFrame-Linux`**, `chmod +x CoreFrame-Linux` and run it. It is the same
binary the `.deb` installs; it just has no menu entry.

**In a virtual machine**, enable 3D acceleration (VirtualBox: Settings → Display → *Enable 3D
Acceleration*; VMware: *Accelerate 3D graphics*). Without it WebKitGTK only repaints the
regions that change, which shows as a window that is blank until you hover over things.
`docs/LINUX.md` has the troubleshooting entry, what works where, and how to test a build in a
VM.

**macOS:** no build yet. The window layer would need a WKWebView host, and nothing here promises it.

- **Marketplace:** <https://coreframe-marketplace.roftcore.work/> - the registry CoreFrame reads by default, and where extensions are submitted for review.

### Running from source

If you prefer to run from source (e.g. for development or if there's no binary for your architecture):

```bash
git clone https://github.com/RoftCore/CoreFrame
cd CoreFrame
python -m venv venv
# Windows:
venv\Scripts\activate
# Linux:
source venv/bin/activate
pip install -r requirements.txt
python run_coreframe.pyw
# The window opens itself; the dashboard is also at http://127.0.0.1:8420
```

### Release files

| File | Description |
|------|------------|
| `app.py` | Flask + SocketIO server |
| `run_coreframe.pyw` | Native window launcher (pywebview) |
| `coreframe/` | Backend package (routes, extensions, permissions, bridge) |
| `coreframe_helper.py` / `coreframe_helper.exe` | UAC elevation helper (admin operations) |
| `static/` | Frontend (HTML, CSS, JS) |
| `docs/` | Guides (EXTENSIONS.md, BRIDGE.md) |
| `scaffolds/template-extension/` | Extension scaffold template |
| `CoreFrame.spec` | PyInstaller config (onedir host tree) |
| `launcher/CoreFrameStub.cs` | Single-exe launcher: deploys the host once, then just spawns it |
| `requirements.txt` | Python dependencies |
| `blitz-viewer/` | Experimental Blitz + Boa renderer (`cf-blitz`); CI artifact, not bundled |

### Where your data lives

Code and user data are strictly separated:

| What | Windows | Linux |
|------|---------|-------|
| Your data | `~/Documents/CoreFrame/` | `~/.local/share/CoreFrame/` |
| Extensions | `.../CoreFrame/extensions/<id>/` | same |
| Per-extension data | `.../CoreFrame/data/<id>/` | same |
| Shared libs | `.../CoreFrame/lib/` | same |
| Widget layout | `.../CoreFrame/widget_state.json` | same |
| Consents | `.../CoreFrame/permissions_consent.json`, `permissions_denied.json` | same |

### Updating

**Binary:** just download the new version from [Releases](https://github.com/RoftCore/CoreFrame/releases) and replace your old file. Your data (widgets, scenes, extensions, extension data) stays in `~/Documents/CoreFrame/`.

**Source:**

```bash
git pull
# If dependencies changed:
pip install -r requirements.txt --upgrade
```

### Dependencies

- **Python 3.13** (3.14 segfaults natively; see `AGENTS.md` pitfall 24)
- Flask, Flask-SocketIO, pywebview (see `requirements.txt`)
- Build only: PyInstaller

### Building from source

```bash
pip install pyinstaller
pyinstaller CoreFrame.spec            # onedir host tree -> dist/host/
pyinstaller coreframe_helper.spec     # UAC helper -> dist/coreframe_helper.exe
python tools/build_host_zip.py        # helper into the tree, tree -> dist/host.zip
python tools/build_stub.py            # host.zip + launcher/*.cs -> dist/CoreFrame.exe
# ./dist/CoreFrame.exe  (Windows, single file)
```

### Tests

```bash
pip install -r requirements-dev.txt
python -m pytest -q tests
```

They run against the real application object with a throwaway data root
(`COREFRAME_DATA_DIR`), so nothing touches `~/Documents/CoreFrame`. CI runs the
same command on every push, before the build: the API surface, the extension
scanner, the disabled-state file and the permission table.

`dist/CoreFrame.exe` is the launcher: the first run unpacks the host into
`Documents/CoreFrame/bin/host/`, writes `host.stamp` and `host.version`, and every
later run only checks the stamp and starts `bin/host/CoreFrame.exe` — nothing is
unpacked again. Replacing the exe with a newer build changes the stamp and swaps
the whole program tree once; your extensions, data, settings and consents live in
`Documents/CoreFrame/` and are never touched. The C# step needs nothing but
`csc.exe` from .NET Framework 4.x, which ships with Windows. On Linux the build is
still a onefile EXE (no launcher stub).

---

## How it works

```
┌─────────────┐  JSON-RPC stdin/stdout  ┌──────────────────┐
│  CoreFrame  │ ◄─────────────────────► │ ext #1 (process) │
│  (Flask +   │                         ├──────────────────┤
│   web UI)   │ ◄─────────────────────► │ ext #2 (process) │
└─────────────┘                         └──────────────────┘
       │ HTTP API (:8420)          each extension = own OS process
       ▼
  dashboard, scenes,
  consent modals, UAC
```

- **Server:** Flask + Flask-SocketIO on `http://127.0.0.1:8420`. Serves the dashboard and a REST + WebSocket API.
- **Isolation:** every Python extension runs in its **own OS process** (`CoreFrame.exe --ext-runner <config>`), talking JSON-RPC over stdin/stdout. A crashing or malicious extension cannot take down CoreFrame or read other extensions' memory.
- **Enforcement:** the child process gets OS-level restrictions based on its permission level (file paths, network, subprocess). See [Permissions](#permissions).
- **Frontend:** the dashboard calls the API; widgets poll or receive WebSocket pushes.

Full protocol: [`docs/BRIDGE.md`](docs/BRIDGE.md). Full extension guide: [`docs/EXTENSIONS.md`](docs/EXTENSIONS.md).

---

## Permissions

Every extension declares a level in `extension.json`. CoreFrame enforces it in the child process — code running above its level gets `PermissionError`.

| Level | Name | Can do | Consent modal? |
|-------|------|--------|----------------|
| 0 | `basic` | UI only. No files, no network | No |
| 1 | `storage` | Read/write only its own `data/<id>/` folder | No |
| 2 | `user_files` | Only files **you** pick (whitelist) | No |
| 3 | `network` | Outbound HTTP/HTTPS + read its own data | **Yes** |
| 4 | `system` | System info, processes, registry (read) **+ run subprocesses** (e.g. `ffmpeg`) | **Yes** |
| 5 | `admin` | Full control: registry write, services, any file | **Yes** |

```json
{
  "permissions": {
    "level": "system",
    "requires": ["subprocess"],
    "mediated": false,
    "escalation": {
      "admin": {
        "methods": ["registry_write", "service_control"],
        "description": "Disable startup entries"
      }
    }
  }
}
```

- Levels 0–2 load silently. Levels 3–5 show a consent modal on first run.
- **`escalation`**: individual methods that need an extra approval even inside the base level. The user picks **Once** (single use, then consumed) or **Always** (permanent). Denying keeps the widget in a 10-second waiting state, not an error.
- **Admin operations** (`registry_write`, `service_control`, `delete_file`, …) never run CoreFrame as admin. They go through `coreframe_helper.exe`, which triggers a single Windows UAC prompt.

Details: [`docs/EXTENSIONS.md`](docs/EXTENSIONS.md) (permissions section).

---

## Using the API

Base URL: `http://127.0.0.1:8420`

**Auth:** a random token is generated on each launch. Get it without auth, then send it on every other call:

```bash
TOKEN=$(curl -s http://127.0.0.1:8420/api/token | jq -r .token)
curl -H "X-CoreFrame-Token: $TOKEN" http://127.0.0.1:8420/api/extensions
```

(`GET /api/token`, `/api/health`, `/api/debug` need no token. Everything else under `/api/` returns `403 Unauthorized` without the `X-CoreFrame-Token` header.)

**Main endpoints:**

| Method | Endpoint | What it does |
|--------|----------|--------------|
| GET | `/api/extensions` | List extensions (config, widgets, permission info, consent state) |
| GET/POST | `/api/extension/<id>/<action>` | Call an extension method. GET = no args, POST = JSON body as `data` |
| GET | `/api/extensions/health` | Load status per extension |
| GET | `/api/widget-state` / POST | Get/save scene + widget layout |
| GET/POST | `/api/scenes`, `PUT/DELETE /api/scenes/<id>` | Manage scenes |
| GET | `/api/extensions/<id>/permissions` | Granted level + escalations |
| POST | `/api/extensions/<id>/permissions/grant` | Grant `{level, escalations[]}` |
| POST | `/api/extensions/<id>/permissions/revoke` | Revoke all |
| POST | `/api/extensions/<id>/permissions/escalation` | Grant/deny one method `{method, grant, once}` |
| GET | `/api/extensions/pending_consent` | Extensions waiting for a decision |
| POST | `/api/install_extension` | Install a `.zip` |
| DELETE | `/api/extensions/<id>` | Uninstall |
| GET | `/ext-static/<id>/<file>` | Extension frontend files (`static/`) |

**Calling an extension method:**

```bash
# GET → calls def get_status(self)
curl -H "X-CoreFrame-Token: $TOKEN" \
    http://127.0.0.1:8420/api/extension/<ext_id>/get_status

# POST → calls def create(self, data) with the JSON body
curl -X POST -H "X-CoreFrame-Token: $TOKEN" -H "Content-Type: application/json" \
  -d '{"title":"Hi","body":"..."}' \
    http://127.0.0.1:8420/api/extension/<ext_id>/create
```

Extension methods must return `{"value": ...}` or `{"error": ...}`.
Data-fetch calls time out after **0.8s** (long operations: 30s); after 3 timeouts the widget is marked `degraded` instead of blocking CoreFrame.

**From extension JavaScript**, always use the global helper (it handles token + JSON for you):

```javascript
// GET
apiFetch('/api/extension/my_ext/get_status').then(function(data) {
  console.log(data.value);
});
// POST
apiFetch('/api/extension/my_ext/create', {
  method: 'POST',
  body: JSON.stringify({ title: 'Test' })
});
```

> Note: `apiFetch` resolves to `{error: ...}` on HTTP errors (it does not throw), and strips extra fields — check `data.error` / the message string.

---

## Installing libraries

Extensions often need PyPI packages (`trimesh`, `yt_dlp`, `psutil`…). Two ways, both land in the shared `.../CoreFrame/lib/` visible to every extension process:

**Option A — `requirements.txt` (recommended).** Put it in the extension folder:

```
trimesh
numpy
scipy
```

CoreFrame installs it in the background on first load (`pip install --prefix <DATA_DIR>/lib ...`). No restart needed — but the first call needing the lib may fail until install finishes, so handle that gracefully.

**Option B — ship a `lib/` folder** inside the extension. On load it is copied into the shared lib and removed from the extension. Useful for vendored or offline packages.

**Using them:** just `import` normally. The child process `sys.path` already includes the extension folder, the shared lib, and its `Lib/site-packages` (Windows) / `lib/python3.13/site-packages` (Linux):

```python
import yt_dlp  # works if installed via A or B
```

> Sandboxing note: libraries that **subclass `subprocess.Popen`** (like `yt_dlp`) import fine at levels < 4 — CoreFrame replaces `Popen` with a raisable *class*, not a function. Actually *spawning* processes still requires level ≥ 4 and raises `PermissionError` otherwise.

---

## Usage & options

### Dev mode

```bash
python app.py
# http://127.0.0.1:8420
```

### Desktop mode

```bash
python run_coreframe.pyw
# Native window, no browser needed
```

### Extensions

Extensions are loaded automatically from `~/Documents/CoreFrame/extensions/`. They can be:

- **Python**: an `extension.json` plus `main.py` with an `Extension` class. Runs isolated in its own subprocess — no `importlib` in the main process.
- **Multi-language** (Node.js, Go, etc.): use the JSON-RPC bridge over stdin/stdout. The `extension.json` must set `"language"` and `"main"`.

Each extension exposes widgets that appear in the grid. Widgets update:
- **Polling**: the widget calls the REST API periodically
- **Realtime**: if `extension.json` has `"realtime": true`, a daemon thread pushes data over WebSocket

Extensions that fail to load don't block the system. They appear in the Extensions panel with a ⚠ icon and can be deleted.

### Options

| Context | Action |
|---------|--------|
| Scene bar | Click → switch scene. Drag & drop → reorder. Right-click → icon, delete |
| Widget context menu | Hide, Move, Resize, Change Style |
| Settings (⚙️) | Scene Settings (label, icon, grid size, delete), Extensions (list, delete), Marketplace |
| Resize | Drag bottom-right corner of widget |
| Move | Context menu → move mode → click destination |
| F11 | Toggle fullscreen |

### Marketplace

CoreFrame reads one registry URL and renders the Marketplace panel from it. The default is the
official RoftCore marketplace:

```
https://coreframe-marketplace.roftcore.work/registry.json
```

If that host does not answer (DNS not ready, certificate, or a network that cannot resolve the
domain), CoreFrame falls back to the GitHub Pages copy at
`https://roftcore.github.io/coreframe-marketplace/registry.json` before giving up.

To point an install at a mirror or a private marketplace, add the key to
`~/Documents/CoreFrame/coreframe.json` (or set `COREFRAME_MARKETPLACE_URL`, which wins). An
override is used alone: the official fallback is not appended to it.

```json
{ "marketplace_url": "https://example.org/my-registry.json" }
```

A registry is a JSON file with an `extensions` array; see the
[format](https://github.com/RoftCore/coreframe-marketplace/blob/main/docs/FORMAT.md) and the
[browse page](https://coreframe-marketplace.roftcore.work/). The registry is cached for 120
seconds, so a change shows up within two minutes of a push. Submissions go through an issue in the
[marketplace repo](https://github.com/RoftCore/coreframe-marketplace/issues/new?template=submission.yml)
and are reviewed before they are listed.

### Creating an extension

Full guide at [`docs/EXTENSIONS.md`](docs/EXTENSIONS.md).

**Python — minimum:**

```
extensions/my_extension/
├── extension.json
├── main.py
├── requirements.txt   (optional — auto-installed to shared lib)
├── lib/               (optional — vendored packages, synced to shared lib)
└── static/            (optional — served at /ext-static/my_extension/...)
    ├── script.js
    └── style.css
```

**extension.json:**
```json
{
  "id": "my_extension",
  "name": "My Extension",
  "icon": "star",
  "version": "1.0",
  "author": "Your name",
  "category": "general",
  "permissions": { "level": "basic" },
  "js_modules": ["script.js"],
  "css_modules": ["style.css"],
  "script_scope": "module",
  "widgets": [
    { "id": "greeting", "type": "text", "label": "Greeting", "action": "get_greeting" }
  ]
}
```

**`script_scope: "module"` is the recommendation, and it is cheap to follow.** Without it, every extension shares one global scope and a helper with the same name in two extensions is a single function - whichever loads last wins, so one widget silently runs the other's code. With it, your script gets its own scope. The two things it changes: strict mode, and an inline `onclick="fn()"` in your HTML needs `window.fn = fn` (prefer `addEventListener`). Details in [Script scope](docs/EXTENSIONS.md#script-scope).

**main.py:**
```python
class Extension:
    def __init__(self, config):
        self.config = config
        # config['data_dir'] -> your writable folder (create on demand)

    def get_greeting(self):
        return {"value": "Hello from my extension!"}
```

**Node.js — minimum:**

```json
{
  "id": "my_api",
  "language": "node",
  "main": "server.js",
  "permissions": { "level": "basic" },
  "widgets": [
    { "id": "status", "type": "text", "label": "Status", "action": "get_status" }
  ]
}
```

```javascript
// server.js
const rl = require('readline').createInterface({ input: process.stdin, stdout: process.stdout, terminal: false });
rl.on('line', (line) => {
  const { method, id } = JSON.parse(line);
  if (method === 'get_status') process.stdout.write(JSON.stringify({ result: 'OK', id }) + '\n');
});
```

Extensions are packaged as `.zip` from the UI (Package button, visible in dev mode) and distributed via GitHub or the community marketplace.

## License

CoreFrame is free software: you can redistribute it and/or modify it under the
terms of the **GNU General Public License, version 3 or (at your option) any
later version**, as published by the Free Software Foundation.

Copyright (C) 2025-2026 RoftCore. The full text is in [LICENSE.md](LICENSE.md);
authors in [AUTHORS](AUTHORS), attribution in [NOTICE](NOTICE), third-party
components in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

There is no warranty, to the extent permitted by law.

**License history:** releases up to and including `v1.0.2` were published under
the MIT license. From `v1.1.0` onward the project is GPL-3.0-or-later, so any
fork of the 1.1 line has to stay free. Extensions are separate programs: they
run in their own process and talk JSON-RPC over stdio, so they are not derived
works of the core and keep whatever license their author chooses.
