# msh

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/msh/README.zh-CN.md)

Pure-Rust 3D mesh repair, manifold/wall audit, BVH SDF & scan metrology CLI (100% pure Rust native binary, zero external runtime dependencies).

## Installation

### 1. Homebrew

```shell
brew install iyowei/tap/msh
```

### 2. One-Click Native Binary Installer

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/msh/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/msh/install.ps1 | iex
```

### 3. From Source

Requires Rust 1.85+:

```shell
cargo build --release -p msh
```

## Quick Start

```shell
# Inspect runtime health, CPU cores, and bounded cache state
msh doctor
msh doctor --json

# Audit STL watertight manifold, overhang area, and 3D BVH wall thickness
msh inspect part.stl --overhang --json
msh wall part.stl --json

# Check exact dual-BVH clearance between two meshes and repair noisy scans
msh clearance part_a.stl part_b.stl --threshold 0.2 --json
msh repair raw_scan.stl -o clean.stl --inpaint --fair --json

# Query exact BVH SDF / 6-DOF Best-Fit or run persistent binary RPC server
msh sdf ref.stl -i points.json --bestfit --json
msh serve -j 0

# Tune cache expiration (default: 7d TTL, 256 MB cap)
msh cache
msh cache ttl 14d
msh cache clean
```

## Environment Variables

| Variable           | Effect                                                |
| ------------------ | ----------------------------------------------------- |
| `MSH_LANG`         | Language override (`zh`, `en`, `system`)              |
| `MSH_CACHE_DIR`    | Override local cache directory                        |
| `MSH_CACHE_TTL`    | Override cache expiration (e.g. `12h`, `7d`, `never`) |
| `MSH_CACHE_MAX_MB` | Override cache max size in MB                         |
| `NO_COLOR`         | Disable ANSI terminal colors                          |

## Exit Codes

| Code  | Meaning                              |
| ----- | ------------------------------------ |
| `0`   | Command succeeded                    |
| `1`   | Execution error or invalid arguments |
| `130` | Interrupted by `SIGINT`              |
