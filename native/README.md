# CoreFrame native shell (`cf-native`)

Optional Rust/egui presentation layer for CoreFrame. It replaces only the
window: the Python host keeps serving extensions over the same HTTP/JSON-RPC
API on `127.0.0.1:8420`, and the native shell reads the dashboard from it.

It is a pure egui shell with **no web engine** on every OS: it paints
declarative `extension.json` widgets and the metadata fallback for custom-JS
extensions itself; it must never embed WebView2 or another browser engine.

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

QA hooks inject pointer events through egui's own event queue, so hit-testing
and widget handlers run exactly like with a real mouse:

- `--click x,y` (repeatable): synthetic click at a client point. A click can be
  gated on a widget being painted: `--click x,y@ext:id`.
  Coordinates are egui points, not screenshot pixels: divide a screenshot
  pixel by `pixels_per_point` (e.g. 1.5 on a 150% display). `CF_DEBUG_CELLS=1`
  prints `screen`, `ppp` and `available` at frame 30.
- `--drag x1,y1,x2,y2` (repeatable): press, move in steps, release.
  `--drag-when ext:id` holds the drag until that widget has painted its
  interactive content (useful for canvases that only appear once data loads).
- `--wait-widget ext:id` holds `--screenshot` until that widget has painted.
- `--wheel x,y,dy` (repeatable): synthetic wheel event at a client point.
- `--type text`: typed text into the focused field (after the clicks
  before it in the argument order).
- Steps run in the order given: `--click`, `--drag`, `--wheel` and `--type`
  can be interleaved.
- `--dialog ext:id`, `--float ext`, `--escalate ext:action`, `--toolmenu`
  (`--toolmenu hidden` opens the Hidden Widgets panel directly).
- Debug env vars: `CF_DEBUG_RECTS=1` prints laid-out leaf rects (and editor
  views), `CF_DEBUG_CELLS=1` prints image-grid cells plus injected click/drag
  events and the viewport scale, `CF_DEBUG_EDIT=1` traces the image editor.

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
- Card parity pass (2026-12-18): every installed extension rendered against
  the live host in audit scenes and the real scenes (23/23 `cargo test`);
  stale slots from missing/disabled/widgetless extensions are skipped like
  the web shell, overflow rows reserve room for `+N more`, badge objects
  without text summarize their data, and empty custom-JS placeholders use
  the metadata fallback card.
- Native architecture (2026-12-19): `cf-native` contains **no
  extension ids, names, or per-extension renderers**. `cards.rs`,
  `sysinfo.rs` and the bundled-extension mock/specialized cards were
  removed. Every card goes through `card_generic`, driven only by the
  manifest's declarative `widgets` and `menu_items` from
  `/api/extensions`: a new extension that declares its widgets renders
  automatically without touching or rebuilding the engine. Custom-JS
  placeholders without a fetchable action show description, status,
  category/author and menu actions (never a bare `--`); engine-side
  capabilities are generic (action worker, Font loading for Segoe UI +
  Cascadia Code to match the web CSS stack, host image cache,
  `/api/`+`/ext-static/`+`/ext-data/` image fetch, 45 s action timeout,
  `backdate()` clock clamp, empty offline default scene).
  Canonical placeholder widgets and the metadata fallback stay generic.
  Generic declarative layout schema (2026-12-19): `widgets[]` may be a
  nested tree (`children: [...]`) of containers `column`, `row`, `grid`,
  `div`, `box`, `container`, `center`, `section`, `card`, `tabs`,
  `details`/`collapsible` (plus `stack`/`scroll` aliases). A CSS-like
  `style`/`props` object supports `padding`/`padding_x`/`padding_y`, `gap`,
  `width`, `height`, `tile_height`, `grow`, `columns`, `rows`, `bg`,
  `border`, `border_width`, `radius`, `color`, `font_size`, `bold`, `mono`,
  `align`/`align_items`, `align_self`, `text_align`, `justify`
  (`start|center|end|space-between|space-around|space-evenly`),
  `direction`/`display` (for `div`) and `position: absolute` with
  `left`/`top`/`right`/`bottom`; a column with `scroll: true` keeps its
  children's natural heights and scrolls them with the wheel. Leaves: `heading`/`title`,
  `paragraph`/`subtitle`/`muted`/`caption`, `icon`, `image`, `divider`,
  `spacer`, `button`, `icon_button`/`iconbutton`, `input`, `textarea`,
  `select` (with declarative `options`), `checkbox`, `toggle`/`switch`,
  `slider`/`range`, `dropdown`, `badge` plus `status`/`alert`/`notice`
  aliases, `progress`, `list`/`table`/`kv`/`timeline`/`history`,
  `tiles`/`cards` (data-bound grid from an array or a `data_key` field)
  and `chips`/`tags`, alongside legacy `text`/`chart`/`terminal`/`form`.
  `tiles` also takes `sort_by` (order rows by a field, numeric when both
  parse), reads a `from_slot` value (with `value_path`) when it has no
  action, `array_editor` (editable JSON array: per-item `type` selector
  with per-type fields from the manifest `types` schema, add / remove /
  reorder, serialized into the widget's `inputs` entry so a button's
  `input_map` + `json_inputs` saves it; a `keys` field with `choices_from`
  opens a grouped multi-select popup, and a field of kind `array` gets a
  nested step editor using the same schema), and `image_grid` / `bars` /
  `dot` / `media_list` / `image_editor` / `terminal_live` / `qr` /
  `file_list` / `status_text`.
  `repeat` renders its `children` once per item of an action value
  (`action` + `data_key`, `item_id`, `max_items`); each item gets an isolated
  state scope (ids and `$state:` keys suffixed `@item`) and a `$item:` context
  for `visible_when` and `value_path`, so per-item expanded state no longer
  shares one engine-wide key.
  Data-bound widgets fetch `action`; focused controls post their
  `input_name`; styled buttons run their action; tabs/details keep
  per-widget UI state in local UI state; images load through the generic
  host image path. `value_path` may start with `$response.` to read
  metadata returned next to `value` (e.g. process_manager's `system`
  stats); `sort_by_input` orders rows by a field named in a state input
  (`-field` descending) and `state_cycle` on a button cycles a state value
  (sortable headers); a tile click can also `open_dialog` after storing its
  item in a `slot`. `value_path` ops include `basename` (file name of a
  path/URL) plus the numeric `div:`, `mul:` and `round:`. A button's
  `fill_input` writes its action result into a field input, and
  `fill_value_path` picks one field of that result (e.g. the `content` of an
  opened document). `qr` draws either an SVG string or a matrix (rows of
  0/1). Layout-tree manifests (`is_layout_widget`) and
  declarative leaves are never mistaken for custom-JS placeholders.
  No extension ids are read anywhere.

  Native-only manifest metadata: a `{"type": "__native_meta"}` item in
  `widgets[]` carries `hide_header`, `dialogs` and native-only layout.
  `native_widgets` replaces the shared tree for the native shell;
  `native_insert_after: {"<widget id>": [ ... ]}` splices extra widgets
  right after a named node of the shared tree, for a small native extra
  without duplicating the whole layout (the web shell never sees either).

  CSS-parity additions (2026-12-19, second pass):
  - Card chrome matches `.widget`: the header is just the extension name
    (mono 9px uppercase, letter-spacing 1.5, `--text-muted`), no
    icon/version; manifest top-level `hide_header: true` removes the header
    line (custom full-card layouts start at the card padding box).
  - Layout: `flex` shorthand (`1`, `1 1 0%`, `1 1 auto`, `none`), `shrink`,
    `flex_basis`, `flex-wrap`/`wrap`, `min/max_width`/`min/max_height`,
    column `justify-content` (vertical centering/distribution), intrinsic
    widths for non-growing row items (`flex: 0 1 auto`), non-stretch row
    cross-axis heights, gradient `background`/`bg` approximated by the
    first stop.
  - New leaves: `field`/`text_entry` (bare input sharing `from_input` /
    `inputs` payloads, Enter submits), `icon_button`, `bar`/`gauge`
    (`value_path`, `track`, `fill`), `count` (`$count` with plural `s`
    handling), `status_text` (progress/job status message), plus `input`
    with optional `button_icon` and web-style inline sizing.
  - Bindings: `value_path` (`snapshot.battery_percent`,
    `snapshot.brightness|div:2.55,round:0`, `$count`), `format` templates
    (`"{}%"`, `"{} DPI"`, `"Done! {total} tracks downloaded."`),
    `visible_when` / `hide_when` (action fields or `$state:key` local
    state; hidden nodes take no space), `method: "POST"`, `from_input`,
    `inputs: {field: widget_id}`, `toggle_state`, `show_result`, and
    per-item `tiles` actions (`item_action`/`item_field`,
    `delete_action`/`delete_field`).
  - `tiles`/`cards` style keys: `item_layout` (`card`/`row`),
    `tile_min_width` (auto-fill columns), `tile_height`, `tile_bg`,
    `tile_border`, `tile_radius`, `tile_padding`, `tile_gap`,
    `tile_align`, `cover_height`/`cover_box`/`cover_bg`/`cover_radius`,
    `tile_icon`/`tile_icon_size`/`tile_icon_color`,
    `title_field`/`title_template`, `subtitle_field`/`subtitle_template`
    (`{field}`, `{field:date}`, `{field:previewN}`),
    `tile_*_size/color/align`, `hide_empty`.
  - The six adapted manifests (`spotify_downloader`, `meshy_downloader`,
    `razer_mouse`, `ideas_canvas`, `notes`, `spotzero`) reproduce the web
    custom-JS card layout with this schema.
  - Native third pass (2026-12-19): manifest `dialogs` (or a
    `__native_meta` widget entry for older hosts) render extension
    settings/toolmenus (`open_dialog`, `close_dialog`, fields/choices/
    checkboxes/browse `fill_input`); the engine does not add window
    controls to every card - an extension opts in by declaring its own
    control with `window_action: "toggle"` (e.g. SpotZero's maximize
    button), which opens a draggable/resizable large floating card
    (`--float <ext>` is QA only, Escape closes); `media_list` + `slot` result
    forwarding and `play_action` drive native audio (`audio.rs`: rodio/
    cpal playback, ffmpeg decode for mp3/webm/opus/remote URLs, play/pause,
    next/prev, seek, mute, auto-advance, `audio_time` and interactive seek
    bar); `media_list` also takes `row_action` (secondary per-row action
    sent the track object, e.g. `download_now`), `row_action_icon` and
    `row_action_hide_field` (hide it while that field is truthy, e.g.
    `downloaded`); a button with `audio_action: play_slot` /
    `play_slot_shuffle` queues the whole slot list through `play_action`
    (shuffle = Fisher-Yates); a `bar` with `audio_action: volume` is an
    interactive volume slider like the seek bar; resize edge detection now
    uses the press origin so left/bottom edges resize like top/right. `cargo test --release` 27 passed + 2
  - Manifest `dialogs`/meta, floating windows, audio (third pass)
    documented above; extended manifest-only cards (2026-12-19, fourth
    pass): `image_grid` (data-URL/action maps such as MSD LCD thumbnails,
    with inline `data:image/...;base64` decoding), `dot` boolean
    indicator, `data_key: "$active.<path>"` selector for
    `profiles_state`-shaped payloads, `tiles` `slot_from_item` (local
    track lists), `filter_input`, `row_inline`, template modes `{f:len}`
    and `{f:shortdate}`, and data-aware tile height allocation so every
    row fits. Adapted `msd_deck`, `crypto_vault`, `dirsync`, `console`,
    `system_monitor`, `abyss_npc_editor`, and SpotZero local playlists
    from `profiles_state`. `cargo test --release` 27 passed + 2 ignored
    manual audio smoke tests; live Windows run with 36 extensions.
  - Manifest coverage pass (2026-12-19, fifth pass): all installed
    extensions now ship a native layout. New generic engine pieces:
    `tiles.item_payload` (per-item action body templates keeping JSON
    types, `{field:not}`), `tiles.delete_payload` (delete-action body
    templates for string items), `query_inputs` (POST search action when a
    sibling field/choice changes, e.g. instant search), `from_slot` /
    `slot_payload` / `from_action` (chain results: Inbox preview → apply,
    update-all), mapping-object `data_key` (`[{key, value}]` rows),
    `item_image`/`image_prefix`/`hide_tile_text`/`empty_text`/
    `empty_slot_text` tiles options, `bars`/`bar_list` ranked bars,
    `image_grid` clickable cells (`item_action` + `item_payload` over
    `{index, key, image}`, e.g. MSD keys running `test_key`), a native
    MSD deck panel dialog (keys, brightness, profiles, sleep/wake/
    reconnect), and a sixth pass adding the missing web primitives:
    file drops on a widget run `file_action` with `{name, data_url,
    path}` (base64 encoded, MIME from the name) or store the path in
    `file_field`; `image` sources accept `data:` URLs; `terminal_live`
    renders PTY output (ANSI stripped) with an input that sends
    `{data}` to `write_action`, polling with POST when the action
    requires a body. Adapted GLB/Metadata drop→convert→save, Image
    Gallery upload by drop, and the Console/DSH terminals. Destructive
    tile actions can set `confirm_text` to ask first (engine-rendered
    Cancelar / Sí, ejecutar window): Process Manager's per-row kill uses
    it. `cargo test --release` 31 passed + 2 ignored.
  - Console/DSH PTY parity (seventh pass): the terminal widget replays PTY
    output into a minimal VT screen grid (cursor addressing, erase, CR/LF),
    so shells and line tools render as the shell painted them (not an
    ANSI-stripped jumble); window list rows select/close PTY sessions
    (`pty_select`/`pty_close`), `+ Ventana` creates one (`pty_new`) and a
    `Tamaño` section applies `pty_resize` (cols/rows). `cargo test
    --release` 32 passed + 2 ignored.
  - Captura Exprés (eighth pass): `image_editor` leaf (annotate a host or
    data-URL image with rectangle/pen strokes, undo, export the composited
    PNG as a `data_url` to an action, optionally into a slot) plus
    slot-driven `image` and text leaves. Chain: capture -> preview ->
    annotate -> export (`save_capture`) -> OCR of the annotated result.
    `cargo test --release` 33 passed + 2 ignored.
  - Native file picker (ninth pass): `file_list` leaf browses the local
    filesystem inside a dialog (`path_input` field navigates, clicking a
    file fills `fill_input` and leaves `{name, data_url, path}` in `slot`),
    wired into GLB, Metadata Stripper and Image Gallery next to the
    existing drag & drop. `cargo test --release` 33 passed + 2 ignored.
    `format: bytes|duration|bool`, template modes
    `bool|pretty|bytes|duration|not`, nested `inputs` paths
    (`trigger.type` builds JSON objects), fetched-width row text via
    `natural_node_width`, and a 4-worker action pool with per-extension
    locks so slow scans do not block other cards. Click actions wake their
    extension first; audio ffmpeg decode uses `CREATE_NO_WINDOW` on
    Windows. Follow-up fix (2026-12-19): widget-level action/delete keys
    nested in `style` by the manifest generator were hoisted out (11
    cards), string-item deletes use `delete_payload` (`url`/`path`), and
    Windows Shaper exposes real profile ids. Native-only limits:
    web drag/drop flows (GLB, Metadata, Image Gallery upload), xterm.js
    (DSH) and canvas annotations keep those parts in the web shell;
    dialogs/settings/summaries/actions are native. `cargo test --release`
    28 passed + 2 ignored manual audio smoke tests; 39 extensions (37
    enabled; `dshtui` disabled by operator, `node_example` host loadError
    because the host does not run node extensions).

## Context menu and edit mode parity

The native shell mirrors the web shell's widget menus instead of showing
engine-specific extras:

- Widget right-click: header with name/version/permission level, **Hide
  widget**, **Edit widget**, optional **Change Style**, **Keep active**
  (GET/POST `/api/extensions/<id>/active`), separator, **Show hidden
  widgets...** only when hidden cards exist. Extension `menu_items`,
  Refresh, edit width/height, Install and Settings are not mixed into
  the widget menu (they live in the topbar/toolmenus).
- Empty area: **Show hidden widgets...** when hidden cards exist,
  otherwise **Install extension...**.
- **Edit widget** / **Edit mode** is unified move+resize like the web:
  cyan grid overlay, 12px edge zone resizes from any side/corner,
  interior drags to move, collision-checked live geometry, cursor and
  edge-hover outline, red **Exit** button in the `EDIT — Drag to move,
  edges to resize` bar, Escape/scene switch exits.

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
- Dragging and edge resizing exist only in edit mode (right-click a
  widget > Edit widget; EDIT bar with red Exit, Escape exits, scene
  switch exits). Outside edit mode cards cannot be dragged by their
  header. Right-click menus match the web shell (Hide/Edit/Keep
  active/Show hidden; no extra engine-only items).
- Right-click resolves once against the topmost card in z-order, so a
  card always gets its own menu (the empty-area menu only on empty
  dashboard).
