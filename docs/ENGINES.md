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

### Known limitation (0.9.0): the browser chrome

`servoshell` draws its tab strip and URL bar as egui panels, and 0.9.0 only
skips them when the **document** is in fullscreen (`gui.rs`:
`if !headed_window.is_fullscreen_from_document()`). There is no CLI flag or
preference for "windowed, no chrome"; `--no-native-titlebar` only removes the
OS titlebar. `requestFullscreen()` needs a user gesture (verified: it fails on
load with "Fullscreen request failed").

What CoreFrame does about it: a **Win32 shell window** (`coreframe/host/servo_shell.py`).

- The host owns the real window (title, icon, taskbar, move/resize/minimize/
  maximize, windowed/frameless/fullscreen). `servoshell.exe` runs as a child
  process and its HWND is reparented as `WS_CHILD` and shifted up by the height
  of its chrome, so the tab strip and URL bar are clipped above the client area
  and the page fills the window. The page reports its viewport through
  `POST /api/window/metrics`; the chrome height is `clientHeight - innerHeight*dpr`,
  measured at runtime (58 px default for 0.9.0 at 100%).
- Focus: on activation (deferred 150 ms so Windows' own focus assignment settles
  first) the shell attaches its input queue to servoshell's thread and calls
  `SetFocus(child)`; the first real click inside the page gives the WebView
  focus, after which keys, IME, copy and paste reach it. `WH_MOUSE_LL` notices
  that click; deactivation resets the page-focus flag so keys are swallowed
  instead of disappearing into the hidden toolbar. On reactivation the shell
  posts a left click at the page's inert `focusPoint` (the topbar brand, sent
  with the viewport metrics) so the WebView regains focus without another user
  click and without touching real controls. `GET /api/window/metrics` returns
  the last report for diagnostics.
- Keyboard: `WH_KEYBOARD_LL` swallows every key until the page has been clicked
  (Tab/arrows can never land in the hidden egui toolbar), then blocks the
  shortcuts servoshell would intercept (`Ctrl+T/W/N/Q/L/D`, `Ctrl+1..9`,
  `Ctrl+PageUp/Down`, `Alt+Left/Right`). System keys (Win, Alt+Tab, Alt+F4,
  Alt+Space) always pass.
- `engine=servo` + `shell: true` in `/api/engine`; if servoshell or its window
  never appears, the launcher falls back to WebView2. Closing the shell
  terminates the child.
- `set_window_mode` in the page goes to `/api/window/mode` while `window.__cfShell`
  is set (from `/api/engine` `shell:true`), so F11 and the Settings > Window mode
  buttons drive the host window exactly as in WebView2. Only a page loaded in a
  standalone servoshell (no shell) falls back to the Fullscreen API trick: chrome
  hidden, fullscreen only.
- Resizing or restyling the servoshell window after entering fullscreen with
  Win32 does not keep the chrome hidden: the document leaves fullscreen and the
  chrome returns (tested 15/12/2026).

Long-term option A is upstream: a `--hide-chrome` / `--app` flag in servoshell
that skips the two panels while keeping the native titlebar. `docs/servo-upstream/`
has the proposed patch and its rationale. Until that exists, CoreFrame uses its
own Win32 shell (above) rather than embedding the `servo` crate; maintaining a
renderer on `servo` (see its `examples/winit_minimal.rs`) remains a separate
decision.

## CoreFrame viewer (cfview)

CoreFrame ships its own minimal Servo embedder, `cfview.exe` (`viewer/`, Rust,
`servo` 0.9.0 crate + winit + `WindowRenderingContext`): one window, one
WebView, no tabs, no URL bar, no egui. It is the path that removes the
WebView2 dependency; with `engine=servo` the launcher tries it first:

    cfview -> legacy servoshell shell (servo_shell.py) -> WebView2

- Default engine: with no `engine` saved, Windows defaults to `servo` (the host
  ships cfview; the ladder falls back if it is missing) and every other platform
  defaults to `webview2`. A saved `engine` in `coreframe.json` wins. The Engine
  menu labels `Servo (visor propio)`, `WebView2` and `(default)`.
- `coreframe/host/servo_view.py` finds `cfview.exe` (COREFRAME_VIEWER_PATH,
  next to the host / _MEIPASS, `viewer/target/release` in a source checkout),
  spawns it with the dashboard URL and controls its top-level window (focus,
  minimize, windowed/frameless/fullscreen, icon). With cfview and with the
  shell, `/api/engine` reports `shell: true`, so the page drives the window
  through `/api/window/mode` (F11 included) instead of the Fullscreen API.
- Closing the viewer window exits CoreFrame; `/api/quit` closes the viewer and
  then exits.
- Input: mouse (move/buttons), wheel, keyboard (servoshell's winit ->
  keyboard-types mapping in `viewer/src/keyutils.rs`), IME composition and
  focus, all forwarded through `WebView::notify_input_event`/`set_focused`.
- Packaging: Windows CI builds `viewer/` with Rust stable + NASM and the
  PyInstaller spec ships `cfview.exe` next to the host (inside the single-exe
  launcher's host.zip). Builds without the viewer fall back through the ladder.
- Build notes live in `viewer/README.md` (NASM; AWS_LC_SYS_CMAKE_BUILDER=0 on
  older VS toolsets; the stl_shim for the prebuilt SpiderMonkey).
- Lifecycle: the viewer (and servoshell in the legacy path) is started in a
  Windows job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so if CoreFrame
  dies or is killed the renderer closes too instead of leaving an orphan window.
  The page picks the OS cursor through `WebViewDelegate::notify_cursor_changed`.
- SVG paint: Servo drops CSS-only paint on inline SVG (class rules for fill /
  stroke), which turned feather icons and connector arrows black or invisible.
  `static/js/utils.js` stamps `fill` / `stroke` / `stroke-width` /
  `stroke-dasharray` from `getComputedStyle` onto every SVG shape after
  `feather.replace()`, on DOM mutations and on delayed passes; extensions should
  also put paint in presentation attributes on dynamic SVG (ideas_canvas does).
- Known limits: WGL context (no `no-wgl`/ANGLE yet); **contenteditable rich
  editors do not accept text yet** (Servo 0.9.0 still has
  `EditingContext::Document` as TODO — plain `<input>`/`<textarea>` and
  cross-origin iframes work, Lexical/ProseMirror editors such as the DSH web
  card do not: use Settings > Engine > WebView2 and restart when typing there
  matters); IME composition forwarding exists but has not been exercised with a
  real IME; accessibility (accesskit) is not wired to a screen reader.

## JS bridge
Window operations are engine-agnostic: the page calls `cfFocusWindow()`,
`cfMinimizeWindow()` and `cfSetWindowMode(mode)` (`static/js/utils.js`), which
POST to `/api/window/focus`, `/api/window/minimize`, `/api/window/mode`. The host
maps them to the native window: pywebview in WebView2/Linux mode, `ViewerWindow`
for cfview, the Win32 shell for servoshell. The page never calls an engine's JS
bridge; a pywebview-shaped `window.pywebview` shim backed by the same HTTP calls
stays defined for extension UIs that probe it. Extensions never see the engine:
they use `fetch`/WebSocket against the local host.

## One code, two engines

- Capability detection, never engine/UA sniffing (`@supports`, `typeof`).
- SVG: put paint in presentation attributes (`fill=`, `stroke=`, `stroke-dasharray=`)
  as well as in CSS; Servo 0.9.0 rasterizes inline SVG separately and drops
  CSS-only paint.
- Native controls (`<meter>`, `<input type=range>`, file/date inputs) keep the
  page's own box styling; pseudo-elements are a bonus.
- Always launch servoshell with `--enable-experimental-web-platform-features`.
- Visual QA per extension: screenshot both engines before declaring support.
