# Deploy - Briareu

Briareu is a desktop app. Nothing is deployed to servers; "shipping" means producing installers. Distribution is not set up yet.

## Environments

| Environment | How | Deploys from | Purpose |
|---|---|---|---|
| Local | `npm run tauri dev` | working tree | Development, hot reload of the frontend |
| Release build | `npm run tauri build` | working tree | Installers: `.deb`, `.rpm`, `.AppImage` (Linux), `.dmg` (macOS), `.msi` / NSIS (Windows) |

## CI

| Workflow | Job | Runs | When |
|---|---|---|---|
| `core.yml` | `quality` | `cargo fmt --check`, clippy and tests for `briareu-core`, `briareu-cli` and the test-only `briareu-fake-agent`, then a check that `src/bindings/` matches the Rust types | PRs and pushes to `main` touching `crates/`, `src/bindings/`, `Cargo.*`, `rust-toolchain.toml`, `.cargo/config.toml` or the workflow |
| `desktop.yml` | `frontend` | `npm run lint`, `typecheck`, `test`, `build` | PRs and pushes to `main` touching the frontend, the shell, the core or the workflow |
| `desktop.yml` | `shell` | On Ubuntu: Tauri system libraries, `cargo fmt --check`, frontend build, clippy, and `tauri build --no-bundle` (the real release configuration, without installers) | same |

Both workflows ignore Markdown files (`!**/*.md`), so a change to docs only, including the `CLAUDE.md` and README files inside the code folders, runs no CI. No artifacts are uploaded and nothing is published.

## Distributing a release

Not set up. When it is: a tag-triggered workflow running `tauri build` on Linux, macOS and Windows runners, with installers attached to a GitHub release, plus a self-contained `briareu` binary per platform for servers and terminals. Code signing (macOS notarization, Windows signing) and the updater plugin are decisions for that time.

Requirements from the principles in `PRD.md`: every installer works offline (on Windows that means embedding the WebView2 runtime), nothing is downloaded at first run, and an update check, if one is ever added, is optional and never blocks the app. Open details are in `OPEN_QUESTIONS.md` ("How are the installers built so they install offline?").

## Secrets and config

None. The app stores no credentials, and CI needs no secrets.

## Rollback

Not applicable until releases exist; then, users reinstall the previous release.

## Monitoring and alerts

None by design: no telemetry (`CONSTRAINTS.md`).

## Infra

None. GitHub Actions only.
