# clis

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](README.zh-CN.md)

A monorepo of command-line tools for day-to-day engineering workflows and deterministic execution by AI agents. Standalone tools default to a symmetric pair — a programmable API package (`@iyowei/<name>`) and a thin CLI package (`@iyowei/<name>-cli`) — alongside the public `create-clis` repository scaffolder. All packages live under `packages/`, with docs starting from each package's `README.md`.

## Why CLIs

This repo started as a place to keep small utilities for repetitive daily tasks. The more I worked with AI coding agents, the clearer one boundary became: language models are good at reasoning, breaking down problems, and drafting plans, but I do not want a probabilistic model improvising on actions that have to be exact, like deleting files, generating configs, or controlling hardware. Those jobs need a deterministic layer with hard guardrails.

In practice, this feels a lot like putting AI as a natural-language layer on top of Apple's `osascript`. Instead of writing walls of prompts to micromanage every step, or wrapping every tool in a long-running MCP server, I put the deterministic work into solid CLIs and add just a thin slice of Skills on top. That pushes AI cleanly up to the natural-language control layer, and it works remarkably well. It pays off on overhead too: loading a stack of MCP tool schemas into every turn burns context tokens whether the model calls them or not, and gives me extra background servers to babysit. With a CLI, an agent just runs `--help` when it actually needs a tool. Just as important, humans and agents share the exact same interface: I can read what the model ran, replay it verbatim, or drop it straight into a shell script or CI job instead of maintaining a separate black-box protocol for AI.

Safety is the main reason. Telling a model in a prompt to be careful is never enough on its own, so I enforce the hard limits in code. Take `sweep`, for instance: before touching disk it checks project anchors, refuses symlinks, defaults to a dry preview until `--yes` is passed, and never silently falls back from OS trash to permanent deletion on failure. Every other tool in this repo follows the same line: native bilingual output (`zh` / `en`), structured `--json` payloads, and uniform errors guarded by `lint:cli`. Leave probabilistic reasoning to the AI, and hand deterministic execution to the CLI.

## Packages

See each package's README for installation and usage.

- **`create-clis`**: repository scaffolder that turns this repo's skeleton snapshot into a standalone clis collection; usage lives in its [README](packages/create-clis/README.md).
- **`@iyowei/sweep-cli`**: the `sweep` CLI for anchor-verified build artifact and cache cleanup across multiple toolchains; install and usage live in its [README](packages/sweep-cli/README.md) (API: [`@iyowei/sweep`](packages/sweep/README.md)).
- **`@iyowei/codd-cli`**: the `codd` CLI for generating MongoDB 9.0 deployment bundles targeting Podman and Kubernetes; install and usage live in its [README](packages/codd-cli/README.md) (API: [`@iyowei/codd`](packages/codd/README.md)).
- **`@iyowei/fan-cli`**: the `fan` CLI for reading and manually controlling Mac fan speeds via AppleSMC (with reboot and wake persistence); install and usage live in its [README](packages/fan-cli/README.md) (API: [`@iyowei/fan`](packages/fan/README.md)).
- **`@iyowei/wake-cli`**: the `wake` CLI for subnet-aware Wake-on-LAN and ordered SSH relay failover; install and usage live in its [README](packages/wake-cli/README.md) (API: [`@iyowei/wake`](packages/wake/README.md)).
- **`@iyowei/rim-cli`**: the `rim` CLI for all-in-one black-box website audits and release gates (protocol, security/TLS, Lighthouse performance, links/a11y/smoke, and guarded load); install and usage live in its [README](packages/rim-cli/README.md) (API: [`@iyowei/rim`](packages/rim/README.md)).
- **`@iyowei/doze-cli`**: the `doze` cross-OS remote sleep CLI via SSH (Windows / Linux / macOS; currently `0.1.0`, `private: true` pending first npm release); setup and usage live in its [README](packages/doze-cli/README.md) (API: [`@iyowei/doze`](packages/doze/README.md)).
- **`@iyowei/watermark-cli`**: High-performance image watermarking CLI powered by libvips; install and usage live in its [README](packages/watermark-cli/README.md) (API: [`@iyowei/watermark`](packages/watermark/README.md)).
- **`@iyowei/redd-cli`**: the `redd` CLI for template-driven Redis 8 provisioning targeting Podman and Kubernetes; install and usage live in its [README](packages/redd-cli/README.md) (API: [`@iyowei/redd`](packages/redd/README.md)).
- **`@iyowei/rig-cli`**: the `rig` CLI, Server engineering & container readiness gate (12-Factor, container, compose, stack) (currently `0.1.0`, `private: true` pending first npm release); setup and usage live in its [README](packages/rig-cli/README.md) (API: [`@iyowei/rig`](packages/rig/README.md)).
- **`@iyowei/reel-cli`**: the `reel` CLI, HD terminal demo video & GIF renderer (VHS, 1080p, centered frame) (currently `0.1.0`, `private: true` pending first npm release); setup and usage live in its [README](packages/reel-cli/README.md) (API: [`@iyowei/reel`](packages/reel/README.md)).
- **`@iyowei/slim-cli`**: the `slim` CLI, Lossless-first image compressor (PNG, JPEG, AVIF, WebP) (currently `0.1.0`, `private: true` pending first npm release); setup and usage live in its [README](packages/slim-cli/README.md) (API: [`@iyowei/slim`](packages/slim/README.md)).
- **`@iyowei/taut-cli`**: the `taut` CLI, Code & runtime hygiene gate (zero dead code, memory, zero-copy, artifacts) (currently `0.1.0`, `private: true` pending first npm release); setup and usage live in its [README](packages/taut-cli/README.md) (API: [`@iyowei/taut`](packages/taut/README.md)).
- **`m3f`** (pure Rust, `packages/m3f`, `publish = false`): deterministic 3MF / FDM slicing auditor, closed-form physics solver, and print preflight CLI (`#![forbid(unsafe_code)]`, zero Python / `lib3mf` runtime dependencies; optional Stage-2 Bambu Studio CLI G-code & roundtrip audit); setup and usage live in its [README](packages/m3f/README.md).
- **`msh`**: the `msh` pure-Rust native CLI, Pure-Rust 3D mesh repair, manifold/wall audit, BVH SDF & scan metrology CLI (currently `0.1.0`, `publish = false` pending first release); setup and usage live in its [README](packages/msh/README.md).
- **`mech`**: the `mech` pure-Rust native CLI, Pure-Rust mechanical tolerance stackup, kinematics, retention & section FEA CLI (currently `0.1.0`, `publish = false` pending first release); setup and usage live in its [README](packages/mech/README.md).

## Ground Rules I Stick To

After writing a few of these tools, I settled on six habits I try not to break:

1. **Built for both humans and agents**: every mutation has non-interactive flags (like `--yes`) and refuses to hang without a TTY; risky actions preview or `--dry-run` by default with guardrails enforced in code; every CLI supports `--json` and structured `stderr` errors (`{ ok: false, error: { code, message } }`) backed by a matching `@iyowei/<name>` API package.
2. **Follow [clig.dev](https://clig.dev) instincts**: `stdout` carries real data, `stderr` carries errors and spinners; `-h` / `--help` works anywhere with copyable examples; errors tell you what broke and what to run next.
3. **Respect old-school conventions (POSIX / GNU)**: predictable short flags (`-h` / `-V`), `kebab-case` long flags, `--` to stop option parsing, and boring exit codes (`0` / `1` / `130`).
4. **Honor `NO_COLOR` ([no-color.org](https://no-color.org))**: non-empty `NO_COLOR` disables ANSI colors (and `TERM=dumb` or piped streams fall back to plain text), while `✓` / `!` / `✗` markers carry status without relying on color alone.
5. **Keep `$HOME` tidy (XDG)**: configs stay under `~/.config/<tool>/` and private runtimes under `~/.local/share/clis/runtime` (`%APPDATA%` / `%LOCALAPPDATA%` on Windows) — no stray dotfiles in `~`.
6. **Keep logic out of the shell (12-Factor CLI)**: domain code stays pure in `@iyowei/<name>`, while `@iyowei/<name>-cli` only handles flags and rendering; default output stays quiet, and config precedence is always `flags > <TOOL>_* env > CLIS_* env > persisted config > defaults`.

## Documentation

- [Engineering documentation index](docs/README.md): repository governance, scaffolding design, and the index to every doc
- [Development guide](docs/development.md): local setup, common commands, dual-runtime checks, and releases

Tool-specific design docs and ADRs live next to each package under `packages/<pkg>/docs/`, and are also linked from the index above.
