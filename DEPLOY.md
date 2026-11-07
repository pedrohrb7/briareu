# Deploy - Orquestra

Orquestra is a desktop app. Nothing is deployed to servers; "shipping" means producing installers. Distribution is not set up yet.

## Environments

| Environment | How | Deploys from | Purpose |
|---|---|---|---|
| Local | `npm run tauri dev` | working tree | Development, hot reload of the frontend |
| Release build | `npm run tauri build` | working tree | Installers: `.deb`, `.rpm`, `.AppImage` (Linux), `.dmg` (macOS), `.msi` / NSIS (Windows) |

## CI

| Workflow | Job | Runs | When |
|---|---|---|---|
| `core.yml` | `quality` | `cargo fmt --check`, clippy and tests for `orquestra-core` and `orquestra-cli` | PRs and pushes to `main` touching `crates/`, `Cargo.*` or the workflow |
| `desktop.yml` | `frontend` | `npm run lint`, `typecheck`, `test`, `build` | PRs and pushes to `main` touching the frontend, the shell, the core or the workflow |
| `desktop.yml` | `shell` | On Ubuntu: Tauri system libraries, `cargo fmt --check`, frontend build, clippy, and `tauri build --no-bundle` (the real release configuration, without installers) | same |

No artifacts are uploaded and nothing is published.

## Distributing a release

Not set up. When it is: a tag-triggered workflow running `tauri build` on Linux, macOS and Windows runners, with installers attached to a GitHub release. Code signing (macOS notarization, Windows signing) and the updater plugin are decisions for that time.

## Secrets and config

None. The app stores no credentials, and CI needs no secrets.

## Rollback

Not applicable until releases exist; then, users reinstall the previous release.

## Monitoring and alerts

None by design: no telemetry (`CONSTRAINTS.md`).

## Infra

None. GitHub Actions only.
