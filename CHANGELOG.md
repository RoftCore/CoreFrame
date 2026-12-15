# Changelog

## License

- **From `v1.1.0` onward CoreFrame is GPL-3.0-or-later.** Releases `v1.0.0` to
  `v1.0.2` were published under the MIT license and remain MIT; nothing is
  retracted from anyone who already had them. The change is recorded here so
  that no version is ambiguous about which terms apply.
- Why: MIT allowed a fork to close the code and ship it without ever naming the
  author. GPL keeps the 1.1 line and everything after it free, and section 5(a)
  forces a modified version to state that it was modified.

## v1.2.17 — Each extension can stay active, and CoreFrame parks everything on exit

**Release date:** 2026-12-15 — Windows, verified on the built host.

- **An inactive scene parks the whole extension tree, with no reopen cost.** Every runner is assigned to a Windows Job Object when the bridge starts; membership follows detached grandchildren even after their launcher exits. When an extension is ready and has no visible widget in the active scene, the whole job - runner, shell, opencode, Syncthing, the DSH server - is suspended with `NtSuspendProcess`; the working set is released after 15 s. Returning to the scene resumes the same processes.
- **Every extension can stay active across scenes.** Right-click its card for **Keep active**, or use `cfKeepActive(extId, ttlMs, reason)` / `cfReleaseActive(extId)`; the host API is `GET|POST|DELETE /api/extensions/<id>/active` (`{"ttl": seconds}` for a temporary lease or `{"pinned": true|false}`). A lease resumes the tree immediately and is runtime-only. This closes the renderer/scene gap: an extension that needs to finish off-scene work holds its own scene lease instead of forcing every extension to stay awake.
- **What stays responsive.** `/api/extensions/<id>/wake` (menu hooks), `/api/scenes/activate` and widget-state saves resume synchronously before the scene draws. While parked, extension actions and bridge calls return `{error, suspended}` instead of hanging; the health monitor re-stamps and skips the extension, and realtime pollers only run for the active scene. A runner is parked only after its ready handshake - the first full-tree build froze 14 of 21 runners during startup and was fixed with the `ready` gate.
- **Closing CoreFrame now parks survivors instead of resuming them.** `/api/quit`, the tray exit, closing the window and `webview.start` returning call `stop_extensions_and_park()`: thaw, stop the runners, then suspend and release the working set of surviving services (DSH, Syncthing) and save them as frozen for the next start. `atexit` no longer thaws them; `/api/restart` still thaws before reloading. Services started by a build before this feature need their pid seeded once or a restart of that service.
- **Measured on the built exe (2026-12-15, active scene with DSH):** all 21 extensions loaded, 18 inactive extensions / 23 pids parked, CPU delta **0.00 s over 2 s**, working set after trim **0-1.6 MB** per parked process; the active DSH server stayed live. New tests cover the policy, a real Windows suspend/resume round trip, detached-grandchild job capture, the active pin/TTL API and shutdown parking; full suite **54 passed, 1 skipped**.
- **Limits.** Windows only; processes outside the extension's job (including an already-running global `opencode serve --service`) are untouched. Console/PTY trees are stopped with their runner on exit and cannot be reattached to a new one; services that survive a runner (DSH, Syncthing) are the ones parked across a close. The renderer's `cfKeepAlive` leases are separate from the scene lease; a static opt-out remains `"scene_freeze": false`. A long off-scene task pauses with the scene unless the extension or the user pins it active.

## v1.2.13 — Window modes and start-on-boot, done properly on GTK

**Release date:** 2026-12-13 — verified in the Debian 13 VM with 3D on.

- **Frameless and fullscreen were `maximize()`**, so both filled the screen *with* the title bar and window borders. GTK now gets the real thing: `set_decorated(False)` + maximize for frameless, `fullscreen()` for fullscreen, and restore + decorations + 1280×800 for windowed. The saved mode is applied once the window exists, because GTK ignores the creation-time fullscreen flag.
- **Start on boot showed off after setting anything.** The Linux reader fed the whole `[Desktop Entry]` file to the path parser, which read `[Desktop` as the executable and answered `off` forever; the menu therefore never moved from OFF and looked unselectable. It now reads the `Exec=` line only. Round trip verified: `on` → `minimized` → `off`, and removing the mode deletes `~/.config/autostart/coreframe.desktop`.
- Five tests pin the parser down (`tests/test_autostart_linux.py`), including the "Exec that does not exist" case.

## v1.2.12 — The window existed and was never mapped

**Release date:** never released on its own — folded into v1.2.13. Found by driving a real Debian 13 desktop, not a container.

- **On Linux the window is created visible.** `webview.create_window(hidden=True)` plus the reveal (`window.show()` from a worker thread) left the GTK window unmapped: the app logged `loaded event fired` and `reveal: done`, the page connected, and `xwininfo` answered `Map State: IsUnMapped` — a black rectangle on the desktop. Windows keeps the hidden boot (no white flash); Linux shows one dark frame before the page paints and the window is really there.
- **The `GLib.idle_add` shim probes the signature instead of assuming it.** v1.2.10 called the new order `(priority, callback)` unconditionally; under the bundled PyGObject 3.48 (old order) that registers `0` as the callback and every `show_all` is swallowed. It now tries `(callback, ...)` first and falls back to `(priority, callback, ...)` only on TypeError.
- **The smoke looks at the X server, not only at the log.** `tools/linux_smoke.sh` starts its own Xvfb, takes the .deb path as an argument and fails unless `xwininfo` reports the window as `IsViewable`; a log line was not enough to catch either bug above.

## v1.2.11 — The idle_add shim learns both signatures

**Release date:** never released on its own — folded into v1.2.13.

## v1.2.10 — The Linux build gets a floor it can survive

**Release date:** never released on its own — folded into v1.2.13.

- **The build runs inside `ubuntu:24.04`** (`tools/linux_build.sh`) instead of the runner. v1.2.9's binary bundled a `_gi` linked against a libgirepository that Debian 13 does not have (`undefined symbol: gi_repository_dup_default`, added after GLib 2.84), so the package died everywhere but the build host — the same pattern as v1.2.5 (interpreter) and v1.2.8 (glibc 2.43). Building at the oldest supported target makes every symbol exist there and on everything newer.
- **The `.deb` depends on `libgirepository-1.0-1`, not the 2.0 line**: PyGObject 3.48 links the legacy library, and Debian 13 installs only what the package asks for. That was the last reason v1.2.9 failed after the symbol fix.
- **Every package is booted in `debian:13`** (`tools/linux_smoke.sh`) before it can be released: install, `coreframe` under Xvfb, `/api/health`, `loaded event fired`, `gi: …/_MEI…`. The release job depends on that smoke, which now runs in the target distro rather than on the builder.

## v1.2.8 — Bundle the binding, not the toolkit

**Release date:** 2026-12-12 — v1.2.6 and v1.2.7 kept the right idea (no dependence on the system Python) and the wrong scope (dragging GTK's toolkit along).

- **Only `gi` is bundled; GTK, WebKit and gdk-pixbuf stay the distribution's.** Collecting the `gi.repository.*` namespaces made PyInstaller bring `libgtk-3`, `libwebkit2gtk`, `libgdk_pixbuf` and a nearly empty pixbuf loader cache; inside a frozen tree GTK then cannot find a loader and aborts on its first icon. The namespaces are excluded from the bundle, `gi` loads the system typelibs at runtime exactly like a source run does, and the onefile drops from 118 MB to 35 MB.
- **gdk-pixbuf is pointed at the system loader cache** even though PyInstaller's runtime hook had already set a bundled one that contains almost nothing.
- **`GLib.idle_add` gets a compatibility shim.** pywebview 6.2 calls `idle_add(callback, *args)` (the signature PyGObject used for years); newer PyGObject (3.56 on GLib 2.88 distros) follows the C API and wants the priority first, so the old call raised `Must be number, not method` inside `on_load_finish`, which silently killed the JS bridge and the `loaded` event. Both shapes are accepted now; the boot logs when the shim is installed.

## v1.2.7 — The bundled PyGObject stops dragging GTK's theme with it

**Release date:** 2026-12-12 — v1.2.6 fixed the interpreter mismatch and broke the icons.

- **The bundle no longer ships GTK's Adwaita icon theme.** PyInstaller's stock `gi.repository.Gtk` hook sweeps GLib's share directory, so bundling `gi` dragged the whole theme along. That copy shadowed the system theme in GTK's search path, and a frozen app has no gdk-pixbuf loader configuration, so the first icon lookup ended in `gtkiconhelper.c: ensure_surface_for_gicon: assertion failed` and GTK bailed out before the window existed. A local `hooks/hook-gi.repository.Gtk.py` now collects the typelib only; icons, themes and translations come from the distribution, which is where the loaders live. The `.deb` recommends `adwaita-icon-theme` and `librsvg2-common` for a minimal install.
- **The launcher points gdk-pixbuf at the system loaders** (`GDK_PIXBUF_MODULE_FILE`) when the distribution's cache exists and the environment has not set one, so a themed icon can never abort the boot again.

## v1.2.6 — The Linux package that actually runs anywhere

**Release date:** 2026-12-12 — v1.2.5's `.deb` was broken on every distribution except the build machine, and this is the fix.

### Linux

- **PyGObject now travels inside the binary.** The v1.2.5 build excluded `gi` and loaded the distribution's copy at runtime, but the binary embedded a Python 3.14 interpreter while Debian 13 ships `python3-gi` for 3.13 and Ubuntu 24.04 for 3.12: `_gi` could never load, so the app died on start for everyone who installed the package as the README says. Bundling `gi` removes the dependency on the system Python entirely — `_gi.cpython-314-*.so` and `libgirepository-2.0` are in the archive, and the boot logs `gi: …/_MEI…/gi/__init__.py` so the copy that answered is never a guess again. The `.deb` drops `python3-gi`/`python3-gi-cairo` and keeps only the interpreter-independent pieces: the WebKit2GTK typelibs, `libgirepository`, `libglib2.0-0 (>= 2.74)` and `libgtk-3-0`.
- **The smoke test refuses a system `gi`.** It now greps the boot log for `gi: …_MEI…` and fails if the bundle fell back to the distribution, which is exactly the regression that made v1.2.5 look green here and die there.

## v1.2.5 — Linux gets a package and a menu entry

**Release date:** 2026-12-12 — the release that lets someone who is not you install it on Linux.

### Linux

- **A `.deb` that behaves like software.** `sudo apt install ./CoreFrame-Linux.deb` puts the binary in `/opt/coreframe`, a `coreframe` launcher on the `PATH`, a menu entry and a 256 px icon in the hicolor theme, and pulls `python3-gi`, `python3-gi-cairo` and `gir1.2-webkit2-4.1 | 4.0` as dependencies. PyGObject stays a distribution package on purpose: a frozen copy is validated against the machine's own GLib typelibs and aborts on a newer one. The bare `CoreFrame-Linux` binary is still published for Fedora, Arch and everyone else.
- **The smoke job installs the package and boots `/usr/bin/coreframe`**, checking the four installed paths and the `Exec=` line in the desktop entry before the window has to load. A package that installs but does not start is now a red build, not a support thread.
- **`--minimized` no longer hides the window on Linux.** The tray that brought a hidden window back is WinForms, so on GTK the flag now behaves like a normal autostart instead of leaving an app with no way to the screen.
- **`docs/LINUX.md`** documents the layout, dependencies, what works and what does not, and a nine-step VM checklist for testing a build on a real desktop.

## v1.2.4 — The first run explains itself

**Release date:** 2026-12-12 — the two things a stranger meets before anything else: a missing runtime and an empty dashboard.

### First run

- **Windows 10 without the WebView2 runtime no longer dies with a .NET traceback.** The boot reads the EdgeUpdate clients key (machine-wide under the WOW6432Node view and per-user under HKCU, ignoring the `0.0.0.0` an unfinished install leaves behind) and, when the runtime is missing, closes the splash and shows one sentence plus the Microsoft bootstrapper link instead of a stack trace that means nothing to the person holding the exe.
- **An empty dashboard is no longer a black rectangle.** With no extension card on screen the grid shows a panel that names the situation and offers the action that fixes it: *Open marketplace* when nothing is installed, *Show hidden widgets* when the scene has cards but all of them are hidden. Installing and pressing **Show** used to leave the panel behind; it now disappears the moment a card is visible.

## v1.2.3 — Logging stops dying at 8 MB

**Release date:** 2026-12-12 — found while installing v1.2.2: the log had been silent since it passed 8 MB.

- **The crash dumper shared `coreframe.log` with the rotating handler.** `start_stack_dumper` kept a second handle open on the same file for the boot dump, so when `RotatingFileHandler` tried to roll over at 8 MB Windows refused the rename, every later `emit` raised and the app logged nothing for the rest of the session — the file just stopped growing, which makes it look like the app is idle rather than blind. The boot dump now goes to its own `crashdump.log`; `coreframe.log` has one owner again and the rollover works.
- **Symptom to recognise:** `coreframe.log` frozen at ~8 MB with no `coreframe.log.1`, while `stacksnap*.log` keep updating.

## v1.2.2 — Linux actually boots, and the local API only answers its own page

**Release date:** 2026-12-12 — the two things the public-readiness review found: a shipped binary that never started, and a door a web page could walk through.

### Linux

- **The Linux binary starts now.** `run_coreframe.pyw` called `ctypes.windll.kernel32` at module level (priority + single-instance mutex), which does not exist off Windows: every Linux download died with `AttributeError` before the first line of the app. The Win32 calls are now guarded, the single-instance lock is a `flock` on Linux, the WinForms backend patches are skipped, `webview.start` picks `gtk` instead of `edgechromium`, and the boot splash no longer imports `pyi_splash` on a platform that has no splash IPC channel. Verified by building the Linux artifact and booting it under WSLg: `/api/health` answers, the window fires `loaded`, the bundled extension starts.
- **CI boots the Linux artifact.** A new `linux-smoke` job runs the built binary under Xvfb, waits for `/api/health` and checks the log for the window reveal. Until now the build job compiled Linux and nothing ever executed it, which is why v1.0.0 to v1.2.1 shipped a Linux binary that could not start.

### Security

- **The local API only answers a local `Host`.** `GET /api/token` is unauthenticated by design, and nothing checked the `Host` header, so a page on `evil.example` that resolves to `127.0.0.1` (DNS rebinding) was same-origin with the server, could read the token and drive the API — and installing an extension runs a process. `before_request` now rejects any request whose `Host` is not `127.0.0.1`, `localhost` or `::1`.

## v1.2.1 — The boot stops losing the scene you were in

**Release date:** 2026-12-10 — one boot bug that hid behind another.

### Scenes

- **The dashboard opened the first scene by order instead of the last one you used.** The boot state arrives as two chained requests (`/api/widget-state`, then `/api/scenes`); a single dropped request took the whole chain down and the dashboard silently kept the `localStorage` copy for the rest of the session. It now retries up to five times with a growing delay, and the second request no longer dies with the first.
- **The active scene is written when it changes.** Switching scenes persisted nothing: the state file learned the active scene only from a later layout save, so a session that never saved booted into whatever was stored days before. Each switch now posts `/api/scenes/activate` once, debounced.

### Renderer

- **The boot holds the renderer awake until the state is applied.** With `--autostart` the window starts hidden and the host parked the renderer a few seconds in, which aborted the boot requests themselves: every extension that starts from its first request (`dsh web`) came up only when its scene was opened by hand, and the scene restore fell back to the cache. A `coreframe:boot` lease now covers the boot and is released once the grid is final, with a 20 s cap so a failure cannot keep the renderer awake for ever.

## v1.2.0 — The release that lets the window sleep without cutting live work

**Release date:** 2026-12-04 — first release since v1.1.0. The 1.1.x line was built and documented but never tagged, so this release carries all of it (see the v1.1.6 section below: one executable, a boot that stops unpacking 74 MB into `%TEMP%`, a quieter renderer) plus the work below.

### Renderer

- **A minimized window no longer cuts live work.** Parking the renderer (`TrySuspendAsync`) frees its memory and, with it, stops every script timer and the page's audio output: `spotzero` went silent on minimize and its queue never advanced. The host now parks only when nothing is live - `CoreWebView2.IsDocumentPlayingAudio` is false and no extension holds a lease - and a watcher parks it within ~3 s of the last lease ending. New `POST /api/window/keepalive` plus `cfKeepAlive(id, ttlMs, reason)` / `cfReleaseKeepAlive(id)`; `GET /api/window/renderer` reports `{state, why, leases, audio, suspended}`. `spotzero` claims a lease while a track plays and while a playlist download runs.

### Release

- **Checksums travel with the binaries.** Every release now publishes `SHA256SUMS.txt` beside the two builds, so an unsigned Windows exe can be verified before it runs.
- **The README stops promising macOS.** There is no macOS build; the badges and the install steps now say Windows and Linux, which is what the workflow actually produces.
- **A tag is the only release path**, and the release body is the CHANGELOG section for that tag, so a release cannot ship with an empty description.

## v1.1.6 — One executable, a quieter renderer and a boot that stops unpacking

**Release date:** 2026-11-26 — first release since 1.1.0. Four days of measured work: the launcher stopped unpacking 74 MB on every start, the renderer stopped burning a core while idle, and the pollers stopped pinning one when an extension ran long.

### Distribution

- **The release is one `.exe` that deploys the host once and then behaves like a shortcut.** It is a C# stub (`launcher/CoreFrameStub.cs`, compiled with the .NET Framework `csc`, no extra toolchain) with `host.zip` embedded. The first run unpacks it into `Documents\CoreFrame\bin\host`, writes `host.stamp` and `host.version`, and spawns it; every later run reads the stamp and spawns. The old PyInstaller onefile unpacked 2,071 files / 74 MB into `%TEMP%` on **every** launch. Boot to `/api/health`: **9.0-10.7 s → 3.6 s**.
- **An update swaps the program tree once and never touches user data.** `host.zip` replaces `bin\host` as a whole; extensions, scenes and consent live in `Documents\CoreFrame` and are left alone. `config.py` writes `lib\.python-version` and warns when the interpreter changed, because extension wheels belong to one Python.
- **The UAC helper is in the build now.** `bridge` looks for `coreframe_helper.exe` beside the executable and it was in no build, so every admin operation failed on a missing file (pitfall 63).

### Boot

- **The CLR and Flask imports overlap instead of queueing.** Neither chain needs the other: the server boots in its own thread while the main thread does the CLR/WinForms import, and `coreframe.extensions.bridge` is imported first on the main thread so the console-hiding `Popen` patch is applied before anything spawns. Launch to `/api/health`: 6.2-7.7 s → **3.58 s**.
- **Three imports left the pre-window path.** `coreframe/host/boot.py` imported `urllib.request`, `zipfile` and `shutil` at module level for symbols only used inside `wait_for_server()` and `ensure_persistent_runner()`: 515 ms → **93 ms** of source boot.
- **The first launch of a fresh payload is 3x slower** because Defender scans the 2,074 new files, and the port accepts ~233 ms after the serve call. Both read as "slow boot" and are not.

### Renderer

- **Off-scene cards release their decoded images after two minutes.** A single renderer held **506 MB of the 673 MB** the whole WebView2 tree used, because hidden cards kept their decode forever: that is what pitfall 29 bought (a photo-heavy scene comes back in ~0.8-1.1 s instead of re-decoding). The decode is now released per card 120 s after it leaves the scene (`CF_OFFSCENE_RELEASE_MS`, overridable per page), so the scene in use keeps its fast return and the rest stops paying rent. Measured in headless Chrome: 19 hidden cards released, the visible set unchanged, the grid at the same six rows, `cfHidden()` still true for a released card and `cfShow()` restoring it in place. If Task Manager shows a second WebView2 tree next to CoreFrame, it is `SearchHost.exe`, not us.
- **The animated scanline is gone: it cost 57% of a core in the GPU process.** Attributed per WebView2 child on the built exe: 86.6% of a core with the sweep at 60 fps, 29.5% with it hidden, 22.3% with no animation. Stepping it does not save it (`steps(48)` 37%, `steps(12)` 55%) and at 4% alpha nobody could see the line.
- **Idle repaint stopped animating layout.** `#app::after` animated `top`, which forced **74 layouts/s** (19-59% of a core at rest with 0.6% of script). It composites now: **74 → 4 layouts/s**.
- **The loading shimmer can no longer strand itself over live values** (pitfall 62): marking replaces stale bars and clearing removes all of them, while `cfCardBodyClaimed` accepts text as proof of a paint.
- **The Freeze log names the long frame**: `longtask` became `long-animation-frame`, so the entry carries the script, its forced style/layout time and the render cost instead of `self`.
- **Feather icons ship locally** (4.29.2, no CDN): offline, the icons used to vanish.
- **`?v=` is a per-boot token injected by the `/` route**, so a reload cannot mix a new shell with a cached script and nobody bumps a counter by hand.

### Polling and scenes

- **A poll tick that outran its own cadence pinned a core** (pitfall 66). The backend scheduled the next tick from the start of the last one, so an extension needing 6-12 s against a 2-5 s interval restarted immediately; it now backs off to the interval, logs the overrun once a minute and waits on the stop event. The frontend gained an in-flight guard and a 50% duty cap.
- **Scene switches report the truth.** `paint_ms` keeps counting while the renderer is suspended, so one sample read 24,628 ms because the window was minimized; the page now sends `suspended` and the route labels it. Switch cost measured by driving `switchScene`: 26-266 ms, p50 ~200.
- **The post-switch burst is staggered**: every widget of the incoming scene used to fire inside the switch frames; they are now spaced 80 ms apart, capped at 800 ms.

### Refactors

- **`loader`, `bridge` and `marketplace` split by concern.** `loader.py` (655 lines) became `runtime.py` (the objects created once), `polls.py` (visibility, supervision, start/stop) and a 447-line `loader.py` that re-exports every moved name — nine modules import them from there, and the split was verified by identity, not just by imports. `bridge_elevation.py` owns UAC; `marketplace_install.py` owns backup, rollback and kill-locks.
- **`ext_runner.py` stays one file on purpose:** the child `exec`s an embedded copy, so a second module would be invisible to it (pitfall 69).
- **Style pass over the tree**: every comment is one line, every docstring one sentence (65 → 0 and 43 → 0), dead code removed (`loader._read_registry`, `state.disabled_ids`).

### Fixes

- **The elevated helper was one directory short in dev mode**, a latent bug the split exposed.
- **`lib\.python-version`** warns when the runtime interpreter changed under existing wheels.

## v1.1.0 — Permission System, Subprocess Isolation, Autoruns & the Scale Pass

**Release date:** 2026-11-10 — first release since 1.0.2. Everything below shipped between 2026-08-26 and today, in two waves: the September security overhaul and the October/November scale pass. The 1.1.0 notes used to sit in their own section, dated 2026-09-01 and never tagged; that draft is now the closing part of this release instead of a version of its own.

### Refactors

- **One runner source, verified.** `ext_runner` existed in three forms: the real module, a stale copy embedded in `run_coreframe.pyw` (missing the `orjson` JSON shim, with mojibake in its comments) and the runner build. The embedded copy is now generated byte-for-byte from `coreframe/extensions/ext_runner.py` by `tools/sync_ext_runner_source.py`, and CI fails on drift.
- **Dead code removed:** `ExtensionSecurity` (428 lines, zero callers; the live guarantees are the consent guards and path validation that remain), `bridge.set_busy`, `bridge._find_system_python`, `loader.load_deferred` and its now-unused state, `static/loading.html` (no references), and the `/api/extensions/<id>/load` handler no longer pretends to load a deferred extension - it reports the load error instead.
- **One extension payload builder:** `/api/extensions` assembled the same dict three times (loaded, denied, pending). Now a single `_ext_payload` helper.
- **The API routes are a package.** `coreframe/routes/api.py` became `coreframe/routes/api/` with `status`, `actions`, `permissions`, `lifecycle`, `serving` and `debug` — one concern per module, same public routes.
- **`coreframe/__init__.py` is lazy (PEP 562).** Importing a leaf module such as `coreframe.config` used to drag in Flask and cost 4.9 s; it is 275 ms now, and `DATA_DIR` ended up with exactly one source instead of two that could disagree.
- **The launcher's early boot and diagnostics moved to `coreframe/host/`.** Bound under their original names, so every `_trace` call site is unchanged. The window-management core stays in `run_coreframe.pyw` because its functions share live state through module globals (pitfall 41).

### Features

- **The renderer sleeps while the window is minimized.** `window.minimize()` only changed `WindowState`, so WebView2 kept the whole renderer resident (212 MB private of a 412 MB tree on a fresh boot). The host now hides the controller and calls `TrySuspendAsync()` on minimize, and `Resume()` on restore; the controller is reached through the wrapper's private `_coreWebView2Controller` field because pywebview exposes neither it nor suspend. Measured on the frozen exe: renderer 212 → 93 MB and tree 412 → 248 MB while minimized, 113/360 MB after restore. A 65 s suspend drops the socket (`/api/health` clients 1 → 0) and the client reconnects on resume; extensions never stop. Taskbar restore and tray open both wake it (pitfall 52).
- **A restored window no longer comes back blank.** The wake was bound to `restored`, but this app runs maximized and a taskbar restore raises `maximized` instead, so the controller stayed hidden and the content only appeared after clicking the title bar's maximize/restore button. The wake now listens to both events (pitfall 52).
- **`/api/window/focus` wakes the window from Python.** A suspended renderer runs no JS, so the `focus_window` socket relay could not answer it - and that route is also the second-instance handshake, so launching CoreFrame again while minimized did nothing. The host registers `_focus_callback` on `coreframe.app`, the same pattern as `_shutdown_callback`, and the route calls it before emitting the socket event.
- **The widget context menu names the build it belongs to.** The header showed the extension name and its permission level but not the version, which is the only thing that tells two installed builds apart. It now renders `Name  v1.1  [LEVEL]`; a long name ellipsises instead of pushing the version out.
- **`keep_alive` reaches the frontend.** The manifest flag documented in `AGENTS.md` was never emitted by the API, so the opt-out could not actually take effect.
- **`serve_data` and `keep_alive` are documented** in `docs/EXTENSIONS.md`, along with the `/ext-data/<id>/<path>` route.

### Performance

- **An extension's CSS and JS load when its card is near the viewport, not at boot.** Loading every stylesheet up front was the most expensive thing the page did at scale: measured in headless Chromium, 1.000 sheets cost 412 ms and 3.000 cost 8.1 s, and the curve is superlinear. `static/js/app/03-assets.js` now watches cards with one `IntersectionObserver` (a screen and a half of margin) and loads on demand; a scene switch prefetches its own cards instead of waiting for the next frame. On the current install boot drops from 15 scripts / 14 stylesheets to 10 / 8, and a scene switch brings the rest in with no empty bodies. The old light/heavy split and its 500 ms delay are gone.
- **One `MutationObserver` and one timer for every loading card.** `cfWatchForFirstPaint` created an observer and an 8 s failsafe per card, so a thousand extensions loading at once left a thousand observers and a thousand timers alive until each one painted. There is now a single shared observer (`cfPaintWatch` / `cfPaintOnMutations` / `cfPaintRelease`) and a single sweep armed at the earliest deadline.
- **`feather.replace()` is coalesced.** It scans the whole document for `[data-feather]` and was called once per card while the sidebar and grid were built - O(n²) document scans. `cfFeatherReplace()` collapses every request made in the same task into one pass.
- **Entrance animations are budgeted.** Only the first 48 cards of a grid build animate (`CF_APPEAR_MAX_ANIMATED`); past that the card is off screen while its entrance plays, so the class, the stagger and the 900 ms failsafe timer were pure cost. Cards that arrive later (a late extension) still animate.
- **Off-screen cards freeze their CSS animations.** `content-visibility: auto` already skipped their paint, but their animation clock kept ticking. `cfIdleObserver` adds `.cf-idle` to cards outside a one-screen margin, and `animation-play-state: paused` stops that work; removing the class resumes from the same frame, so nothing jumps. Never applied to a visible card.
- **The extension health poll backs off to 5 s.** `pollExtensionUpdates` ran at 1 Hz forever and returns one entry per extension, which is the heaviest idle cost at a thousand extensions. It is now self-scheduling: 1 s while anything is loading, a placeholder is up or the registry is empty, 5 s once the dashboard has settled (`cfHealthSchedule` in `core.js`).
- **Images decode off the main thread.** Core-drawn `<img>` icons carry `loading="lazy" decoding="async"`; images an extension paints get `decoding="async"` only, because `loading="lazy"` on an image an extension draws into a canvas can leave it permanently blank.

### Fixes

- **Sleeping with the laptop degraded every extension and quarantined it for the session.** The health monitor measures with `time.monotonic()`, which keeps counting while the machine is suspended, and `MAX_HEARTBEAT_AGE` is 60 s: the first tick after a resume saw every heartbeat hours old, marked all twenty degraded, restarted them on a still-warming machine, and quarantined for good any extension that had already spent its three restarts. The log is unambiguous - no activity between 09:28 and 10:03 on 2026-11-10, then 25 lines at 10:03 and 23 at 10:26, every one `heartbeat timeout` or `quarantined` - and `/api/extensions/health` then reported 15 dead out of 20 while those same extensions answered their methods in milliseconds. A long tick is now read as a suspend (`SUSPEND_GAP`, 30 s): heartbeats are re-stamped and the restart backoff is shifted by the gap, so waking up does not restart anything. Quarantine also became revocable - a heartbeat from a quarantined extension clears the flag and the restart budget, because a process that is still talking never died. Verified by suspending the real process for 96 s: `monitor tick gap 96s (suspend/resume), 20 heartbeats re-stamped`, zero timeouts, zero quarantines.
- **`process_manager` could never render.** `bridge.call` gave `get_processes` a 4 s budget while the extension needs 6-17 s to walk the process table, so every visible poll returned `Timeout: get_processes no responde (4.0s) - widget en degradado`. It now gets 30 s and returns its 25-44 KB payload in 8.6-11.8 s. Budgets are also readable from the manifest (`"timeouts": {"method": seconds}`), so the next slow method is declared by its extension instead of guessed in core.
- **The Reload button spun for the whole restart, and looked dead.** The click awaited `POST /api/restart` before calling `location.reload()`, and that handler drained every child synchronously: measured on 2026-11-09, 5.8 s from trigger to response, with a 10 s join deadline and a 5 s reap on top when one child refuses to die. Nothing was broken - the page always reloaded once the answer arrived - but the spinner outlasted the user's patience and the button read as stuck. The endpoint now answers **202 at once** and runs the reload on a daemon thread (`_restart_worker`, which also owns the lock release), the frontend caps the call at 3 s and reloads 300 ms later, and the registry is cleared **before** the drain instead of after it, so a page that comes up mid-restart sees the pending manifests and paints skeletons rather than cards whose processes are already dying. Verified from source: click to navigation in 0.5 s, 202 logged in the same millisecond as the trigger, and the grid back with `hot: 12` once the reload finished.
- **A visible widget could sit on `--` forever.** `cfPollRebuild` created the poller's `IntersectionObserver` and `cfPollRegisterAll` immediately disconnected it through `cfPollReset`, which kept the dead reference cached. Every later `observe()` therefore went into an observer that never delivered an entry, so no card was ever marked `hot` and `cfPollGate` refused every fetch: measured on the live window, `hot: 0` for twenty cards including seven in plain view, `lastAgo: null` on all of them, and `system_monitor` / `network_monitor` stuck on `--` and `Loading...`. Forcing `unobserve` + `observe` on one card turned `hot` 0 → 4 and the values appeared on the spot. Visibility no longer depends on the observer: `cfPollVisible()` reads the card's rect (one layout for the whole batch), `cfPollObserve` applies it immediately, `cfPollInvalidateScene` re-settles it after a scene switch, and a debounced `cfPollRecheck` does it on resize and on `visibilitychange`. `cfPollReset` now drops the reference so the next caller builds a fresh observer.
- **Off-screen cards could stay frozen forever for the same reason.** `cfIdleObserve` now applies `.cf-idle` from the card's rect instead of waiting for an entry that may never arrive, and `cfPollRecheck` re-settles every card on resize.
- **The bridge no longer spins while it waits for a child.** `_call` re-checked its response buffer every 10 ms, so every action paid up to 10 ms of dead time and the host kept a 100 Hz loop per in-flight call. Responses now arrive through a `Condition` the reader thread notifies. Measured on the i5-8250U: `/api/token` 6.5 ms, an inline child call (`get_status`) 8.3 ms, so the bridge itself costs about 2 ms instead of ~12.
- **`/api/quit` now uses the shutdown callback** the host registers, instead of signalling the process and leaving the window to be torn down abruptly.
- **The core is fully English:** splash status lines, tray menu, permission level labels and descriptions, escalation labels, toast and level-fallback text.
- **The child pipes are UTF-8 on both ends.** The child wrote the ANSI codepage and the parent decoded UTF-8, so every non-ASCII character in a widget value arrived as `U+FFFD` — `100% � 3200 DPI`, `MSD-ONE � Main` — with nothing logged. No extension was involved (pitfall 42).
- **A `text` widget no longer drops a structured value.** An object without `label` collapsed to `--`, which is indistinguishable from a timeout, so an extension that had answered looked dead. It now renders its fields as key/value rows, capped and escaped (pitfall 43).
- **The disabled flag survives a registry rebuild.** A disabled extension came back enabled every time the registry was written from memory.
- **`disabled` now lives outside the generated registry.** On 2026-10-22 an unreadable `extensions.json` was healed from the manifests and four extensions disabled since 2026-10-15 (`audio_recorder`, `msd_deck`, `overlay_windows`, `spotify_player`) started by themselves. The flag moved to `extensions.state.json` (`coreframe/extensions/state.py`), every registry write is atomic and keeps a `.bak`, a corrupt registry is no longer treated as empty when overwriting, and `extensions.json` only mirrors the flag. Verified by deleting the registry and booting: the healed file came back with the five flags intact.
- **An installed extension can no longer be invisible.** A directory with `extension.json` but no `main.py` (the Node demo) was skipped by the scanner, so it was neither loaded nor failed and never appeared in the Extensions panel. `/api/extensions` now lists it with a `loadError` and the panel shows its Delete button.
- **A version switch of an older build no longer undoes itself.** Downgrading `metadata_stripper` to 1.0 reported "installing", then the manifest still said 1.1. The published 1.0 carries no `permissions` field, so the loader parked it as legacy and returned `False`; the marketplace path read that as a broken build and rolled the files back, with `loadError` empty, so the only trace was `Install of ... failed: Unknown error`. A pending migration or a level bump is now a **prompt**, not a failure: the new files stay, the version is recorded and the UI opens the migration/consent modal. The zip wrapper folder is also taken from the directory holding `extension.json` and stripped only when every entry lives under it - it used to be "the first path segment of the first slashed entry", which read a flat archive's `formats/__init__.py` as a wrapper and flattened `formats/*.py` into the extension root on a fresh 1.1 install. Archive entries with `..` or an absolute path are rejected.
- **The Extensions panel describes the app as it is now.** It rendered the `/api/extensions` snapshot taken at boot, so an extension that finished loading later was missing until a full reload; it now fetches on open and prints `N installed · N active · N disabled · N with errors`.

### CI / Build

- **Python 3.13 in CI** (was 3.11). 3.13 is the only runtime that does not segfault; the guide already said so.
- **New CI step: verify the ext_runner mirror** before the build.

### Docs

- **`AGENTS.md` rewritten:** real repository structure, generic core (no extension internals), the process model, and pitfalls 30-31 (PowerShell UTF-8 corruption, and `diff` in PowerShell not being a diff).
- **`docs/EXTENSION_NOTES.md` added:** extension-specific knowledge moved out of the core guide, marked as unverified snapshots.
- **`docs/BRIDGE.md`:** documents the child process lifecycle, the four-key config file, the heartbeat contract, `on_stop`, and the mirror workflow.
- **`README.md`:** Python 3.13 instead of 3.10+, extension names removed from examples.
- **`CHANGELOG.md` reordered newest-first.**
- **`AGENTS.md`:** pitfalls 42-44, and the one documented exception to architecture rule 1 (the bundled demo extension).


### The September wave — permissions, isolation and Autoruns

Everything from here down landed between 2026-08-26 and 2026-09-01.

#### Features — Permissions & Isolation

- **6-level permission model** (`basic 0` → `admin 5`) with consent modals, `permissions.json` + `permissions_denied.json`, and `file_whitelists.json` for `user_files` mediated access.
- **Subprocess isolation for all Python extensions** via `coreframe/extensions/ext_runner.py` (embebido como string en `run_coreframe.pyw`, sin archivos en `MEIPASS`) → `CoreFrame.exe --ext-runner <config.json>` JSON-RPC over stdin/stdout. Enforces `builtins.open` (allowed_dirs + exe dir + `_MEIPASS` + `TEMP` + `ext_path`), `socket` and `subprocess` blocking at OS level. Fixes `builtins.open` bypass via `import` time capture.
- **UAC elevation via `coreframe_helper.exe`** (`ShellExecuteW("runas")` + batch mode) for `registry_write`/`service_control`/`delete_file` — single UAC prompt, no need to run CoreFrame as admin. `win_tweaker` and `windows_autoruns` use it.
- **Escalation `Once` vs `Always`** — `Once` stored in `temp_escalations` and consumed after one successful `check_escalation`, `Always` in `permanent_escalations`. Frontend `permissions.js` shows `Once`/`Always` and `script.js` polls `GET /permissions` (100ms + socket) for instant retry.

#### Features — Autoruns Extension

- **New extension `windows_autoruns`** (`system` + escalation `admin` for `toggle`) — native Autoruns clone: Registry `Run`/`RunOnce` (HKLM/HKCU/WOW6432), Startup folders, Winlogon, Services (125 via `SYSTEM\CurrentControlSet\Services`), Drivers, Scheduled Tasks (CSV), BHOs. Shows `Hide Microsoft`/`Hide Windows` (like Sysinternals), publisher via `GetFileVersionInfoW`, 16×16 icons via `SHGetFileInfoW→DrawIconEx→GetDIBits→PIL→base64` (114/167), table with `Disable`/`Enable` staying visible (grey `ar-disabled`, `disabled.json` for registry). SunshineService correctly appears as `AUTO_START` and toggles via helper `service_control`.

#### Bug Fixes — Widgets & Scenes

- **Revoke paperweight:** `03-menus-styles.js` `showRevokeConfirm` now does `hideWidget` + `loadState().applyHiddenState` so revoked stays in `Extensions` and `Show hidden widgets` picker, only hidden from viewport.
- **Widget disappearance on scene switch/reload:** `02-layout.js` `saveAllLayouts` now only updates `col/row/w/h` for visible DOM widgets, keeps `hidden` from `widget_state.json` (source of truth). `01-scenes.js` `switchScene` simplified to 6 lines (no `deferred` magic, no `reload`).
- **Plain text fallback:** `switchScene` lazy-load now correctly does `loadExtAssets` + filtered `renderWidgets` for deferred, and `01-scenes.js` re-renders with `renderWidgets(filtered)` to avoid `--` → `text` plain.
- **Text selection in Autoruns table:** `style.css` `user-select: text` for `td`.

#### Bug Fixes — Core & Security

- **Stale `widget_state.json` on scene change:** `saveAllLayouts` no longer reconstructs `hidden` from DOM, prevents empty `widgets: {}` on new scenes.
- **`ext_runner`  `TypeError: unhashable type: dict`** (f-string `{{e}}` in raw string) → fixed to `{e}`; `OSError Invalid argument` on close (stdout pipe) → `try/except OSError` around `ready` signal and `for line in sys.stdin`.
- **`PermissionError` on `MEIPASS` files:** `ext_runner` moved from `datas` file to `PYZ` hiddenimport + `exec(compile(...))` to avoid `Permission denied: _MEI.../ext_runner.py`.
- **`Security: cannot access .../CoreFrame.exe`:** `allowed_dirs=['/']` only matched `C:\` on Windows; added implicit allow for `sys.executable` dir + `_MEIPASS` and handling for `'/'` as any absolute path; added `DATA_DIR` handling for `user_files`.
- **Double wrap `{"value":{"value":...}}`:** `bridge.py:_call` now returns `result` directly if dict, fixes `notes`/`fortune_cookie` `[object Object]`.
- **CMD flash every 2s:** `bridge.py` `CREATE_NO_WINDOW|DETACHED_PROCESS` + `STARTUPINFO SW_HIDE` + `ext_runner` child `Popen` patch for `CREATE_NO_WINDOW`.
- **Slow startup (2.5s):** `health.py` `max_workers 8→16`, `bridge` `sleep 0.1→0.01`, `loader` prioritizes visible (but now loads all, ~0.5s for 3 visible).
- **Slow scene switches with heavy widgets (e.g. image_gallery):** root causes were per-switch image revalidation (`Cache-Control: no-cache` on `/ext-static`) and full render cost of off-screen cards. Core now serves immutable extension media (thumbs + images with content-stable names) with `public, max-age=86400` so repeat switches cost zero requests, scene backgrounds likewise; widget cards get `content-visibility: auto` so hidden/off-screen widgets skip layout/paint. Switch path itself verified non-blocking (no awaits, async fills, threaded server). Extension untouched.
- **Scene-switch immunity guarantee:** `switchScene` commits synchronously with zero network, zero awaits and zero extension invocation — a hanging or endlessly-loading widget can never hold a switch hostage; its content fills in afterwards at its own pace. Rapid toggles coalesce via generation counter (N fast toggles = 1 apply pass + 1 persist POST), `saveAllLayouts(skipPersist)` decouples position-saving from persisting, and the commit self-reports via `console.warn` if it ever exceeds the 50ms budget.
- **Staged reveal:** visible widgets unhide in batches of 4 per animation frame (`s._revealPerFrame`) with generation guard - a heavy widget only ever delays its own paint, never the switch commit, other widgets or input. Non-scene widgets hide first in the same frame (cheap, no content cost).
- **Visibility-gated refresh (measured: `process_manager/get_processes` takes 3.2s backend on a 3s interval):** `refreshWidget` skips widgets hidden in the active scene and skips while a previous call for the same widget is still in flight (anti pile-up); realtime socket updates skip `display:none` cards; `addExtensionToUI` no longer double-drives `js_modules` widgets; `unhideWidget` and post-reveal refresh visible core-driven widgets once so shown content is fresh. Hidden widgets now cost zero backend calls and zero DOM work.
- **Instant loading screen:** PyInstaller bootloader `Splash` (`splash.png`, same theme as GDI splash) paints at ~T0+0.2s covering the ~3.5s MEIPASS extraction; `pyi_splash.close()` hands off to the animated GDI splash (killed immediately in `--ext-runner` children — verified zero TkTopLevel flashes after handoff via window enumeration). `import clr` (.NET init) deferred until after splash paints; Flask server thread starts in parallel with `import webview` instead of serially. Measured: pixels 3.5s→0.2s, total boot ~6.3s (extraction+AV bound, varies 3–8s per AV cache).
- **Single small loading screen:** removed the GDI animated splash — now only the bootloader splash (440×330, centered) shows, with live status lines via `pyi_splash.update_text()` (`Iniciando interfaz...`, `Cargando aplicación...`, `Cargando vista...`, `Abriendo ventana...`) for loading feel. Closes exactly once at window reveal (watchdog/error/autostart paths included); `--ext-runner` children and second-instance exits close it immediately. Verified: Tk 440×330 centered from +0.2s, no `CoreFrameSplashCls` window ever created, closed at reveal.
- **Autostart mode that actually works:** new system-tray icon (hidden mode only) with tooltip stating the mode (`inicio automático activo` / `minimizado`), balloon on start, double-click to open, menu with Abrir + graceful Salir (via `/api/quit`, stops server + extensions). Fixed tray breaking `webview.start` (`InvalidOperationException`: WinForms objects must not be created on the main thread before pywebview setup — tray now lives on its own STA thread with its own loop). Fixed watchdog popping the window visible in hidden mode. Bootloader splash no longer always-on-top. Server wait retries 3×30s in hidden mode with silent fail (no popup over the login screen); extension ready timeout 15s→30s for HDD/login-storm boots (E: is spinning disk).
- **Scene `widget_state` loss on `createScene`:** fixed `persistScenes` atomic write.
- **Autostart toggle indicator:** the Start on boot menu item now shows a green ON / grey OFF badge plus check/square icon. Fixed two bugs hiding it: `feather.replace()` was never re-run after the async state fetch (raw `<i>` stayed invisible), and `_get_autostart_enabled` ran `isfile()` on the whole registry string including quotes and args (`"...\exe" --autostart` always False), so it reported OFF even when enabled.

#### Docs

- `docs/EXTENSIONS.md` new `### permissions` section with 6-level table, `extension.json` example, isolation details, admin helper, and frontend `403` handling (10s `showPermWaiting` cancellable, `Once` vs `Always`).

#### Bug Fixes — CoreFrame (subprocess isolation)

- `ext_runner.py:355` / `run_coreframe.pyw:344` missing `Lib/site-packages` on Windows: `pip --prefix` installs to `lib/Lib/site-packages` but isolated child only added `lib` to `sys.path` → `ModuleNotFoundError: trimesh` even after successful `pip install` (seen in `glb_convex_hull` with `trimesh 4.12.2` in `lib`). Fixed by adding `Lib/site-packages` and `lib/python3.11/site-packages` to child's `sys.path` before `import`. **Error de CoreFrame, no de la extensión.**
- `subprocess.Popen` replaced with a plain function broke `class Popen(subprocess.Popen)` subclassing at import time (`yt_dlp/utils/_utils.py:842` → `TypeError: function() argument 'code' must be code, not str`), masking the real state as `yt-dlp not installed` in `spotify_downloader`. Fixed with `BlockedPopen`/`RestrictedPopen` raisable classes in `ext_runner.py`, embedded `_EXT_RUNNER_SOURCE` in `run_coreframe.pyw`, and `security.py` — subclassing works, instantiation still raises `PermissionError`. Verified: subclass OK, `yt_dlp 2026.08.19` imports, spawn still blocked at level 3. **Error de CoreFrame, no de la extensión.**
- `spotify_downloader` bumped `network` → `system` (shells out to `ffmpeg`, needs `subprocess_allowed`); triggers re-consent at level 4.
- `meshy_downloader` bumped `network` → `system` (spawns `node.exe` via `Popen`, needs `subprocess_allowed`); triggers re-consent at level 4.
- Insufficient granted level (e.g. `3 < required 4` after a bump) returned hard `denied` so the consent modal never appeared (`tiene nivel 3 pero requiere 4` with no way to grant). `loader.py:_check_permissions` now routes it through `needs_consent` + `pending_consent`, so the modal re-asks at the new level.
- In-process pip kills all subsequent `coreframe.log` output (measured: 9043 lines after a pip run, zero from the logging framework — only direct file writes survived). `deps.py` now re-attaches the FileHandler and resets the level in a `finally` after every pip run, so install errors/rollbacks are always visible.
- Install flow is now atomic: `_ensure_extension_deps_sync` (blocking, with pip exit-code check and 120s supervised timeout) + `_rollback_install` (removes dir + registry entry) on any dep failure, with a visible `failed_extensions` fallback if rollback itself fails. Verified live twice: failing dep → error + `Rollback removed dir` + clean state, no ghost.
- Autoruns showed 0 entries: the 0.8s circuit breaker killed `get_entries` (full scan takes ~4s for 165 entries with icon extraction). `bridge.py` excludes `get_entries` from the fast-timeout list — heavy legitimate work keeps the 30s budget.

#### Other

- `coreframe_helper.spec` batch support, `run_coreframe.pyw` `--ext-runner` early exit before heavy imports.
- `MEMORY.md` and `SKILLS/plan-apocalipsis` updated.

---

## v1.0.2 — Native GDI Loading Splash, Instant Swap, OneFile Portable

### Features

- **Native GDI loading splash screen** — zero-dependency Win32/GDI splash, renders instantly before Python loads (`#011ade0`)
- **Instant startup** — async deps, instant window, local loading page (`#ebab01c`)
- **Themed loading page** — CoreFrame dark theme (`#0d0d1a`) background (`#8765d38`, `#1ba6aba`)

### Bug Fixes

- Eliminated white flash: `html` parameter + `background_color` (`#1cce9c5`, `#b4f40ed`)
- `cffi` version mismatch, load timeouts, heartbeat handling (`#1a27924`)
- Intermittent post-load freeze + boot UX (`#cbefa2f`)

### CI

- Tkinter support: explicit Tcl/Tk data collection, `collect_all()` spec fix (`#9674755`, `#ae15c19`, `#4c76e24`, `#9dad2e2`, `#e48777f`)
- Build on development branch for testing (`#e600cae`)
- Branching strategy documented in `AGENTS.md` (`#cabb0ca`)

---

## v1.0.1 — Extension Isolation, Fault Tolerance, and Window Mode Persistence

**Release date:** 2025

### Features

- **Minimize button** added next to the settings gear (`#3333816`)
- **Favicon** — CoreFrame icon replaces the topbar logo text (`#bc56468`)
- **Install confirmation** — Show button after marketplace install instead of page reload (`#49af491`)
- **Pip-based dependency installer** — extensions can declare deps in `extension.json`, installed via bundled pip at runtime (`#8f9bcd0`)
- **Auto-bundle extension deps** into `lib/` during packaging; fixes `spotify_downloader` missing `spotify_scraper` (`#2fd5135`)
- **`data_dir` injection** — extensions receive a writable data directory in config; vault data migrated to `CoreFrame/data/` (`#11abf9d`)
- **Reload system redesigned** to perform inside the binary file (`#999d83d`)
- **CI/CD** — GitHub Actions workflow: auto-build on tags `v*`, auto-create release with Windows + Linux binaries, `workflow_dispatch` trigger, custom `gi.repository.WebKit2` hooks for Linux (`#8362ce6`, `#6abca76`, `#5d4fc80`, `#cdbe5ec`, `#70742d6`)

### Bug Fixes — Scene System

- `_sceneOrder` array for explicit render order, preserves drag-drop reorder (`#49d3168`, `#7a5ce7c`)
- Scene keys sorted numerically — prevents `Object.keys` insertion order quirks with `scene_11+` (`#c323647`, `#3a1a106`)
- New scene always goes to end of `_sceneOrder` (`#26cf4a2`)
- `sceneOrder` persisted in `widget-state` to survive restarts (`#f26609d`)
- Optimistic scene create/delete — UI updates instantly, API fires in background (`#aa64bfc`)
- Eliminated double HTTP roundtrip on scene create/delete (`#cee170b`)
- Removed redundant `POST`/`DELETE` scene API calls — `persistScenes` handles state atomically (`#08133fd`)
- Active scene button visually distinct with underline indicator (`#411edea`)
- Icon picker highlight no longer cleared by `saveIcon`; enhanced selection visibility (`#638f3a7`)
- Prevented scenes being overwritten by `autoAddExtensions` on corrupt state (`#b1bd14f`)

### Bug Fixes — Extension & Marketplace

- `autoAddExtensions` no longer adds extensions already known at page load (`#9f94527`)
- Marketplace uses `window.extensionsData` consistently to reflect deletions (`#636be4b`)
- Async marketplace install with proper error handling (`#500bf4f`)
- Install toast cleared on done/error and in `refreshAfterInstall` (`#ff3ea1e`)
- Don't auto-show installed extensions; expose `persistScenes` (`#7627b3f`)
- Background install, cleanup protocol, `spotipyfree` dep detection (`#68bb9bc`)
- Validate `extension.json` before blocking reinstall; allow overwrite if corrupted (`#f14fb7f`)
- Remove shipped `lib/` from extension after syncing to shared lib (`#ee02edb`)
- Extension `hideScrollbar` / scroll support + WebSocket `js_modules` fix + IP fallbacks (`#6a2c117`)
- Refreshed widget on Show click, reloaded JS modules (`#010b6fd`)

### Bug Fixes — Runtime & Stability

- Thread-safe atomic write for `widget_state.json` with stale `.tmp` cleanup (`#64e7eb7`)
- Race condition on widget init causing hidden extensions to reappear (`#9de5ed1`)
- Forced MSHTML backend in `.exe` build to avoid missing WebView2 DLL (`#b2d3c3f`, `#586dfea`)
- WindowState enum, interop DLL path, single-instance mutex, inline pip install (`#22df8ef`)
- Patched `interop_dll_path` for frozen build, added debug boot logging (`#9151d52`)
- Bundle full Python stdlib so runtime-loaded widget deps import cleanly on any machine (`#9c91419`)
- Kept bundled deps ahead of shared lib to avoid stale `cffi` shadowing (`#b74f78d`)
- Bundle `pip`/`setuptools`/`wheel` and register frozen distlib finder for runtime extension dep installs (`#af282bd`)

### Refactors

- Removed hardcoded widget IDs from core; moved format config to extensions (`#1f6028f`)
- Don't create data dirs eagerly — extensions do it on demand (`#aa5c6dc`)

### CI / Build

- Pinned deps and embed version metadata to reduce AV false positives (`#c8556f3`)
- Matched local build env (`py3.14` + `pyinstaller 6.17`) to avoid AV false positives (`#455e9f0`)

### Docs

- Global frontend utilities section added to `EXTENSIONS.md` (`#010b6fd`)
- `data_dir` storage documented in `EXTENSIONS.md` and `README` (`#8e1e4a4`)
- `EXTENSIONS.md` — corrected `scroll false` description (`#e3086f1`)
- README updated with image, marketplace link, sponsor button (`#b173304`, `#25571d3`, `#04fcfb3`, `#e7296ff`)

### Other

- MIT license added (`#91156ff`)

---

## v1.0.0 — Post-Release (development branch)

### Bug Fixes

- 25 bugs — security, runtime UI, and state persistence (`#fc5bc78`)
- Correct `_client_count` import in health route (`#1bffb09`)
- Splash screen no longer stays always on top (`#a49a285`)

### Performance

- Non-blocking scripts for instant spinner on load (`#46d9920`)

### Refactors

- Split `app.py` (1855 lines) into modular `coreframe/` package (`#c470068`)
- Split frontend JS into focused modules (`#fde6217`)

### Chores

- Residual debug logs cleaned up + `.gitignore` updated (`#ebe4096`)
