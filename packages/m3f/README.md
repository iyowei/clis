# m3f

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/m3f/README.zh-CN.md)

> **Model/3MF → Audit → Headless Slice → Print Directly on Bambu LAN — Zero Bambu Studio GUI.**

Deterministic 3MF generator, spec validator, FDM process auditor, physics solver, and zero-GUI print dispatcher CLI written in 100% pure Rust (zero Python, zero C++ `lib3mf`, zero closed-source network dylibs, memory-safe).

Combines dialectical **generation (`m3f build`)** and **inspection (`m3f audit` / `m3f interop`)** in one native binary: analyzes STL/3MF geometry with built-in closed-form FDM physics to synthesize Shapr3D + Bambu Studio dual-compatible 3MFs, self-verifies every archive before writing, audits 34 engineering gate families (160+ sub-gates) across single or multi-file parallel batches, governs slice cache with bounded TTL & size caps (`m3f cache`), and runs optional real Bambu Studio CLI G-code & config roundtrip auditing with identical behavior across macOS, Linux, and Windows.

## Tiered Dependencies

| Capability Tier                    | Subcommands                                                                                                                                                                                                                         | External Dependencies                                                                                                                                   | Failure Policy                                                                 |
| ---------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| **Built-in Engine (Always Ready)** | `setup`, `hardware`, `build` (`.step`/`.stl`/`.3mf`), `audit` (static & Track 2), `interop`, `solve`, `record`, `materials`, `cache`, `doctor`, `lang`, `receipt verify`, `lan`, `send`, `watch`, `print` (pre-sliced `.gcode.3mf`) | **None** (pure-Rust native binary with built-in `rustls` FTPS 990 + MQTTS 8883, zero Python, zero Node/Bun, zero C++ `lib3mf`, zero third-party dylibs) | Always ready on macOS, Linux, and Windows                                      |
| **Optional Headless Slicer**       | `audit --with-cli`, `roundtrip`, `receipt verify --check-slicer-version`, `print` (auto-slicing `.bambu.3mf`)                                                                                                                       | **OrbStack/Docker official Linux headless container (`m3f-bambu-slicer:latest`, recommended)** or native Bambu Studio CLI fallback                      | Strict fail-closed (`SLICER_NOT_FOUND`, exit code `4`, never silently skipped) |

Run `m3f doctor` (or `m3f doctor --json`) anytime to inspect engine health, bounded cache usage & TTL, and Bambu Studio slicer availability.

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

### 4. Installing Stage-2 Slicer Backend for Tier 2

- **macOS (Recommended — Zero-GUI Headless Container via OrbStack)**: Build the official upstream Linux Bambu Studio headless container (`packages/m3f/docker/Dockerfile.headless-slicer`) with OrbStack (`docker`, auto-discovered ahead of Podman so Podman stays dedicated to service dev). Zero desktop popups, zero Dock icon flash, and no `BambuStudio.app` installation required (see [ADR 0056](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0056-headless-linux-slicer-container-backend.md)):
  - Build once: `docker build --platform linux/amd64 -f packages/m3f/docker/Dockerfile.headless-slicer -t m3f-bambu-slicer:latest packages/m3f/docker`
  - Optional overrides: `M3F_SLICER_BACKEND=auto|container|native`, `M3F_SLICER_IMAGE`, `M3F_CONTAINER_RUNTIME`
  - Native fallback: `brew install --cask bambu-studio` (default probe path: `/Applications/BambuStudio.app/Contents/MacOS/BambuStudio`).
- **Linux**: install Bambu Studio AppImage or native package and add `bambu-studio` to `PATH`, or build `m3f-bambu-slicer:latest` with Docker/Podman, or point `M3F_SLICER_BIN` to the executable.
- **Windows**: build `m3f-bambu-slicer:latest`, or install Bambu Studio to `C:\Program Files\Bambu Studio\bambu-studio.exe` (auto-discovered), or set `M3F_SLICER_BIN`.

## Quick Start

```shell
# 1. Check runtime and Stage-2 Bambu Studio CLI readiness
m3f doctor
m3f doctor --json

# 1b. Configure printer, hotend/nozzle & build plate (opens popup form window; saved permanently)
m3f setup
m3f hardware list
m3f hardware set --printer bambu_p2s --hotend bambu_tungsten_carbide_04 --plate engineering_plate

# 2. Analyze STL/STEP/3MF models and generate a self-verified Shapr3D + Bambu 3MF
m3f build part_a.step part_b.stl -o assembly.bambu.3mf --stock titan_gray_petg_cf --project-tag demo
m3f build part_a.step --dry-run --json

# 3. Validate 3MF Core 1.3 + Production + OPC + watertight mesh manifold (single or multi-file batch)
m3f interop model.bambu.3mf --json
m3f interop models/*.bambu.3mf -j 0 --json

# 4. Track 2 universal preflight or multi-file parallel production batch audit
m3f audit model.bambu.3mf --offline --json
m3f audit models/*.bambu.3mf --track production --offline -j 0 --json

# 5. Inspect and tune bounded cache TTL (default 7d / 512 MB cap)
m3f cache
m3f cache ttl 14d
m3f cache max-size 1GB
m3f cache clean --expired-only

# 6. Record filament drying, flow/PA calibration, and enclosure state
m3f record --context print_readiness.json \
  --dry bambu_petg_cf --dry-temp 65 --dry-hours 12 --sealed \
  --calibration bambu_petg_cf --material-type PETG-CF \
  --flow 0.95 --pa-k 0.027 --nozzle-temp 255 --mvs 11.5 --verified-physical \
  --enclosure enclosed_exhaust_100 --nozzle-hrc 60

# 7. Track 1 strict production audit (Stage-1 static or Stage-2 real CLI slicing)
m3f audit model.bambu.3mf --track production --profile precision_cf --offline --json
m3f audit model.bambu.3mf --track production --package bicycle-fork-bracket --with-cli --write-receipt slice_audit.json --json

# 8. Verify a Stage-2 slice_audit.json receipt
m3f receipt verify model.bambu.3mf slice_audit.json --json

# 9. Evaluate closed-form FDM physics solvers
m3f solve initial-layer-flow --material PETG-CF --bed-type "Engineering Plate" --json
m3f solve airflow --material PLA --left-aux-fan on --min-layer-time 6 --right-occluded --json
m3f solve vlh-safe-speed --material bambu_petg_cf --heights 0.20,0.12 --json
m3f solve warping --material ABS --span 180 --height 60 --json
m3f solve interlayer-adhesion --material PETG-CF --nozzle-temp 255 --bed-temp 70 --json

# 10. List built-in material physics profiles and stock catalog
m3f materials --json

# 11. Zero-Bambu-Studio dual-mode print dispatch (--mode lan pure-Rust LAN / --mode connect Bambu Connect handoff)
# 11a. Save LAN printer credentials (0o600 ~/.config/m3f/lan_printer.json; requires LAN Only + Developer Mode)
m3f lan set --ip 192.168.1.50 --serial 01P00A000000001 --access-code 12345678
m3f lan show --json

# 11b. Audit -> headless slice -> FTPS 990 upload + MQTTS 8883 live AMS check & print (--dry-run supported)
m3f print model.bambu.3mf --plate 1 --mode lan --dry-run
m3f print model.bambu.3mf --plate 1 --mode lan
m3f send model.gcode.3mf --remote-name model.gcode.3mf
m3f watch --once --json

# 11c. Keep Bambu Cloud / Bambu Handy active: audit + headless slice -> hand off via bambu-connect://
m3f print model.bambu.3mf --plate 1 --mode connect --dry-run
m3f print model.bambu.3mf --plate 1 --mode connect
```

## Subcommands & Global Options

| Command                                 | Purpose                                                                                                                                                                                                                                                                                                                                                                                             |
| --------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `m3f setup` / `config` / `init`         | Open interactive hardware & shop-floor popup form window (`--tui` for terminal wizard) to configure printer, hotend/nozzle, build plate, enclosure & calibration permanently                                                                                                                                                                                                                        |
| `m3f hardware <list\|show\|set\|reset>` | Inspect remote-verified printer/hotend/build-plate catalog or save active hardware profile without opening the popup form                                                                                                                                                                                                                                                                           |
| `m3f audit <file.3mf...>`               | Run Track 2 universal preflight or Track 1 strict static / real-slicer audit (auto-opens popup form on missing prerequisites in interactive terminals, `--ui` to force popup, multi-file parallel batch execution, `--track`, `--package`, `--profile`, `--policy-json`, `--ambient-json`, `--with-cli`, `--roundtrip`, `--plates`, `--cache-ttl`, `--write-receipt`)                               |
| `m3f build <model...>`                  | Analyze `.step`/`.stp`/`.stl`/`.3mf` geometry (or `--manifest <spec.json>`), compute optimal FDM process parameters via physics solvers & active hardware profile, auto-pack plates, emit Shapr3D + Bambu dual-compatible 3MF, and self-verify before writing (`--dry-run`, `--step-tolerance`, `--printer`, `--hotend`, `--plate`, `--ui`, `--stock`, `--material`, `--bed-type`, `--project-tag`) |
| `m3f interop <file.3mf...>`             | Pure-Rust 3MF Core 1.3, Production UUID, OPC relationships, XML XXE/bomb guard & manifold checker (supports multi-file parallel batch execution)                                                                                                                                                                                                                                                    |
| `m3f cache [action]`                    | Inspect bounded cache usage, tune expiration (`cache ttl 14d` / `12h` / `never` / `default`), adjust size cap (`cache max-size 1GB`), or clean (`cache clean [--expired-only]`)                                                                                                                                                                                                                     |
| `m3f roundtrip <file.3mf>`              | Verify Bambu Studio CLI `project_settings.config` roundtrip fidelity (detects silent parameter drops/replacements)                                                                                                                                                                                                                                                                                  |
| `m3f receipt verify <3mf> <json>`       | Verify SHA-256, policy gates, profile, and optional slicer version of a `slice_audit.json` receipt                                                                                                                                                                                                                                                                                                  |
| `m3f solve <solver>`                    | Closed-form FDM solvers: `initial-layer-flow` (`ilf`), `bridge`, `vlh-safe-speed` (`vlh`), `overhang-cooling` (`overhang`), `interlayer-adhesion` (`adhesion`), `safe-speed` (`speed`), `scarf-seam` (`scarf`), `warping`, `tipping`, `delamination`, `buildup` (`anti-buildup`), `airflow`, `chamber`, `hdt`, `ambient`                                                                            |
| `m3f record`                            | Atomically update drying, flow/PA calibration, custom TDS, and shop-floor readiness ledger                                                                                                                                                                                                                                                                                                          |
| `m3f materials`                         | List built-in material thermal/rheology profiles, build plates, and stock filament catalog                                                                                                                                                                                                                                                                                                          |
| `m3f lan <show\|set\|test\|clear>`      | Manage & test LAN printer credentials stored isolated at `0o600` `~/.config/m3f/lan_printer.json` (always redacted in output; `--mode lan` requires `LAN Only` + `Developer Mode` on the printer)                                                                                                                                                                                                   |
| `m3f send <file.3mf>`                   | Upload `.gcode.3mf` to printer storage via pure-Rust `rustls` implicit-TLS FTPS (port `990`, TLS session reuse + SSRF-safe PASV; supports `--dry-run`, `--remote-name`/`--remote`, `--cert-sha256`)                                                                                                                                                                                                 |
| `m3f print <file.3mf>`                  | Zero-Bambu-Studio audit + headless slice + dual-mode dispatch (`--mode lan` pure-Rust FTPS 990 + MQTTS 8883 + live AMS filament/color safety interlock; `--mode connect` hands off via `bambu-connect://import-file` keeping Bambu Cloud/Handy active; refuses failing audits by default)                                                                                                           |
| `m3f watch`                             | Live terminal telemetry & AMS tray monitor over pure-Rust MQTTS port `8883` (`--once`, `--interval`, `--json`)                                                                                                                                                                                                                                                                                      |
| `m3f doctor`                            | Check pure-Rust engine status, paths, env vars, headless slicer container backend, and LAN printer readiness                                                                                                                                                                                                                                                                                        |
| `m3f lang [zh\|en\|system]`             | Inspect or persist display language preference                                                                                                                                                                                                                                                                                                                                                      |

**Global flags**: `--json`, `--lang <zh|en|system>`, `-j, --jobs <N>` (`0`=auto, `1`=serial byte-identical), `-V, --version`, `-h, --help`.

## Environment Variables

| Variable                  | Effect                                                                                                                                                            |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `M3F_LANG`                | Language override (`zh`, `en`, `system`; precedence: `--lang` > `M3F_LANG` > `CLIS_LANG` > saved config > OS locale)                                              |
| `M3F_SLICER_BACKEND`      | Stage-2 slicer backend policy (`auto`, `container`, `native`; macOS `auto` prefers OrbStack container)                                                            |
| `M3F_SLICER_IMAGE`        | Override headless slicer container image (default `m3f-bambu-slicer:latest`)                                                                                      |
| `M3F_CONTAINER_RUNTIME`   | Override container runtime binary (`docker` / `podman` / `nerdctl`; macOS prefers OrbStack `docker`)                                                              |
| `M3F_SLICER_TIMEOUT_SECS` | Override per-plate slicing timeout in seconds (native default `180`, emulated `linux/amd64` container default `360`)                                              |
| `M3F_SLICER_BIN`          | Explicit Bambu Studio CLI executable path override (checked before default OS install locations)                                                                  |
| `M3F_PRINTER_IP`          | Override LAN printer IP (alongside `M3F_PRINTER_SERIAL`, `M3F_PRINTER_ACCESS_CODE`, `M3F_PRINTER_CERT_SHA256`, `M3F_PRINTER_FTPS_PORT`, `M3F_PRINTER_MQTTS_PORT`) |
| `M3F_NO_OPEN`             | When set to `1`, prevents `--mode connect` from invoking OS URL opener and emits the `bambu-connect://` URI only                                                  |
| `M3F_CACHE_DIR`           | Override slice cache directory                                                                                                                                    |
| `M3F_CACHE_TTL`           | Override slice cache expiration (e.g. `30m`, `12h`, `7d`, `never`; overridden by `--cache-ttl`)                                                                   |
| `M3F_CACHE_MAX_MB`        | Override slice cache max size in MB (default `512`, `0` = unlimited)                                                                                              |
| `M3F_HARDWARE_CONFIG`     | Override persisted hardware profile JSON path (default `~/.config/m3f/hardware.json`)                                                                             |
| `M3F_NO_GUI`              | Disable interactive popup form window (falls back to terminal wizard or fail-closed exit code `3`)                                                                |
| `NO_COLOR`                | Disable ANSI terminal colors when set                                                                                                                             |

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

Measured on Apple M5 Max (18 cores, 36 GB RAM, macOS) against the legacy Python + `lib3mf` implementation across all 16 production `.bambu.3mf` archives (bit-exact JSON output parity between `-j 0` and `-j 1`, `0` mismatches). Full methodology, baseline vs post-optimization tables, and reproduction commands live in [Apple Silicon macOS Performance Benchmark](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/benchmarks/apple-silicon-macos.md):

| Workload                                                      | Legacy Python + `lib3mf`                | Pure-Rust `m3f` (`-j 0`)             | Speedup / Memory Reduction                                     |
| ------------------------------------------------------------- | --------------------------------------- | ------------------------------------ | -------------------------------------------------------------- |
| Cold CLI startup (`--version`)                                | `1,191.3 ms`                            | `3.28 - 3.49 ms`                     | **341× - 363× faster**                                         |
| Single static audit (`bicycle-fork-bracket`, 1.4 MB)          | `1,377.8 ms` cold (`170.9 ms` warm)     | `37.6 ms` (`53.3 ms` `-j 1`)         | **36.6× faster cold** (`4.5×` vs warm in-process)              |
| Large static audit (`jet-blower-mods`, 17.8 MB, 1.3M tris)    | `18,412.2 ms` cold (`17,339.1 ms` warm) | `167.2 ms` (`1,130.2 ms` `-j 1`)     | **110.1× faster cold** (`103.7×` warm, **6.76×** `-j` scaling) |
| Full 16-archive batch audit (single-process multi-file)       | `37,570.3 ms` warm                      | **`757.5 ms`** (`7,161.4 ms` `-j 1`) | **49.6× faster** (**9.45×** `-j` scaling)                      |
| Full 16-archive batch interop (3MF 1.3 + OPC + manifold)      | -                                       | **`345.4 ms`** (`3,778.6 ms` `-j 1`) | **10.94×** `-j` scaling (zero `lib3mf`)                        |
| `m3f build` analyze + package + self-verify (60k / 1.3M tris) | -                                       | `77.6 ms` / `635.3 ms`               | `34.4 MB` / `469.6 MB` peak RSS (**3.23×** scaling)            |
| Peak RSS (`bicycle-fork-bracket` / `jet-blower-mods`)         | `456.6 MB` / `1,626.1 MB`               | `46.2 MB` / `673.5 MB`               | **9.9× / 2.4× lower peak RSS**                                 |

## Architecture & Parity Governance

- Architecture design: [packages/m3f/docs/designs/m3f-architecture.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/designs/m3f-architecture.md)
- Performance benchmark archive: [packages/m3f/docs/benchmarks/apple-silicon-macos.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/benchmarks/apple-silicon-macos.md)
- ADR 0055: [packages/m3f/docs/adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md)
- ADR 0056: [packages/m3f/docs/adrs/0056-headless-linux-slicer-container-backend.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0056-headless-linux-slicer-container-backend.md)
- ADR 0057: [packages/m3f/docs/adrs/0057-bambu-dual-mode-print-dispatch.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0057-bambu-dual-mode-print-dispatch.md)
- Parity checklist (34 gate families / 160+ sub-gates): [packages/m3f/docs/m3f-parity-checklist.yaml](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/m3f-parity-checklist.yaml)
