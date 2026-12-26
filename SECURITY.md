# Security Policy — HaramLite

## Supported versions

| Component | Supported | Notes |
|---|---|---|
| Desktop app (`0.4.x`) | Supported | Active signed in-app updater (`minisign`); previous minor lines (`< 0.4.0`) receive no backported fixes. |
| Browser extension (`1.1.x`) | Supported | Independent release cycle (`browser-extension/manifest.json`). |
| Managed Telegram broker (`worker/`, `tg.haramlite.com`) | Supported | Live Cloudflare Workers + D1 deployment (`worker/`). |
| HaramTube Android (`haramtube/`) | Early release (best-effort) | Initial Samsung/Snapdragon release; reports welcome. |

## Reporting a vulnerability (private channel)

Use GitHub's **private vulnerability reporting** — the official private channel for this
repository. There is no dedicated security email:

<https://github.com/SMSMy/HaramLite/security/advisories/new>

- **Do not open a public issue for a security vulnerability.** Public issues are for bugs
  and suggestions only: <https://github.com/SMSMy/HaramLite/issues/new>.
- If the private reporting button is not available to you (the feature is enabled from the
  repository settings), open an issue **with no technical details** asking for a private
  channel, and we will open one with you.
- Never attach to any public report: a Telegram bot token, managed rotate token
  (`telegram_rotate_token`), `api_hash`, the `updater.key` private signing key, or any
  key/secret — and no unredacted logs (`logs/`).

## What matters to us (scope)

HaramLite is a local-first desktop application for Windows with companion browser extension,
Android app, and a small optional Cloudflare Worker broker. Our priorities:

- **Active signed in-app updater (`tauri_plugin_updater`)**: `minisign` signature
  verification against `updater.key.pub`, `latest.json` / `.sig` integrity, and preventing
  an unsigned or downgraded update artifact from replacing installed binaries.
- **The self-repair and download path (`assets-v1` and CUDA)**: SHA-256 verification of
  bundled binaries, `yt-dlp` archive manifest (`qa/yt-dlp-manifest.json`), and the CUDA
  manifest/pinned DLL digests — any bypass of verification, path traversal, or write outside
  the install directory.
- **User secrets**: DPAPI encryption (and redaction from logs/errors) of the Telegram bot
  token, managed rotate token (`telegram_rotate_token`), and `api_hash`.
- **The browser bridge (Native Messaging)**: `allowed_origins`, request-directory
  boundaries, message size caps, and preventing browser-supplied payloads from executing
  beyond declared commands.
- **Command injection** in `ffmpeg`/`ffprobe`/`yt-dlp` arguments or in file paths.
- **Managed Telegram broker (`worker/`, `tg.haramlite.com`)**: Cloudflare Workers + D1
  webhook secret verification, AES-256-GCM transient payload encryption with per-row AAD,
  atomic rotation lease/ack logic, and token revocation.
- **HaramTube Android (`haramtube/`)**: local audio/DSP processing, file-handling bounds,
  and release signing integrity.
- **Website (`docs/`) and repository guards (`scripts/`) / supply-chain workflows (`.github/`)**:
  note that publishing a public issue for a docs/website security defect is acceptable unless
  it exposes a user-impacting bypass.

## What we ask for in a report

- A description of the vulnerability and its practical impact, plus reproduction steps.
- The component and version (Settings → About for the desktop app; `chrome://extensions` for
  the extension; `worker/` commit for the broker; HaramTube build version for Android) and
  your operating system.
- Any evidence (screenshot / redacted log) that helps confirm it.

## Out of scope

- Vulnerabilities in third-party components themselves (**FFmpeg** · **yt-dlp** ·
  **ONNX Runtime** · the UVR model · Cloudflare platform services) — report those upstream;
  a notice is enough for us to update the version. The component and licence list is in
  [`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md).
- Anything that already requires administrator rights on the machine, or an already
  compromised machine.
- Automated reports with no reproduction steps (generic scanners).

## What we commit to

We make a reasonable effort to confirm and respond, **we do not commit to a contractual
timeline**, and we run no bounty programme: this is a small project. We will credit the
reporter in the release notes if they wish, and will let you know when a fix lands — before
release when possible.
