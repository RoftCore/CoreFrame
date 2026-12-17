# Command Palette + Clipboard Vault + Snippets + Workspaces (1.0.0)

Bundled CoreFrame extension: **Alt+Space or Ctrl+K** (with the panel focused)
opens a search over four things, navigable with the arrow keys + Enter:

- **Workspaces**: `Workspace: <name>` results restore a saved layout in one
  click, and **Save current workspace** asks for a name with an inline input
  in the palette. A workspace is a snapshot of the scenes, the active scene
  and the full widget state, kept by the core in `DATA_DIR/workspaces.json`
  (see `coreframe/routes/workspaces.py`). Operating-system windows are not
  part of a workspace in v1.
- **Actions** run through the backend (fixed allowlist, no shell): open the
  home / Downloads / Documents folder, copy the date, date and time or a
  UUID, system info, free disk space.
- **Clipboard Vault**: persistent history in `data_dir/palette.json`
  (max. 200, deduped, pinned entries survive Clear). Without a system
  clipboard (headless Linux) entries are added by pasting/typing in the card;
  copying back uses `navigator.clipboard`, with `execCommand` and backend
  fallbacks (Windows CF_UNICODETEXT, `wl-copy`/`xclip`/`xsel` when present).
- **Snippets**: create/list/search/copy, with `{date}`, `{time}` and
  `{datetime}` variables expanded on copy. Five examples are seeded on first
  start.

The palette also opens from the host: the `host_hotkey` socket event, a
`coreframe:hotkey` CustomEvent, and a pending `palette` action reported by
`GET /api/window/pending-action` when the app was started with `--palette`.

Permission `system` (level 4, with consent): opening folders and running the
predefined commands needs subprocess, blocked below that level. User text is
never executed.
