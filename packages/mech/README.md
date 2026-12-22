# mech

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/mech/README.zh-CN.md)

Pure-Rust mechanical tolerance stackup, kinematics, retention & section FEA CLI (100% pure Rust native binary, zero external runtime dependencies).

## Installation

### 1. Homebrew

```shell
brew install iyowei/tap/mech
```

### 2. One-Click Native Binary Installer

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/mech/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/mech/install.ps1 | iex
```

### 3. From Source

Requires Rust 1.85+:

```shell
cargo build --release -p mech
```

## Quick Start

```shell
# Inspect runtime health, CPU cores, and bounded cache state
mech doctor
mech doctor --json

# Tolerance stackup (linear WC/RSS, Monte Carlo, GUM measurement TUR)
mech tolerance stackup -i stackup.json --json
mech tolerance montecarlo -i mc.json -j 0 --json
mech tolerance uncertainty -i gage.json --json

# 3-2-1 kinematics DOF / poka-yoke, fastener/creep/drop26 retention & 2D section FEA
mech kinematics dof -i locators.json --json
mech retention fastener -i insert.json --json
mech fea section -i section.json --json

# Tune cache expiration (default: 7d TTL, 256 MB cap)
mech cache
mech cache ttl 14d
mech cache clean
```

## Environment Variables

| Variable            | Effect                                                |
| ------------------- | ----------------------------------------------------- |
| `MECH_LANG`         | Language override (`zh`, `en`, `system`)              |
| `MECH_CACHE_DIR`    | Override local cache directory                        |
| `MECH_CACHE_TTL`    | Override cache expiration (e.g. `12h`, `7d`, `never`) |
| `MECH_CACHE_MAX_MB` | Override cache max size in MB                         |
| `NO_COLOR`          | Disable ANSI terminal colors                          |

## Exit Codes

| Code  | Meaning                              |
| ----- | ------------------------------------ |
| `0`   | Command succeeded                    |
| `1`   | Execution error or invalid arguments |
| `130` | Interrupted by `SIGINT`              |
