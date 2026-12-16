# cfview — Servo experimental viewer

This is an **optional, experimental** build of CoreFrame's Servo viewer
(`cfview.exe`). It is NOT part of the main CoreFrame download and WebView2
remains the default engine.

## What is different

It is built against Servo 0.9.0 with one patch applied to the `servo-script`
crate: `beforeinput-data.patch` (included in this zip). Stock Servo 0.9.0
fires `beforeinput` with `data: null` when typing in a `contenteditable`,
which breaks Lexical-based editors (they cancel the native edit and apply
`event.data`). The patch populates `data` for `insertText`, matching Input
Events Level 2 and other browsers.

The patch is a stopgap. The fix is being contributed upstream to Servo; when
it lands in a Servo release, this experimental build disappears and the
regular cfview picks the fix up by bumping the pinned Servo version.

## Install

Use Settings > Engine in CoreFrame to download and install it, or extract
this zip manually to:

    %LOCALAPPDATA%\CoreFrame\viewer\experimental\cfview.exe

CoreFrame prefers an installed experimental viewer over the bundled cfview.
Delete that folder to go back to the bundled viewer. The exe is not
Authenticode-signed, so Windows SmartScreen may warn on first launch; the
download from CoreFrame is verified against a pinned SHA-256 before
anything is extracted.

## Known limits

Everything in `docs/ENGINES.md` for Servo still applies, plus: native
paste/cut and IME composition in `contenteditable` are still Servo TODOs.
If a web card misbehaves, switch back to WebView2 in Settings > Engine.

## License

Servo is MPL-2.0. The modified source is exactly the included
`beforeinput-data.patch` applied to the published `servo-script` 0.9.0
crate from crates.io.
