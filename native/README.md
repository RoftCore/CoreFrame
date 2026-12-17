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
`--scene`, `--screenshot`, `--simulate-drag`. The environment equivalents are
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

`coreframe/host/native_shell.py` looks for the binary in
`COREFRAME_NATIVE_PATH`, next to the host executable, in `_MEIPASS`, and in
`native/target/release` or `native/target/debug` of a source checkout. If it
is absent the launcher logs it and falls back to the web shell, so the current
startup path never breaks. The host hotkey listener is skipped in native mode
because `cf-native` registers its own hotkey.

The native binary is compiled by the `native-shell` CI job and uploaded as an
artifact; it is not bundled into `host.zip` until SentinelGD validates the Windows
build. From a source checkout the launcher finds it directly in
`native/target/release`.

## Verified state

- Windows: `cargo build --release` and `cargo test --release` (10/10) pass;
  `cf-native.exe` is 3.33 MB. A `--screenshot` run against a live Windows host
  (CoreFrame 1.2.31, WebView2, 35 extensions) connected, rendered the active
  scene and exited cleanly; the screenshot was inspected (topbar, cards, status
  pill, no tofu).
- Linux: the prototype was developed and exercised on Xvfb (see the package
  report); visual parity and interaction were measured there.
- Not yet verified: interactive Windows clicks/drags driven by a human, the
  Windows global hotkey, visual diff at 1600x1000 against the Windows web
  shell, and Linux CI build (added to the workflow with `continue-on-error`).
