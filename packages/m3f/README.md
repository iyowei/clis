# m3f

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/m3f/README.zh-CN.md)

Deterministic 3MF / FDM slicing auditor, closed-form physics solver, and print preflight CLI written in 100% pure Rust (`#![forbid(unsafe_code)]`).

Evaluates 34 engineering gate families (160+ deterministic sub-gates), 3MF Core 1.3 + Production + OPC + mesh manifold integrity, closed-form FDM thermal/rheology/warping/tipping/interlayer-adhesion physics, Track 2 universal preflight with shop-floor drying & calibration ledgers, and optional Stage-2 real Bambu Studio CLI G-code & config roundtrip auditing with identical behavior across macOS, Linux, and Windows.

## Tiered Dependencies

| Capability Tier             | Subcommands                                                                                               | External Dependencies                                                                             | Failure Policy                                                                 |
| --------------------------- | --------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| **Tier 1 (Core Engine)**    | `audit` (static & Track 2), `interop`, `solve`, `record`, `materials`, `doctor`, `lang`, `receipt verify` | **None** (100% pure Rust, zero Python, zero Node/Bun, zero C++ `lib3mf`, zero third-party dylibs) | Always ready on macOS, Linux, and Windows                                      |
| **Tier 2 (Stage-2 Slicer)** | `audit --with-cli`, `roundtrip`, `receipt verify --check-slicer-version`                                  | **Bambu Studio CLI** (`bambu-studio` / `BambuStudio`)                                             | Strict fail-closed (`SLICER_NOT_FOUND`, exit code `4`, never silently skipped) |

Run `m3f doctor` (or `m3f doctor --json`) anytime to inspect Tier 1 status, cache/config paths, and Tier 2 Bambu Studio CLI readiness.

## Installation

### 1. Homebrew (macOS / Linux)

Homebrew core/tap formulas cannot declare `depends_on cask:` (Homebrew explicitly forbids formula-to-cask dependencies). Therefore `m3f` ships with a `caveats` notice, a built-in `m3f doctor` readiness check, and a bundled [Brewfile](https://github.com/iyowei/clis/blob/main/packages/m3f/Brewfile) declaring both `brew "iyowei/tap/m3f"` and `cask "bambu-studio"` for one-command macOS installation:

```shell
# One-step macOS install of m3f + optional Stage-2 Bambu Studio CLI
brew bundle --file=packages/m3f/Brewfile

# Or install separately:
brew install iyowei/tap/m3f
brew install --cask bambu-studio
```

### 2. One-Click Native Binary Installer (macOS / Linux / Windows)

Downloads and SHA-256 verifies the pure-Rust native binary directly (zero Bun / Node / Python runtime installed or required):

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/m3f/install.sh | sh

# Offline tarball with SHA-256 verification
sh packages/m3f/install.sh --from-tarball ./m3f-0.1.0-aarch64-apple-darwin.tar.gz --tarball-sha256 <sha256>
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/m3f/install.ps1 | iex
```

### 3. From Source (macOS / Linux / Windows)

Requires Rust (`cargo` / `rustc` 1.85+):

```shell
cd "<your clone>/clis"
cargo build --release -p m3f
```

- **macOS / Linux**: copy or symlink `target/release/m3f` into `~/.local/bin/m3f` (verify via `m3f doctor`).
- **Windows (PowerShell)**: copy `target\release\m3f.exe` to a directory on `PATH` and verify via `m3f doctor`.

### 4. Installing Bambu Studio CLI for Tier 2

- **macOS**: `brew install --cask bambu-studio` (default probe path: `/Applications/BambuStudio.app/Contents/MacOS/BambuStudio`).
- **Linux**: install Bambu Studio AppImage or native package and add `bambu-studio` to `PATH`, or point `M3F_SLICER_BIN` to the executable.
- **Windows**: install Bambu Studio to `C:\Program Files\Bambu Studio\bambu-studio.exe` (auto-discovered) or set `M3F_SLICER_BIN`.

## Quick Start

```shell
# 1. Check runtime and Stage-2 Bambu Studio CLI readiness
m3f doctor
m3f doctor --json

# 2. Validate 3MF Core 1.3 + Production + OPC + watertight mesh manifold
m3f interop model.bambu.3mf --json

# 3. Track 2 universal preflight (interactive prerequisite ledger + offline ambient)
m3f audit model.bambu.3mf --offline --json

# 4. Record filament drying, flow/PA calibration, and enclosure state
m3f record --context print_readiness.json \
  --dry bambu_petg_cf --dry-temp 65 --dry-hours 12 --sealed \
  --calibration bambu_petg_cf --material-type PETG-CF \
  --flow 0.95 --pa-k 0.027 --nozzle-temp 255 --mvs 11.5 --verified-physical \
  --enclosure enclosed_exhaust_100 --nozzle-hrc 60

# 5. Track 1 strict production audit (Stage-1 static or Stage-2 real CLI slicing)
m3f audit model.bambu.3mf --track production --profile precision_cf --offline --json
m3f audit model.bambu.3mf --track production --package bicycle-fork-bracket --with-cli --write-receipt slice_audit.json --json

# 6. Verify a Stage-2 slice_audit.json receipt
m3f receipt verify model.bambu.3mf slice_audit.json --json

# 7. Evaluate closed-form FDM physics solvers
m3f solve initial-layer-flow --material PETG-CF --bed-type "Engineering Plate" --json
m3f solve vlh-safe-speed --material bambu_petg_cf --heights 0.20,0.12 --json
m3f solve warping --material ABS --span 180 --height 60 --json
m3f solve interlayer-adhesion --material PETG-CF --nozzle-temp 255 --bed-temp 70 --json

# 8. List built-in material physics profiles and stock catalog
m3f materials --json
```

## Subcommands & Global Options

| Command                           | Purpose                                                                                                                                                                                                                                                                                                                                                |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `m3f audit <file.3mf>`            | Run Track 2 universal preflight (`--track universal`) or Track 1 strict static/Stage-2 audit (`--track production`, `--package <name>`, `--profile draft\|prototype\|production\|precision_cf\|mechanical_fit`, `--policy-json <path>`, `--ambient-json <path>`, `--with-cli`/`--with-gcode`, `--roundtrip`, `--plates 1,2`, `--write-receipt <path>`) |
| `m3f interop <file.3mf>`          | Pure-Rust 3MF Core 1.3, Production UUID, OPC relationships, XML XXE/bomb guard & manifold checker                                                                                                                                                                                                                                                      |
| `m3f roundtrip <file.3mf>`        | Verify Bambu Studio CLI `project_settings.config` roundtrip fidelity (detects silent parameter drops/replacements)                                                                                                                                                                                                                                     |
| `m3f receipt verify <3mf> <json>` | Verify SHA-256, policy gates, profile, and optional slicer version of a `slice_audit.json` receipt                                                                                                                                                                                                                                                     |
| `m3f solve <solver>`              | Closed-form FDM solvers: `initial-layer-flow` (`ilf`), `bridge`, `vlh-safe-speed` (`vlh`), `overhang-cooling` (`overhang`), `interlayer-adhesion` (`adhesion`), `safe-speed` (`speed`), `scarf-seam` (`scarf`), `warping`, `tipping`, `delamination`, `buildup` (`anti-buildup`), `chamber`, `hdt`, `ambient`                                          |
| `m3f record`                      | Atomically update drying, flow/PA calibration, custom TDS, and shop-floor readiness ledger                                                                                                                                                                                                                                                             |
| `m3f materials`                   | List built-in material thermal/rheology profiles, build plates, and stock filament catalog                                                                                                                                                                                                                                                             |
| `m3f doctor`                      | Check pure-Rust engine status, paths, env vars, and Bambu Studio CLI availability                                                                                                                                                                                                                                                                      |
| `m3f lang [zh\|en\|system]`       | Inspect or persist display language preference                                                                                                                                                                                                                                                                                                         |

**Global flags**: `--json`, `--lang <zh|en|system>`, `-j, --jobs <N>` (`0`=auto, `1`=serial byte-identical), `-V, --version`, `-h, --help`.

## Environment Variables

| Variable         | Effect                                                                                                               |
| ---------------- | -------------------------------------------------------------------------------------------------------------------- |
| `M3F_LANG`       | Language override (`zh`, `en`, `system`; precedence: `--lang` > `M3F_LANG` > `CLIS_LANG` > saved config > OS locale) |
| `M3F_SLICER_BIN` | Explicit Bambu Studio CLI executable path override (checked before default OS install locations)                     |
| `M3F_CACHE_DIR`  | Override Stage-2 SHA-256 slice cache directory                                                                       |
| `NO_COLOR`       | Disable ANSI terminal colors when set                                                                                |

## Exit Codes

| Code  | Meaning                                                                                 |
| ----- | --------------------------------------------------------------------------------------- |
| `0`   | Passed (`PASS` / `PASS_VERIFIED`) or command succeeded                                  |
| `1`   | Audit failed (`FAIL`), receipt mismatch, or invalid arguments (`INVALID_ARGUMENT`)      |
| `2`   | Provisional pass pending physical flow/PA calibration (`PASS_PROVISIONAL_UNCALIBRATED`) |
| `3`   | Missing physical prerequisites (`NEEDS_PREREQUISITES`)                                  |
| `4`   | Bambu Studio CLI missing or failed (`SLICER_NOT_FOUND`)                                 |
| `130` | Interrupted by `SIGINT` (`CANCELLED`)                                                   |

## Performance Benchmark (Apple Silicon macOS)

Measured against the legacy Python + `lib3mf` implementation across all 16 production `.bambu.3mf` archives (bit-exact JSON output parity between `-j 0`, `-j 1`, and frozen baseline, `0` mismatches):

| Workload                                                   | Legacy Python + `lib3mf`                | Pure-Rust `m3f` (`-j 0`)           | Speedup / Memory Reduction                                     |
| ---------------------------------------------------------- | --------------------------------------- | ---------------------------------- | -------------------------------------------------------------- |
| Cold CLI startup (`--version` / `--help`)                  | `1,191.3 ms`                            | `3.28 ms`                          | **362.9× faster**                                              |
| Single static audit (`bicycle-fork-bracket`, 1.4 MB)       | `1,377.8 ms` cold (`170.9 ms` warm)     | `37.4 ms` (`50.6 ms` `-j 1`)       | **36.8× faster cold** (`4.6×` vs warm in-process)              |
| Large static audit (`jet-blower-mods`, 17.8 MB, 1.3M tris) | `18,412.2 ms` cold (`17,339.1 ms` warm) | `169.0 ms` (`1,080.0 ms` `-j 1`)   | **108.9× faster cold** (`102.6×` warm, **6.39×** `-j` scaling) |
| Full 16-archive batch sweep (10 production packages)       | `37,570.3 ms` warm                      | `1,496.4 ms` (`7,075.2 ms` `-j 1`) | **25.1× faster** (**4.73×** `-j` scaling, 16 cold processes)   |
| Peak RSS (`bicycle-fork-bracket` / `jet-blower-mods`)      | `456.6 MB` / `1,626.1 MB`               | `45.3 MB` / `656.5 MB`             | **10.1× / 2.5× lower peak RSS**                                |

## Architecture & Parity Governance

- Architecture design: [packages/m3f/docs/designs/m3f-architecture.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/designs/m3f-architecture.md)
- ADR 0055: [packages/m3f/docs/adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md)
- Parity checklist (34 gate families / 160+ sub-gates): [packages/m3f/docs/m3f-parity-checklist.yaml](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/m3f-parity-checklist.yaml)
