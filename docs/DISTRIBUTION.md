# Distribution

Where CoreFrame is published, where it is only prepared, and what each
channel needs from a release. This page is the summary; the maintainer's
working pack (manifests, submission steps, placeholders) is kept outside
this repo until a channel is actually submitted, at which point the
submitted files become the record.

## The release everything points at

GitHub Releases on [RoftCore/CoreFrame](https://github.com/RoftCore/CoreFrame)
is the canonical channel and the source every other channel downloads from.
A `v*` tag builds on Windows and Linux, boots the Linux artifact under Xvfb
(the release job waits for that smoke test), and publishes exactly:

| Asset | What it is |
|---|---|
| `CoreFrame-Windows.exe` | Single-file portable launcher (x64). First run deploys the host into `Documents\CoreFrame\bin\host`; updating is replacing the exe. No installer, no admin. |
| `CoreFrame-Linux` | Bare x86_64 binary (PyInstaller onefile). Needs the WebKit2GTK runtime from the distro. |
| `CoreFrame-Linux.deb` | Debian 13+ / Ubuntu 24.04+ package: binary in `/opt/coreframe`, `/usr/bin/coreframe` symlink, desktop entry, icon. |
| `SHA256SUMS.txt` | SHA-256 of the assets above, computed from the staged release folder. Every channel manifest pins its hash from this file. |
| `cfview-servo-experimental.zip` | Optional, separate: the patched-Servo viewer. Never bundled, never part of a package-manager channel; users fetch it explicitly from Settings → Engine. |

Release notes are the `CHANGELOG.md` section for the tag. Assets are
immutable once published: a fix is a new tag, never replaced bytes under an
old one, because every channel below pins a hash.

## Channels and status

| Channel | Artifact | Status | What blocks / comes next |
|---|---|---|---|
| GitHub Releases | all of the above | **Live** | — |
| Scoop (own bucket) | `CoreFrame-Windows.exe` | Prepared, not published | Create the bucket repo, fill version + hash from `SHA256SUMS.txt`, test `scoop install` from the local manifest. `checkver`/`autoupdate` then track GitHub releases on their own. |
| WinGet (`RoftCore.CoreFrame`) | `CoreFrame-Windows.exe` as `portable` | Prepared, not submitted | Fill version + `InstallerSha256`, `winget validate`, test install/upgrade/uninstall locally, then PR to `microsoft/winget-pkgs`. Portable means a command alias (`coreframe`), no Start Menu shortcut. |
| AUR (`coreframe-bin`) | `CoreFrame-Linux` + desktop entry + icon | Prepared, not submitted | AUR account + SSH key, fill `pkgver` and the four `sha256sums`, `makepkg -si` on Arch, generate `.SRCINFO`, push. Depends on `webkit2gtk-4.1`, `gtk3`, `glib2`. |
| Flathub (`io.github.RoftCore.CoreFrame`) | built from source | Draft only | See below — this one has real blockers, not just paperwork. |
| Code signing (SignPath Foundation) | `CoreFrame-Windows.exe` | Not applied for | See below. Until then the exe is unsigned and Windows SmartScreen shows "Windows protected your PC" (More info → Run anyway); `SHA256SUMS.txt` is the verification story. |

Nothing in the "prepared" rows is published anywhere yet. Prepared means
the manifest exists, parses, and carries clearly marked placeholders for
the version and hashes of the release it will point at.

## Signing, honestly

The Windows exe is currently **unsigned**. The free route for an
OSI-licensed project is SignPath Foundation, and CoreFrame looks eligible
on paper (GPL-3.0-or-later, public repo, automated GitHub-hosted builds,
already released in the form to be signed). Two things make it more than a
form:

- **The artifact is nested.** `CoreFrame-Windows.exe` is a stub with
  `host.zip` embedded; inside that zip sit the host exe, the UAC helper and
  the extension runner. Signing only the outer stub leaves the binaries
  that actually run unsigned. The signing setup has to sign the inner
  executables before the zip is built and the stub after — multiple
  signing requests, and a workflow restructure so hashes are computed
  after signing, not before.
- **Process requirements**: MFA for every team member on GitHub and
  SignPath, named author/reviewer/approver roles, a public code-signing
  policy section, and a manual approval for each release signing. The
  publisher name users see is "SignPath Foundation", and SmartScreen
  reputation still has to be earned by downloads; a signature is not an
  instant pass.

Order matters: sign first, then submit WinGet/Scoop manifests pointing at
the signed bytes. Submitting first and signing later changes every pinned
hash and forces a manifest update per channel.

## Flathub, honestly

A draft manifest and AppStream metainfo exist, but Flathub is last for a
reason:

- **Build from source, offline.** Flathub does not repackage a PyInstaller
  binary for an open-source app. The manifest must build the Python tree
  with every dependency declared as a pinned, hashed source (the
  `requirements.txt` set, generated with `flatpak-pip-generator`), on the
  current GNOME runtime, for x86_64 and aarch64.
- **The sandbox fights the product.** CoreFrame's point is reaching the
  real machine — processes, files, devices — through extensions. Inside
  Flatpak that reach is exactly what the sandbox removes. A Flathub build
  has to decide, and document, what still works: dashboard, scenes,
  marketplace and `storage`/`network` extensions yes; `system`/`admin`
  reach mostly no. Every broad `finish-args` permission
  (`--filesystem=home`, `--share=network`) will be questioned in review
  and needs a justification tied to a feature.
- **Metadata debt**: screenshots hosted at stable URLs, a release entry per
  version in the metainfo, and the app-id verification against the GitHub
  account. The id, once published, never changes.

None of that is a reason not to do it; it is a reason to do it after the
channels that are pure paperwork.

## Recommended order

1. **SignPath application** — longest lead time, and it changes the bytes
   every other Windows channel pins. Start it first, in parallel with
   everything else.
2. **Scoop bucket** — no external review, `autoupdate` keeps it current,
   and it proves the manifest discipline (version + hash per release) on a
   channel fully under maintainer control.
3. **WinGet** — the Windows channel users actually discover; submit once
   the signed exe exists so the first merged manifest already points at
   signed bytes.
4. **AUR** — one account, one `PKGBUILD`, then a version/hash bump per
   release.
5. **Flathub** — after the source build and the sandbox story are decided.

## Per-release checklist (all channels)

1. Tag `vX.Y.Z`; wait for the release job and its Linux smoke test.
2. Take hashes **only** from the published `SHA256SUMS.txt` — never from a
   local build, which is a different binary.
3. Scoop: nothing if `autoupdate` fired; verify the bucket commit landed.
4. WinGet: new version folder with the three YAML files, updated
   `PackageVersion`, `InstallerUrl`, `InstallerSha256` and release-notes
   URL; PR to `winget-pkgs`.
5. AUR: bump `pkgver`, reset `pkgrel=1`, update `sha256sums`, regenerate
   `.SRCINFO`, push.
6. Flathub (once live): bump the source tag/commit in the manifest and add
   the `<release>` entry to the metainfo; the Flathub repo's update bot
   can propose the manifest half.
7. If signing is live: approve the signing request before publishing the
   release, and verify the signature on a clean machine
   (`Get-AuthenticodeSignature`) before any channel manifest is updated.
