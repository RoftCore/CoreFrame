# cfview — CoreFrame's own Servo viewer

Minimal embedder of the [Servo](https://servo.org) engine for CoreFrame: a
winit window, one `servo::WebView`, mouse/keyboard input and nothing else. No
tabs, no URL bar, no egui, no servoshell. The goal is for CoreFrame to stop
depending on WebView2: the SPA stays HTML/CSS/JS, the Python core stays the
same, and this binary is the renderer.

## Provenance

`src/main.rs` started as a copy of Servo's official
[`winit_minimal`](https://github.com/servo/servo/blob/main/components/servo/examples/winit_minimal.rs)
example (MPL-2.0, same license as this crate), extended with a URL/title
argument. Input forwarding (mouse, keyboard, IME, clipboard, focus) is adapted
from `servoshell`'s `desktop/headed_window.rs` (MPL-2.0).

Servo is pinned to the published crate `servo = "=0.9.0"` (crates.io, Rust
1.88+, same revision d3c09dcb as the `servoshell` 0.9.0 zip CoreFrame already
pins).

## Spike results (2026-12-15, MSVC 14.37, Rust 1.93)

- Build: `cargo build --release`, 830 crates, ~25 min first time, ~111 MB exe
  (stripped). Rebuilds are seconds.
- Window appears in ~0.5 s; working set ~510 MB (private ~660 MB) with the real
  dashboard (21 extensions) loaded.
- Renders the CoreFrame dashboard (topbar, scene bar, extension cards) with no
  browser chrome using the default WGL context.
- The `surfman` warning about GPU selection is fixed by the `declare_surfman!()`
  macro at the crate root (to do).
- Build environment quirks on this machine:
  - `aws-lc-sys` needs NASM; or `AWS_LC_SYS_NO_ASM=1` + opt-level <= s.
  - Its CMake builder fails here ("No CMAKE_C_COMPILER" with the VS 17 2022
    generator); `AWS_LC_SYS_CMAKE_BUILDER=0` (cc builder) works from a
    `vcvars64` environment.
  - `mozjs_sys` ships a prebuilt SpiderMonkey made with a newer MSVC STL than
    the 14.37 toolset. `src/stl_shim.cpp` provides the handful of scalar
    `__std_*` / `_Thrd_sleep_for` helpers it references; drop the shim if the
    toolset is >= 14.40.
- Input forwarding is in: mouse click/move, wheel, keyboard, IME events and focus are forward to the WebView (src/keyutils.rs is servoshell's winit -> keyboard-types mapping, MPL-2.0). Verified on a test page: click on an input, type hola, button click, wheel scroll, and Ctrl+V pasting PEGA into the input.

## Build

```powershell
cd viewer
$env:AWS_LC_SYS_NO_ASM = '1'   # only needed if NASM is not installed
cargo build --release
```

Windows notes:
- `no-wgl` (ANGLE/mozangle) is what servoshell uses on Windows; the spike
  first tries the default WGL context. Switch the `servo` feature to `no-wgl`
  and ship `libEGL.dll` / `libGLESv2.dll` next to `cfview.exe` if the window
  cannot create a context.
- The build is heavy (Servo is a full engine); `target/` should not be
  committed and releases should take the binary from CI, not from a local
  build.

## Usage

```powershell
cfview.exe http://127.0.0.1:8420/ CoreFrame
```