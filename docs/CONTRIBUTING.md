# Contributing to HaramLite (Developer Guide)

## Development requirements

- [Rust & Cargo](https://rustup.rs/) (stable, MSVC toolchain)
- [Node.js](https://nodejs.org/) 24+ and [pnpm](https://pnpm.io/) 10+ (`jsdom@30` and `undici@8` require Node 22+/24+)
- Windows 10/11 (the primary target for the desktop app; `worker/` tests run on Linux/macOS/Windows; `haramtube/` Android tests require JDK 17 + Android SDK)

## Files excluded from Git

The `bin/` and `models/` directories are large and excluded from the repository — fetch them
with pinned SHA-256 verification (`src-tauri/src/repair.rs` + `qa/yt-dlp-manifest.json`):

```bash
pnpm fetch:resources
pnpm verify:resources
```

1. `bin/` ← `ffmpeg.exe` + `ffprobe.exe` + `yt-dlp/` (one-dir distribution verified by `qa/yt-dlp-manifest.json`)
2. `models/` ← `UVR-MDX-NET-Voc_FT.onnx`

> For published releases: the installer bundles both, and the self-repair wizard downloads
> missing or corrupt components from `assets-v1` while verifying their pinned SHA-256 digests.

## Building and running

```bash
pnpm install
pnpm tauri dev          # development (generates tailwind.css via predev)
pnpm build              # frontend build (fetch_redist + tailwind + tsc + vite)
pnpm build:web          # frontend build without fetching redist
pnpm tauri build        # NSIS + MSI installers + signed updater artifacts (latest.json + .sig)
```

- When Tailwind classes change, run `pnpm build:css` or `pnpm build:web`.
- `src/tailwind.css` is generated (gitignored).

## Project structure

```text
src/                  frontend (TypeScript + Vite + Tailwind + Vitest)
src-tauri/src/        Rust backend (GUI + CLI + processing pipeline)
  pipeline.rs         shared processing pipeline (GUI + CLI)
  separator.rs        separation engine (ort / MDX-Net / STFT)
  media.rs            ffprobe/ffmpeg + normalization + encoding
  effects.rs          DSP chain (reverb/delay/EQ/compressor/LUFS/silence trimming)
  yt_dlp.rs           download + verified update (manifest + atomic swap)
  repair.rs           self-repair + pinned SHA-256 manifest (`assets-v1`)
  updater             Tauri signed updater (`plugins.updater.active: true`, `minisign`) + `update_check.rs`
  cuda_runtime.rs     16 pinned CUDA/cuDNN/ORT DLLs
  bridge.rs           Native Messaging host for the browser extension
browser-extension/    MV3 extension (local bridge only — zero network requests)
worker/               Cloudflare Worker + D1 broker (`tg.haramlite.com`) for optional QR Telegram pairing
haramtube/            Android companion app (early release)
qa/                   QA test matrix (`qa/TEST-MATRIX.md`), baselines (`qa/rust-baselines.json`), `qa/yt-dlp-manifest.json`
scripts/              CI guards, SBOM/attestation, resource fetchers (`scripts/lib/rust-const.cjs` shared parsers)
docs/                 GitHub Pages site (haramlite.com) and internal docs
.github/workflows/    ci.yml (`rust-gate`, `ui-gate`, `worker-gate`, `gate`), release.yml, cuda-assets.yml, codeql.yml
```

## A new release — the real path

Signing is **active** for in-app updates through Tauri's `minisign` updater
(`plugins.updater.active: true`, `createUpdaterArtifacts: true`, public key in `updater.key.pub`),
while Windows Authenticode code signing on the installer itself is still deferred until a code-signing
certificate is obtained.

1. Bump the version across the four app files (`package.json` · `src-tauri/tauri.conf.json` ·
   `src-tauri/Cargo.toml` · `src-tauri/Cargo.lock`) and verify with `pnpm versions:check`. The
   browser extension (`browser-extension/manifest.json`) follows an independent release cycle.
2. Write `docs/RELEASE-X.Y.Z.md` and update static fallback version strings in `docs/index.html`
   and `docs/assets/lang.js`.
3. Run the release workflow (`.github/workflows/release.yml`): it enforces pre-build gates
   (`pnpm versions:check`, `pnpm exec tsc --noEmit`, `pnpm test:web`, `pnpm rust:gates`), builds
   with `releaseDraft: true`, verifies `yt-dlp_win.zip` SHA-256 against `qa/yt-dlp-manifest.json`,
   uploads `SHA256SUMS.txt`, `build-info.json`, `sbom.cdx.json`, and `yt-dlp_win.zip`, and
   publishes the draft **last** (`gh release edit <tag> --draft=false`).
4. Keep published release pages concise: one title, 2–4 short bullets, and the verified asset
   digest table. Full details and declared limits live in `docs/RELEASE-X.Y.Z.md`.
5. Required repository secrets for signed updates:
   - `TAURI_SIGNING_PRIVATE_KEY` — contents of `updater.key` (never commit or upload this key).
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` — key passphrase (if set).
   - Generate a key pair with `pnpm tauri signer generate -w updater.key --ci` and commit the
     public key in `plugins.updater.pubkey`.
6. Repair assets (`assets-v1`): `release.yml` uploads `bin/*` and `models/*`, and `cuda-assets.yml`
   verifies each archive's pinned SHA-256 before extraction and uploads the 16 CUDA/cuDNN/ORT DLLs
   plus `cuda-runtime-manifest.json`. Asset digests are pinned in `repair.rs`, `cuda_runtime.rs`,
   and `qa/yt-dlp-manifest.json`; update them together whenever assets change.
7. `SHA256SUMS.txt` must be computed from the **actually published** release files (not local
   build output) and cross-checked against GitHub's `asset.digest` and the text of `SHA256SUMS.txt`.

## The soak rule between releases

- After publishing any release: **no patch release within 7 days** merely for an ordinary field failure.
- If a field failure occurs during the soak: record it in `docs/AUDIT.md` with date, cause, and
  impact, and carry it into the next accumulated release.
- **Exempted immediately** (patched at once and recorded): a security vulnerability · data loss ·
  the application failing to run on a supported configuration.

## Policy (B-1): a published release is not touched

**If a single byte changes in an `EXE`/`MSI`, the version number changes.** Never replace assets
of a published release (`assets-v1` is the sole mutable channel by design), and never move a
published tag with `tag -f` or `push --force`.

## Policy (C-2): every failure ⇒ a permanent test

Every field failure gets a test that fails on the old code, passes after the fix, stays forever,
is linked to its report in a comment, and runs automatically in CI (or is explicitly declared as
a manual substitute in `qa/TEST-MATRIX.md`).

## Architectural notes

- **Dynamic CRT on purpose:** prebuilt ONNX Runtime libraries expect dynamic UCRT (`vc_redist.x64.exe`
  installed by `hooks.nsh`). Do not revert to `+crt-static`.
- **Portable edition constraints:** signed in-app updates (`tauri_plugin_updater`) and AUMID
  notifications rely on installer registration — portable builds degrade gracefully to manual
  release downloads.
- **Watch folder:** periodic scan (60 seconds) complements `notify` events, and the disk guard
  runs before starting work.
- **Browser extension:** Native Messaging only (no HTTP localhost ports); `worker/` is strictly
  an optional QR Telegram pairing broker (`tg.haramlite.com`), never required for core features.
- **SBOM & attestation:** `pnpm build:info` generates `dist/release-metadata/build-info.json` and
  `dist/release-metadata/sbom.cdx.json` (CycloneDX 1.5) covering Cargo crates (`cargo metadata --locked`),
  root npm + `worker/` npm packages (`pnpm-lock.yaml` + `worker/pnpm-lock.yaml`, deduplicated),
  and the four bundled binaries pinned in `src-tauri/src/repair.rs`.

## Gates in CI (split `rust-gate`, `ui-gate`, `worker-gate`)

`.github/workflows/ci.yml` runs three independent jobs plus a lightweight aggregator `gate`:

| Job | Key commands | Purpose |
|---|---|---|
| `rust-gate` | `pnpm fetch:only:guard` · `pnpm rust:gates` · `pnpm rust:mutants --target src-tauri/target` · `cargo fmt --check` · `cargo-deny check` | Rust clippy baseline (target 0 warnings), baseline test counts/names, declared mutants, formatting, dependency advisories/licences. |
| `ui-gate` | `pnpm audit --prod --audit-level=high` · `pnpm build:info` · `pnpm exec tsc --noEmit` · `pnpm build:web` · `pnpm test:web` · `pnpm settings:parity` · `pnpm ext:guard` · `pnpm ext:mutants` · `pnpm versions:check` · `pnpm separation:entry` · `pnpm site:check` · `pnpm site:latest-trust` · `pnpm doc:commands` · `pnpm docs:facts` · `pnpm guards:selfcheck:all` · `pnpm bridge:codes` · `pnpm atomic:guard` · `pnpm ids:guard` · `pnpm icons:guard` · `pnpm notices:fidelity` | Supply-chain audit, metadata/SBOM, frontend build/tests, site and documentation guards, extension sync/mutants, and guard self-checks. |
| `worker-gate` | `pnpm --dir worker run typecheck` · `pnpm --dir worker test` · `pnpm --dir worker audit --prod --audit-level=high` | Managed Telegram broker (`worker/`) types, unit tests, and audit. |

Local full-repo verification:

```bash
pnpm rust:gates
pnpm test:web
pnpm --dir worker run typecheck
pnpm --dir worker test
pnpm site:check
pnpm site:latest-trust
pnpm doc:commands
pnpm docs:facts
pnpm guards:selfcheck:all
pnpm audit --prod --audit-level=high
```

## Protecting `main` and "no force-push"

- Required check: aggregator job `gate` in `.github/workflows/ci.yml`.
- Force-push and branch deletion are blocked on `main`; treat all branches as append-only history.
- Never commit or push without explicit owner approval.

## Quick manual tests

```bash
cargo run --bin HaramLite -- --check
cargo run --bin HaramLite -- --probe <file>
```
