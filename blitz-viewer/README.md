# cf-blitz — Blitz presentation shell

Experimental CoreFrame window rendered by [Blitz] with its Boa JavaScript
runtime. The Python host still serves the dashboard and runs extensions; this
binary only loads `http://127.0.0.1:<port>/` and owns the native window.

    cargo build --release

The pinned Blitz revision is in `Cargo.toml`. The binary is `target/release/cf-blitz.exe`
on Windows (or `target/release/cf-blitz` elsewhere).

## Discovery and launch

`coreframe/host/blitz_view.py` looks for `cf-blitz.exe` in:

1. `COREFRAME_BLITZ_PATH`
2. next to the host executable (including `_internal`)
3. `blitz-viewer/` in a source checkout; `blitz-viewer/target/release` for local builds
4. `DATA_DIR/blitz/`

`run_coreframe.pyw` launches it as a child process and controls the native window
through `coreframe/host/servo_view.py` (focus, minimize, window modes). A missing
binary falls back to WebView2. It is not bundled with CoreFrame and is not the
default engine.

## Compatibility layer

`static/js/blitz-early.js` activates on the Blitz user agent before the rest of
the SPA. It provides:

- the `/api/blitz/call` fetch bridge (instead of the limited native fetch);
- a socket.io replacement that polls `/api/blitz/realtime`;
- `localStorage`/`sessionStorage`, `AbortController`, `XMLHttpRequest`;
- `DOMParser`, `Image`, `matchMedia`, navigator fields, and a no-op 2D canvas
  context;
- `IntersectionObserver`/`ResizeObserver`/`MutationObserver` polling fallbacks;
- dynamic `<script>` evaluation, synthetic DOM/window events, and a
  `location.reload()` that relaunches the viewer;
- native file input plus synthetic `File`/`FileReader`/`URL.createObjectURL`.

`static/js/blitz-socket.js` provides the polling socket. Dynamic extension
scripts are fetched by `static/js/app/03-assets.js` and evaluated in the page.

Known gaps: real WebSockets, canvas drawing and in-page navigation. The SPA and
extensions should not assume a Chromium feature without a fallback.

[Blitz]: https://github.com/DioxusLabs/blitz
