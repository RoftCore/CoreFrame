# CoreFrame native shell (`cf-native`)

Optional Rust/egui presentation layer for CoreFrame. It replaces only the
window: the Python host keeps serving extensions over the same HTTP/JSON-RPC
API on `127.0.0.1:8420`, and the native shell reads the dashboard from it.

The web shell remains the default. The native shell is opt-in until the
operator validates it on Windows.

## Build

```powershell
cd native
cargo build --release      # Windows + MSVC
```

```bash
cd native
cargo build --release      # Linux
cargo test --release
```

The release binary is roughly 3-5 MB; no web engine is embedded.

## Run

With a CoreFrame host already listening on port 8420:

```powershell
native\target\release\cf-native.exe
native\target\release\cf-native.exe --screenshot out.png --hotkey ctrl+k
```

Useful flags: `--host`, `--port`, `--hotkey`, `--palette`, `--view`,
`--toolmenu`, `--scene`, `--screenshot`, `--simulate-drag`. The environment equivalents are
`CF_NATIVE_HOST`, `CF_NATIVE_PORT`, `CF_NATIVE_HOTKEY`; offline layouts go to
`CF_NATIVE_STATE` (default `%APPDATA%` on Windows, XDG data dir on Linux) and
never to the host's `widget_state.json`.

## Opt-in through the launcher

`run_coreframe.pyw` supports:

- `--native-shell` — start the Python host without a web window and spawn
  `cf-native` as the presentation layer.
- `coreframe.json` `"shell": "native"` — same, persisted.
- `COREFRAME_SHELL=native` — same, per process.
- `--web-shell` — force the web shell and override the above.
- **Settings > Engine → Native shell (cf-native)** in the web shell — the GUI
  equivalent of `"shell": "native"`; it is selectable only when the binary exists.

`coreframe/host/native_shell.py` looks for the binary in
`COREFRAME_NATIVE_PATH`, next to the host executable, in `_MEIPASS`, and in
`native/target/release` or `native/target/debug` of a source checkout. If it
is absent the launcher logs it and falls back to the web shell, so the current
startup path never breaks. The host hotkey listener is skipped in native mode
because `cf-native` registers its own hotkey.

The native binary is compiled by the `native-shell` CI job and uploaded as an
artifact; it is not bundled into `host.zip` until RoftCore validates the Windows
build. From a source checkout the launcher finds it directly in
`native/target/release`.

## Verified state

- cf-native 0.3.0 (2026-12-17, Linux/Xvfb against a real host in an isolated
  data dir with synthetic `demo_generic`/`system_monitor`/`process_manager`
  plus the bundled `fortune_cookie`): `cargo test` 17/17, release build,
  `cargo check --target x86_64-pc-windows-gnu`, and real X11 (XTEST)
  right-clicks at 1600x1000 — scene menu (Change icon picker with all 287
  Feather icons persisted via the scenes API, Size editor, Delete scene with
  confirmation), card menu (extension `menu_items` with result panel, Hide
  widget, Edit width/height, Refresh, Marketplace, Settings), empty menu
  (Show hidden widgets, New scene), generic card with every widget type
  (text/badge/list/chart/terminal/button/input/progress/dropdown/form) and a
  functional button, varied scene icons (home/bar-chart-2/git-branch/
  uploaded image/database/emoji fallback), live system/process data.
  Compared side by side with the web shell at 1600x1000.
- Windows: earlier `cargo build --release`/`cargo test --release` passed and
  a `--screenshot` run against a live Windows host rendered the active scene.
  The 0.3.0 changes compile for `x86_64-pc-windows-gnu` (check only).
- Not yet verified: 0.3.0 running on Windows — no console window beside the
  dashboard, window/taskbar icon, right-click menus and picker, Win32
  system/process sampling with and without the real marketplace extensions,
  the global hotkey, and human drags. The native shell stays opt-in until
  that pass is done.

## Toolmenus (0.4.0)

The topbar tools open toolmenus over the dashboard, like the web shell;
there is no full-screen Settings/Marketplace view, so opening Settings
never loses the active scene:

- **Settings (gear)** dropdown: Scene settings, Extensions, Window
  settings, Engine, Start on boot, Restart server, version footer.
  Window/Engine/Autostart are submenus with Back; Engine and Autostart
  read and write the real host APIs (`/api/engine`, `/api/autostart`).
- **Scene settings** panel: every scene with Open/Label/Icon/Size/Del
  and New scene. **Extensions** panel: search, count, permission level,
  Enable/Disable, Revoke and Delete with confirmation.
- **Install (+)** menu: From file (.zip path, multipart
  `/api/install_extension`), Marketplace (search + install with
  confirmation), External Providers (add/remove, provider marketplace).
- **Package** panel: package any installed extension; the zip lands in
  the user's Downloads folder.
- **Reload** is Restart server (`POST /api/restart`) with reconnect,
  like the web shell; **minimize** really minimizes the window.
- Every list panel scrolls (wheel + draggable scrollbar): scenes,
  extensions, marketplace, providers, package, hidden widgets, action
  results and long context menus.
- Custom-JS cards whose placeholder widget has no action (for example
  Spotify/Meshy downloaders) show description, status and their menu
  actions instead of a permanent `--`; empty list values say
  `(no items yet)` instead of painting a blank card.
- Z-order follows the web CSS: overlayable cards (z 5) under normal
  cards (11), overlayable above in edit mode (50), the dragged card on
  top (9999), topbar above cards, toolmenus/context menus above all.
- Dragging exists only in edit mode (right-click a widget > Edit
  widget; EDIT bar with Exit, Escape exits, scene switch exits).
  Outside edit mode cards cannot be dragged by their header.
- Right-click resolves once against the topmost card in z-order, so a
  card always gets its own menu (the empty-area menu only on empty
  dashboard).
