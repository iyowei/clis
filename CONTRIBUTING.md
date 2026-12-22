# Contributing to clis

**English** | [中文](CONTRIBUTING.zh-CN.md)

Thanks for taking the time to contribute. Bug reports, feature requests, documentation fixes, and pull requests are all welcome.

Everyone taking part in this project is covered by the [Code of Conduct](CODE_OF_CONDUCT.md).

## Ways to contribute

- Report a bug: open an issue with the bug report form.
- Request a feature: open an issue with the feature request form.
- Send a change: open a pull request. For anything beyond a small fix, open an issue first, so the approach can be settled before work starts.
- Report a security problem: do not open a public issue; follow [SECURITY.md](SECURITY.md).

Look for issues labeled `good first issue` to get started.

## Repository layout

The repository is a monorepo whose packages live under `packages/`:

- `packages/create-clis`: the collection scaffolding generator, published as `create-clis`.
- `packages/sweep-cli`: the `sweep` multi-toolchain workspace cleaner CLI, published as `@iyowei/sweep-cli`.
- `packages/sweep`: the programmable API behind `sweep`, published as `@iyowei/sweep`.
- `packages/codd-cli`: the `codd` MongoDB 9.0 provisioning CLI, published as `@iyowei/codd-cli`.
- `packages/codd`: the programmable API and template asset package behind `codd`, published as `@iyowei/codd`.
- `packages/fan-cli`: the `fan` Apple Silicon / Mac fan control CLI, published as `@iyowei/fan-cli`.
- `packages/fan`: the programmable API behind `fan`, published as `@iyowei/fan`.
- `packages/wake-cli`: the `wake` subnet-aware Wake-on-LAN & SSH relay CLI, published as `@iyowei/wake-cli`.
- `packages/wake`: the programmable API behind `wake`, published as `@iyowei/wake`.
- `packages/rim-cli`: the `rim` all-in-one black-box website audit & release gate CLI, published as `@iyowei/rim-cli`.
- `packages/rim`: the programmable API behind `rim`, published as `@iyowei/rim`.
- `packages/doze-cli`: the `doze` cross-OS remote sleep CLI via SSH (Windows / Linux / macOS), `@iyowei/doze-cli` (pending first npm release, `private: true`).
- `packages/doze`: the programmable API behind `doze`, `@iyowei/doze` (pending first npm release, `private: true`).
- `packages/redd-cli`: the `redd` template-driven Redis 8 provisioning CLI (Podman / K8s Helm), published as `@iyowei/redd-cli`.
- `packages/redd`: the programmable API and template asset package behind `redd`, published as `@iyowei/redd`.
- `packages/rig-cli`: the `rig` CLI, Server engineering & container readiness gate (12-Factor, container, compose, stack), `@iyowei/rig-cli` (pending first npm release, `private: true`).
- `packages/rig`: the programmable API behind `rig`, `@iyowei/rig` (pending first npm release, `private: true`).
- `packages/reel-cli`: the `reel` CLI, HD terminal demo video & GIF renderer (VHS, 1080p, centered frame), `@iyowei/reel-cli` (pending first npm release, `private: true`).
- `packages/reel`: the programmable API behind `reel`, `@iyowei/reel` (pending first npm release, `private: true`).
- `packages/slim-cli`: the `slim` CLI, Lossless-first image compressor (PNG, JPEG, AVIF, WebP), `@iyowei/slim-cli` (pending first npm release, `private: true`).
- `packages/slim`: the programmable API behind `slim`, `@iyowei/slim` (pending first npm release, `private: true`).
- `packages/taut-cli`: the `taut` CLI, Code & runtime hygiene gate (zero dead code, memory, zero-copy, artifacts), `@iyowei/taut-cli` (pending first npm release, `private: true`).
- `packages/taut`: the programmable API behind `taut`, `@iyowei/taut` (pending first npm release, `private: true`).
- `packages/msh`: the `msh` pure-Rust native CLI, Pure-Rust 3D mesh repair, manifold/wall audit, BVH SDF & scan metrology CLI (pending first release, `publish = false`).
- `packages/mech`: the `mech` pure-Rust native CLI, Pure-Rust mechanical tolerance stackup, kinematics, retention & section FEA CLI (pending first release, `publish = false`).
- `packages/cli-updater`: zero-dependency cross-package-manager self-update and uninstall engine bundled into every CLI's `update` and `uninstall` subcommands (`@iyowei/cli-updater`, internal shared library, `private: true`).
- `packages/cli-i18n`: zero-dependency bilingual (`zh` / `en`) locale resolution, OS UI language detection, and shared help visual primitives (`@iyowei/cli-i18n`, internal shared library, `private: true`).
- `packages/cli-tty`: zero-dependency terminal display width, color capability, ANSI SGR styling, and Braille spinner primitives (`@iyowei/cli-tty`, internal shared library, `private: true`).

turbo orchestrates the build, typecheck, and test tasks across all workspace packages. The code treats bun and node as first-class runtimes (bun when available, node otherwise, identical behavior), runs on Windows, macOS, and Linux, and keeps runtime dependencies minimal (zero third-party runtime dependencies for `sweep`, `codd`, `fan`, `wake`, `doze`, and `redd`; `prettier` and `@trivago/prettier-plugin-sort-imports` only for `create-clis` scaffold formatting; pinned `lighthouse` and `axe-core` for `rim` so browser and WCAG audits work out of the box).

## Development setup

Prerequisites: bun and node.

- bun is the development toolchain and package manager; the repository pins its version through `packageManager`.
- `node`, >= 22.18.0, is required as well. The test suite runs against both runtimes, and a runtime that is not installed is skipped silently, so a one-runtime setup leaves half of that suite unexercised.
- Recompiling `@iyowei/fan`'s native C helper (`packages/fan/native/*.c` via `bun packages/fan/scripts/build-native.ts`) requires macOS with Apple `clang` (`IOKit`/`CoreFoundation`); Linux and Windows contributors can still install, typecheck, and run all pure-JS/TS tests and SHA-256 integrity verification (`--verify`).
- A few housekeeping files ride along: `.nvmrc` pins the node major for version managers, `.mailmap` canonicalizes commit identities, `.gitattributes` enforces LF line endings in the repository, and `.vscode/` carries the shared editor setup (launch configurations, tasks, and recommended extensions).

```shell
# Install dependencies; in a clone this also installs the git hooks (lefthook)
bun install
```

The hooks check code on the way in (pre-commit: `bun run typecheck` when JS/TS files are staged, `bun fmt` and `oxlint` over staged files, and C11 `clang-format` over `packages/fan/native/` when `.c`/`.h` files are staged on macOS) and re-run the full checks before a push (pre-push runs `bun scripts/ci.ts`, the single source of the gate list covering build, typecheck, dual-runtime tests, install smoke tests, CLI/tool/C contracts, and doc/repo hygiene gates). Where lefthook is not installed, the hook chain falls back to a pinned version fetched through bunx. Configuration: [lefthook.yml](lefthook.yml).

The repository's `.gitignore` is generated by fast-gitignore (`fgi`) from `.gitignorerc.json`; do not edit it by hand. Add new rules to the config's `custom` array, then re-run `fgi` at the repository root (it reads the preset and regenerates `.gitignore` wholesale).

## Common commands

Run from the repository root:

```shell
# Type check (bun check across workspace packages via turbo, plus root scripts/)
bun run typecheck

# Lint (oxlint); `bun run lint:fix` applies the automatic fixes
bun run lint

# Format (bun fmt) and native C11 format/static analysis (`packages/fan/native/`)
bun run format
bun run lint:c
bun run format:c

# Fast single-package test loop during development
bun test packages/<pkg>

# Full test suite: contracts, robustness, dual-runtime e2e, smoke tests, and root scripts
bun run test

# Sync single-source tool installers from tools.manifest.json, or scaffold a new tool
bun run sync:tools
bun run new:tool <name>

# Run the complete CI gate locally
bun run ci

# Build all packages: API bundles + type declarations, CLI single-file artifacts + manifests, and template assets
bun run build
```

The [development guide](docs/development.md) covers release gates, cross-platform checks, and runtime details. Note on language: user-facing package READMEs and every CLI interface support both English and Chinese (`--lang en` / `--lang zh`), while internal engineering docs and commit messages are written in Chinese; issues and pull requests in English are always welcome.

## Dual-runtime discipline

Behavior must be identical on bun and node; a change that works on only one of them is not done:

- `bun run test` registers dual-runtime e2e cases for each runtime installed on the machine; a missing runtime skips silently, so install both `bun` and `node >= 22.18.0` to exercise both sides locally.
- Run `bun run ci` before opening a pull request to verify build, typecheck, tests, install smoke tests, and all static/CLI contract gates in one command.

To try a CLI directly while working on it, run it from source with bun, or on node after building workspace packages:

```shell
# Run the CLI directly from source on bun
bun packages/sweep-cli/src/cli.ts

# Run on node (run `bun run build` first so workspace API dist/ artifacts are up to date)
bun run build && node packages/sweep-cli/src/cli.ts
```

## Commits

- Use a Conventional Commits type prefix (`feat`, `fix`, `chore`, `test`, `refactor`,...) with a short description; the existing history writes descriptions in Chinese.
- Keep each commit to a single topic, and split unrelated changes into separate commits.
- Breaking changes must carry both markers: the `!` after the type (`feat!: ...`) drives the version bump, and an English `BREAKING CHANGE: <description>` footer is what the release-notes generator recognizes. A `!` commit without a recognizable footer is dropped from the generated CHANGELOG entirely (verified 2026-09-30).
- No hook enforces the message format here; the lefthook hooks enforce typecheck, lint, and formatting.

## Pull requests

- Fill in the pull request template and keep the pull request focused on one topic.
- Link the issue it addresses; for larger changes, that issue is where the approach was discussed.
- CI runs the full check suite on every pull request: build, typecheck, tests, lint, formatting, and repo governance gates on Ubuntu (`verify`), plus OS compatibility suites on Windows (`verify-windows`) and macOS (`verify-macos`, including native C11 checks).
- Do not bump versions or edit changelogs; releases are automated from `main` (semantic-release, behind a maintainer approval gate).

## Documentation

Engineering docs follow a two-tier layout (see [docs/README.md](docs/README.md) and [ADR 0019](docs/adrs/0019-two-tier-package-owned-docs.md)): repository-wide governance and scaffolding docs live under `docs/`, while each tool's product designs and ADRs live under its main package `packages/<pkg>/docs/`. Register new documents in their corresponding index (`docs/README.md`, `docs/designs/README.md`, `docs/adrs/README.md`, or `packages/<pkg>/docs/README.md`); orphan documents are not accepted. If a change alters behavior or a documented contract, update the matching document in the same pull request.

## Questions

Open an issue, or mention @iyowei in an existing thread.
