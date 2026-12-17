# Linux: what works, how it is packaged, how to test it

CoreFrame on Linux is the same host as on Windows: Flask + a WebKit2GTK window via
pywebview. The Windows-only pieces (WinForms patching, renderer parking through
WebView2, the tray, DWM/aero effects) are skipped, and everything else — dashboard,
scenes, marketplace, extension processes, permissions — behaves the same.

## Installing

**Debian / Ubuntu:** `sudo apt install ./CoreFrame-Linux.deb`

The package installs:

| Path | What |
| --- | --- |
| `/opt/coreframe/CoreFrame` | the binary (PyInstaller onefile) |
| `/usr/bin/coreframe` | symlink, so `coreframe` works from any terminal |
| `/usr/share/applications/coreframe.desktop` | menu entry |
| `/usr/share/icons/hicolor/256x256/apps/coreframe.png` | icon |
Depends: `libgirepository-1.0-1`, `libglib2.0-0 (>= 2.72)`, `libgtk-3-0`,
`gir1.2-webkit2-4.1 | gir1.2-webkit2-4.0`.

**PyGObject travels inside the binary; the toolkit does not.** `_gi` is bundled
(built for Python 3.12 on ubuntu:24.04), so the system Python is irrelevant, while
GLib, GTK, WebKit and gdk-pixbuf come from the distribution. Getting here took four
broken packages, and the pattern is always the same: whatever the binary links
against has to exist on the oldest machine you claim to support, not on the
builder. The build therefore runs inside `ubuntu:24.04` (`tools/linux_build.sh`)
and every package is booted in `debian:13` before release
(`tools/linux_smoke.sh`). Supported: Ubuntu 24.04+ and Debian 13; 22.04 is not
(its GLib is older than the bundled binding).

The boot logs `gi: <path>` so support can see which copy answered.

**Other distributions:** install the WebKit2GTK runtime and typelibs (Fedora
`webkit2gtk4.1`, Arch `webkit2gtk-4.1`) and run the bare `CoreFrame-Linux` binary:
it is the same one the `.deb` installs, without the menu entry.

**Uninstalling:** `sudo apt remove coreframe`. Your data (`~/.local/share/CoreFrame/`)
is not touched.

## What works, what does not

| Feature | Linux |
| --- | --- |
| Dashboard, scenes, layouts, scene restore | ✅ |
| Marketplace install / update / rollback | ✅ |
| Extension processes, isolation, permission levels, consent modal | ✅ |
| Autostart | ✅ writes `~/.config/autostart/coreframe.desktop` |
| `--minimized` / tray | ❌ no tray on GTK: it behaves like a normal start |
| Window modes (frameless / fullscreen) | ⚠️ fullscreen works, frameless is Windows-only |
| Renderer sleep while minimized | ❌ WebView2-only feature, not implemented on GTK |
| Windows-only extensions (`razer_mouse`, `win_tweaker`, `windows_autoruns`, `overlay_windows`, PTY in `console`) | ❌ marked `platforms: [windows]` |

## Global hotkey (Alt+Space palette)

The host registers a global hotkey that brings the window to the front and
opens the command palette, even when CoreFrame is hidden or unfocused.
Settings live in `coreframe.json` in the data dir, under `hotkey`
(`{"enabled": true, "combo": "alt+space"}` by default; `ctrl+space`,
`alt+grave` and `ctrl+alt+space` also work, as does any
ctrl/alt/shift/win + key combo), and `GET|PUT /api/settings/hotkey` reads
and writes them and reports the live state (`registered`, `state`,
`fallback_instructions`). Setting `enabled` to `false` turns it off.
Alt+Space is the window menu on Windows and some Linux desktops, so
registering it steals it from every other app — that is why it is
configurable and can be disabled.

- **Windows:** `RegisterHotKey` (with `MOD_NOREPEAT`) on its own message
  thread. If another app already owns the combo, registration fails and the
  settings endpoint reports `state: "failed"` instead of stealing it. The
  hotkey does not fire while an elevated (UAC) window has focus; that is
  normal Windows behaviour.
- **Linux X11:** `XGrabKey` on the root window via libX11, including the
  CapsLock/NumLock modifier variants. A combo already grabbed by the
  desktop reports `state: "failed"` the same way.
- **Linux Wayland:** a normal client cannot register global hotkeys, and
  the GlobalShortcuts portal is not available everywhere, so the state is
  `fallback`: bind a custom shortcut in your compositor to run
  `coreframe --palette` (GNOME: Settings → Keyboard → Custom Shortcuts;
  KDE: System Settings → Shortcuts → Custom Shortcuts;
  sway: `bindsym Mod1+space exec coreframe --palette`;
  Hyprland: `bind = ALT, space, exec, coreframe --palette`).

`coreframe --palette` works on every platform: with an instance already
running it POSTs `/api/window/palette` and exits; as the first instance it
boots normally and leaves the palette action pending for the page to collect
from `GET /api/window/pending-action`. The palette route wakes the host
window, emits the SocketIO event `host_hotkey` with `{action: "palette"}`,
and stores that pending action in case the renderer was suspended. None of
these routes is an auth exception: like `/api/window/focus`, callers fetch
the local token from `/api/token` and send it as `X-CoreFrame-Token`.

## Testing a build in a virtual machine

The CI already does this on every push, inside the floor distro: `tools/linux_smoke.sh`
installs the `.deb` in a `debian:13` container, boots `/usr/bin/coreframe` under Xvfb and
fails unless `/api/health` answers, the window fires `loaded` and `gi` comes from the bundle.
A VM adds what a headless container cannot see: a real compositor, a real GTK theme, a real
user session.

1. **Fresh Debian 13 or Ubuntu 24.04 desktop.**
2. Copy `CoreFrame-Linux.deb` in and install it: `sudo apt install ./CoreFrame-Linux.deb`.
3. **Menu entry:** the app appears as *CoreFrame* with its icon; launch it from there once.
4. **First run without extensions:** the dashboard shows the empty panel with *Open
   marketplace*. Install one extension (Fortune Cookie is harmless), press **Show**, and
   confirm the card appears and the panel disappears.
5. **Permissions:** install `process_manager` and check the consent modal appears before it
   loads.
6. **Log:** `~/.local/share/CoreFrame/coreframe.log` starts with
   `gi: /tmp/_MEI.../gi/__init__.py`, then `gdk-pixbuf:`, `glib.idle_add:` and
   `loaded event fired`.
7. **Autostart:** enable it in Settings and check
   `~/.config/autostart/coreframe.desktop` exists with `--autostart`.
8. **Close and reopen:** the scene you left opens again.
9. **Uninstall:** `sudo apt remove coreframe`; the menu entry goes, your data stays.

## Troubleshooting

**The window opens but the page looks empty, or elements only appear when you hover
over them.** WebKitGTK paints through the GPU, and inside a virtual machine with 3D
acceleration disabled it only repaints the damaged regions: the clock tick shows up,
the rest of the dashboard stays blank until something forces a redraw. It is not the
app — opening the same URL in Firefox renders it correctly (verified in the Debian 13
VM, 2026-12-13).

- **VirtualBox:** Settings → Display → **Enable 3D Acceleration** (controller
  `VMSVGA`, 128 MB of video memory), then power off and start again. Verified fix.
- **VMware:** enable "Accelerate 3D graphics".
- **No 3D available** (headless CI, remote desktop): launch with
  `WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_COMPOSITING_MODE=1 coreframe`.
  This was not enough in the VM above, but it is the documented workaround for older
  drivers and it does not hurt.