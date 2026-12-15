# Upstream proposal: `--hide-chrome` (app mode) for servoshell

## Why

CoreFrame is a local dashboard application that can use `servoshell.exe` as its
window layer (`coreframe/host/servo.py`). The page is served from
`http://127.0.0.1:8420/` and the window only needs to show that page.

In 0.9.0 the tab strip and the URL bar are drawn by `servoshell`'s egui GUI and
are hidden **only** when the document is in fullscreen
(`ports/servoshell/desktop/gui.rs`, `if !headed_window.is_fullscreen_from_document()`).
Requesting fullscreen needs a user gesture, and it turns the window fullscreen:
there is no way to keep a normal decorated window while hiding the browser UI.
`--no-native-titlebar` only removes the OS titlebar, not that chrome.

This is the same category of control as `--no-native-titlebar`: an application
embedding the shell wants its own surface, not a browser's.

## Proposal

Add `--hide-chrome` (an "app mode") to servoshell: skip the toolbar and tab
strip panels, keep the native titlebar, keep the page area as the whole client
area. One webview per window is assumed; Ctrl+T/Ctrl+N shortcuts may create
hidden webviews and can be left as is or disabled under the flag.

## Sketch of the change (shell only, no engine or embedding API change)

`ports/servoshell/prefs.rs`:

```rust
// CmdArgs
/// Hide the tab strip and URL bar (application mode).
#[bpaf(long("hide-chrome"))]
hide_chrome: bool,

// ServoShellPreferences
pub hide_chrome: bool,

// ServoShellPreferences construction
hide_chrome: cmd_args.hide_chrome,
```

`ports/servoshell/desktop/gui.rs`:

```rust
// Gui::new gains a `hide_chrome: bool` parameter, stored as a field.
if !self.hide_chrome && !headed_window.is_fullscreen_from_document() {
    // existing toolbar + tabs panels
} else {
    *toolbar_height = Length::default();
}
```

`ports/servoshell/desktop/headed_window.rs` passes
`servoshell_preferences.hide_chrome` to `Gui::new`.

Nothing else depends on the toolbar: input coordinates already subtract
`toolbar_height` (which becomes zero), so the page receives the whole client
area.

## What CoreFrame would do once it exists

`coreframe/host/servo.py` appends `--hide-chrome` to `launch_args()` and drops
the pointer-down fullscreen trick from `static/js/utils.js`. No other change.
