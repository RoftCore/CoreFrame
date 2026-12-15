# Renderer engines

CoreFrame draws its dashboard with one of two window layers, chosen per launch:

| Engine | Window | Notes |
| --- | --- | --- |
| `webview2` (default) | pywebview + Microsoft Edge WebView2 | Windows 10 with the WebView2 runtime, Windows 11. |
| `servo` (optional) | an external `servoshell.exe` | Never bundled. The user installs it. |

The choice lives in `coreframe.json` as `"engine"` and is read before any window
library is imported: with Servo, the host never imports pywebview and no WebView2
process is created. Changing the engine needs a restart; a window cannot be
swapped in place.

## Servo

- Pinned version: **0.9.0** (`servo-x86_64-windows-msvc.zip`), SHA-256
  `138a9150ede0c7a0fd14c0fb2ba51742c02939d1a14600763a4fe58046722c57`.
  Update the three constants in `coreframe/host/servo.py` together and re-test in
  the VM; never follow "latest".
- Discovery order: `COREFRAME_SERVO_PATH` → `%LOCALAPPDATA%\CoreFrame\servo\<version>\servoshell.exe`
  → `%LOCALAPPDATA%\CoreFrame\servo\servoshell.exe` → `PATH`.
- The ZIP is not Authenticode-signed; the trust anchor is the pinned hash. A user
  who chooses the automatic download must be told about SmartScreen.
- `coreframe/host/servo.py` has the verified installer (`install_from_zip`) and
  the Win32 focus/minimize/mode helpers. The binary is never executed during
  installation.
- Launch line: `servoshell.exe --enable-experimental-web-platform-features --window-size=1280x800 <url>`
  and `--no-native-titlebar` when the saved window mode is frameless.

### Known limitation (0.9.0)

`servoshell` is a browser shell: it always shows its own tab strip and URL bar.
`--no-native-titlebar` removes the OS titlebar but not that chrome, and there is
no CLI flag to hide it. A dashboard window therefore looks like a browser tab.
Options when this becomes blocking: accept it, build a slim shell around the
`servo` crate, or patch servoshell. Do not fork Servo permanently.

## JS bridge

CoreFrame's page uses `window.pywebview.api` for three calls only: `focus_window`,
`minimize_window`, `set_window_mode`. `static/js/utils.js` defines the same object
over HTTP (`/api/window/focus`, `/api/window/minimize`, `/api/window/mode`) when
`window.pywebview` is absent (Servo). Extensions never see the engine: they use
`fetch`/WebSocket against the local host.

## One code, two engines

- Capability detection, never engine/UA sniffing (`@supports`, `typeof`).
- SVG: put paint in presentation attributes (`fill=`, `stroke=`, `stroke-dasharray=`)
  as well as in CSS; Servo 0.9.0 rasterizes inline SVG separately and drops
  CSS-only paint.
- Native controls (`<meter>`, `<input type=range>`, file/date inputs) keep the
  page's own box styling; pseudo-elements are a bonus.
- Always launch servoshell with `--enable-experimental-web-platform-features`.
- Visual QA per extension: screenshot both engines before declaring support.
