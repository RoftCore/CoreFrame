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
Depends: `libgirepository-2.0-0 | libgirepository-1.0-1`, `libglib2.0-0 (>= 2.74)`,
`libgtk-3-0`, `gir1.2-webkit2-4.1 | gir1.2-webkit2-4.0`.

**PyGObject travels inside the binary.** v1.2.5 got this wrong and it is worth writing
down: that package depended on the distro's `python3-gi` while the binary embedded a
Python 3.14 interpreter, so `_gi` (built for 3.12 on Ubuntu 24.04, 3.13 on Debian 13)
could never load and the app died on start everywhere but the build machine. Bundling
`gi` removes the dependency on the system Python entirely: the typelibs (interpreter
independent) still come from the distribution, and the boot logs `gi: <path>` so support
can see whether the bundled copy answered.

**Other distributions:** install the WebKit2GTK runtime and typelibs (Fedora
`webkit2gtk4.1`, Arch `webkit2gtk-4.1`) and run the bare `CoreFrame-Linux` binary.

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
| `razer_mouse`, `win_tweaker`, `windows_autoruns`, `overlay_windows`, PTY in `console` | ❌ Windows-only extensions (they are marked `platforms: [windows]`) |

## Testing a build in a virtual machine

What the CI job (`linux-smoke` in `.github/workflows/build.yml`) already proves on
every push: the binary starts under Xvfb, `/api/health` answers, the window fires
`loaded`, and the `.deb` layout installs and runs. What a VM adds is the part a
headless runner cannot see: a real compositor, a real GTK theme, a real user session.

1. **Fresh Ubuntu 24.04 VM** (Desktop, 2 GB RAM is enough).
2. Copy `CoreFrame-Linux.deb` in (shared folder, `scp`, or drag and drop) and install:
   `sudo apt install ./CoreFrame-Linux.deb`
3. **Menu entry:** the app appears as *CoreFrame* under Utilities/System, with its icon.
   Launch it from there, not only from the terminal — that is what a normal user does.
4. **First run without extensions:** the dashboard shows the empty panel with
   *Open marketplace*. Click it, install one extension (Fortune Cookie is harmless),
   press **Show**, and confirm the card appears and the panel disappears.
5. **Permissions:** install something level 3+ (`process_manager`) and check that the
   consent modal appears before it loads.
6. **Log:** `~/.local/share/CoreFrame/coreframe.log` gets `[boot]` lines and the log
   rotates to `coreframe.log.1` past 8 MB instead of freezing.
7. **Autostart:** Settings → enable it, then check
   `~/.config/autostart/coreframe.desktop` exists and contains
   `Exec=<path> --autostart`.
8. **Close and reopen:** the scene you left opens again.
9. **Uninstall:** `sudo apt remove coreframe`; the menu entry and icon go, your data stays.

If something fails, the useful artifacts are the terminal output of `coreframe`, the
last 40 lines of `coreframe.log` and `crashdump.log` beside it.
