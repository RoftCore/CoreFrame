# Security policy

CoreFrame runs extensions as **real OS processes** and exposes a **local HTTP API**
on `127.0.0.1:8420`, so a bug here can mean code execution, not just a wrong
screen. Reports are welcome and taken seriously.

## Supported versions

| Version | Supported |
| ------- | --------- |
| 1.2.x (latest release) | ✅ |
| older releases | ❌ — update first, the fix only ships forward |

## How to report a vulnerability

**Do not open a public issue.** Use GitHub's private advisory flow:

1. Go to the [Security tab](https://github.com/RoftCore/CoreFrame/security) of the
   repository.
2. Click **Report a vulnerability**.
3. Describe the impact, the affected version (`GET /api/health` reports it) and the
   steps to reproduce. A proof of concept helps more than a paragraph.

That flow keeps the report private between you and the maintainer until a fix is
published, and it gives us one place to coordinate the disclosure date.

If you cannot use GitHub advisories, open a **public issue that says only**
"security report, please provide a private channel" — without details — and we
will move the conversation somewhere private.

## What counts as a vulnerability

- The API answering a request it should have rejected: a missing token check, a
  `Host` that is not local (DNS rebinding), a path that escapes the extension
  directory, a market/link field that reaches an internal address.
- An extension reaching **beyond its declared permissions**: files outside its
  data directory, network when it did not ask for it, spawning processes at a
  level that forbids it, reading another extension's data.
- The permission prompt being bypassable: installing or starting an extension
  level 3+ without consent.
- The marketplace installing something other than what the registry described
  (payload swap, zip-slip, unsigned update over a signed one).
- Secrets leaking into logs, crash dumps or the release assets.

## What is *not* a vulnerability

- **An extension you chose to install running code.** That is the product: level
  0–5 permissions are the boundary, and the consent modal names the level. Read
  the manifest before you install.
- **A malicious extension you wrote yourself** doing what its manifest declares.
- Local processes reading the token from `GET /api/token`. The token protects the
  API from the network, not from your own user session.
- Denial of service from your own machine to your own loopback interface.
- Issues that require an already-compromised admin account.

## What to expect

This is a single-maintainer project, so timelines are best-effort, not a SLA:

- Acknowledgement within **7 days**.
- An assessment (confirmed / not a vulnerability / needs more info) within **14 days**.
- Fixes ship in the next patch release, with credit if you want it.
- No bug bounty: there is no money in this project, only a changelog entry and
  a thank-you.

## Hardening you can do today

- Keep the app on the latest release; the API `Host` allowlist and the extension
  isolation fixes land in patch releases.
- Run only extensions whose manifest you have read. `permissions.level` is not
  decoration.
- Download from the [Releases](https://github.com/RoftCore/CoreFrame/releases) page
  and verify `SHA256SUMS.txt`; the Windows executable is not code-signed.
