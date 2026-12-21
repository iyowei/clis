# m3f

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/m3f/README.md) | **中文**

100% 纯 Rust (`#![forbid(unsafe_code)]`) 实现的确定性 3MF / FDM 切片工程审计、物理闭式求解与打印前置体检 CLI。

覆盖 34 大工程门禁家族 (160+ 子门禁)、3MF Core 1.3 + Production + OPC + 网格流形严格校验、闭式 FDM 热力学/流变/翘曲/倾倒/层间焊合求解、轨道 2 通用打印前置体检 (烘干/校准/车间账本), 以及可选的 Stage-2 Bambu Studio CLI 真切 G-code 与配置往返校验, 在 macOS、Linux 与 Windows 上保持一致的语义、退出码与机器可读 JSON 契约。

## 分层依赖说明

| 能力层级                      | 覆盖子命令                                                                                            | 外部依赖                                                                       | 缺失策略                                                        |
| ----------------------------- | ----------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------ | --------------------------------------------------------------- |
| **Tier 1 (核心纯 Rust 引擎)** | `audit` (静态与轨道 2)、`interop`、`solve`、`record`、`materials`、`doctor`、`lang`、`receipt verify` | **无** (100% 纯 Rust, 零 Python、零 Node/Bun、零 C++ `lib3mf`、零第三方动态库) | macOS / Linux / Windows 开箱即用                                |
| **Tier 2 (Stage-2 实切审计)** | `audit --with-cli`、`roundtrip`、`receipt verify --check-slicer-version`                              | **Bambu Studio CLI** (`bambu-studio` / `BambuStudio`)                          | 严格 fail-closed (`SLICER_NOT_FOUND`, 退出码 `4`, 绝不静默跳过) |

随时运行 `m3f doctor` 或 `m3f doctor --json` 核验 Tier 1 纯 Rust 状态、路径配置与 Tier 2 Bambu Studio CLI 就绪度。

## 安装

### 1. Homebrew (macOS / Linux)

Homebrew 禁止在 Formula 中声明 `depends_on cask:`。因此 `m3f` 通过 Formula `caveats` 引导、`m3f doctor` 自检以及随包附带的 [Brewfile](https://github.com/iyowei/clis/blob/main/packages/m3f/Brewfile) (同时声明 `brew "iyowei/tap/m3f"` 与 `cask "bambu-studio"`) 实现 macOS 一步安装:

```shell
# macOS 一步安装 m3f 与可选 Stage-2 Bambu Studio CLI
brew bundle --file=packages/m3f/Brewfile

# 或分步安装:
brew install iyowei/tap/m3f
brew install --cask bambu-studio
```

### 2. 一键原生二进制安装脚本 (macOS / Linux / Windows)

直接下载并强制 SHA-256 校验纯 Rust 原生二进制 (零 Bun / Node / Python 运行时依赖):

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/m3f/install.sh | sh

# 离线原生压缩包 + SHA-256 强校验安装
sh packages/m3f/install.sh --from-tarball ./m3f-0.1.0-aarch64-apple-darwin.tar.gz --tarball-sha256 <sha256>
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/m3f/install.ps1 | iex
```

### 3. 从源码构建 (macOS / Linux / Windows)

需已安装 Rust (`cargo` / `rustc` 1.85+):

```shell
cd "<克隆位置>/clis"
cargo build --release -p m3f
```

- **macOS / Linux**: 将 `target/release/m3f` 复制或软链至 `~/.local/bin/m3f`, 运行 `m3f doctor` 验证。
- **Windows (PowerShell)**: 将 `target\release\m3f.exe` 放入 `PATH` 目录并运行 `m3f doctor` 验证。

### 4. 安装 Tier 2 Bambu Studio CLI

- **macOS**: 运行 `brew install --cask bambu-studio` (默认探测路径 `/Applications/BambuStudio.app/Contents/MacOS/BambuStudio`)。
- **Linux**: 安装 Bambu Studio AppImage 或发行版包并将 `bambu-studio` 加入 `PATH`, 或通过 `M3F_SLICER_BIN` 指定可执行路径。
- **Windows**: 安装 Bambu Studio 至 `C:\Program Files\Bambu Studio\bambu-studio.exe` (自动发现) 或设置环境变量 `M3F_SLICER_BIN`。

## 快速上手

```shell
# 1. 诊断纯 Rust 运行态与 Bambu Studio CLI 就绪度
m3f doctor
m3f doctor --json

# 2. 校验 3MF Core 1.3 + Production + OPC + 水密流形网格
m3f interop model.bambu.3mf --json

# 3. 轨道 2 通用 3MF 前置体检 (离线标称环境)
m3f audit model.bambu.3mf --offline --json

# 4. 原子登记烘干记录、流量/PA 实测校准与机箱状态
m3f record --context print_readiness.json \
  --dry bambu_petg_cf --dry-temp 65 --dry-hours 12 --sealed \
  --calibration bambu_petg_cf --material-type PETG-CF \
  --flow 0.95 --pa-k 0.027 --nozzle-temp 255 --mvs 11.5 --verified-physical \
  --enclosure enclosed_exhaust_100 --nozzle-hrc 60

# 5. 轨道 1 生产静态审计与 Stage-2 真切审计 (写出 slice_audit.json 回执)
m3f audit model.bambu.3mf --track production --profile precision_cf --offline --json
m3f audit model.bambu.3mf --track production --package bicycle-fork-bracket --with-cli --write-receipt slice_audit.json --json

# 6. 校验 Stage-2 slice_audit.json 切片回执
m3f receipt verify model.bambu.3mf slice_audit.json --json

# 7. 运行闭式 FDM 物理求解器
m3f solve initial-layer-flow --material PETG-CF --bed-type "Engineering Plate" --json
m3f solve vlh-safe-speed --material bambu_petg_cf --heights 0.20,0.12 --json
m3f solve warping --material ABS --span 180 --height 60 --json
m3f solve interlayer-adhesion --material PETG-CF --nozzle-temp 255 --bed-temp 70 --json

# 8. 列出内置耗材物理参数与实库耗材目录
m3f materials --json
```

## 子命令与全局选项

| 命令                              | 说明                                                                                                                                                                                                                                                                                                                                  |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `m3f audit <file.3mf>`            | 执行轨道 2 通用前置体检 (`--track universal`) 或轨道 1 生产静态/Stage-2 审计 (`--track production`、`--package <pkg>`、`--profile draft\|prototype\|production\|precision_cf\|mechanical_fit`、`--policy-json <path>`、`--ambient-json <path>`、`--with-cli`/`--with-gcode`、`--roundtrip`、`--plates 1,2`、`--write-receipt <path>`) |
| `m3f interop <file.3mf>`          | 纯 Rust 3MF Core 1.3、Production UUID、OPC 关系、XXE/ZIP 炸弹防护与网格流形校验                                                                                                                                                                                                                                                       |
| `m3f roundtrip <file.3mf>`        | 校验 Bambu Studio CLI 打开再导出后的 `project_settings.config` 配置往返保真度                                                                                                                                                                                                                                                         |
| `m3f receipt verify <3mf> <json>` | 校验 `slice_audit.json` 回执的 SHA-256、门禁快照、分档与可选切片器版本                                                                                                                                                                                                                                                                |
| `m3f solve <solver>`              | 闭式 FDM 物理求解器: `initial-layer-flow` (`ilf`)、`bridge`、`vlh-safe-speed` (`vlh`)、`overhang-cooling` (`overhang`)、`interlayer-adhesion` (`adhesion`)、`safe-speed` (`speed`)、`scarf-seam` (`scarf`)、`warping`、`tipping`、`delamination`、`buildup` (`anti-buildup`)、`chamber`、`hdt`、`ambient`                             |
| `m3f record`                      | 原子更新耗材烘干、流量/PA 校准、自定义 TDS 与车间上下文账本                                                                                                                                                                                                                                                                           |
| `m3f materials`                   | 列出内置耗材热力学/流变参数、热床面板与实库耗材目录                                                                                                                                                                                                                                                                                   |
| `m3f doctor`                      | 诊断纯 Rust 运行状态、路径、环境变量与 Bambu Studio CLI 可用性                                                                                                                                                                                                                                                                        |
| `m3f lang [zh\|en\|system]`       | 查看或持久化保存显示语言偏好                                                                                                                                                                                                                                                                                                          |

**全局选项**: `--json`、`--lang <zh|en|system>`、`-j, --jobs <N>` (`0`=自动, `1`=串行逐字节一致)、`-V, --version`、`-h, --help`。

## 环境变量

| 环境变量         | 作用                                                                                                 |
| ---------------- | ---------------------------------------------------------------------------------------------------- |
| `M3F_LANG`       | 语言覆盖 (`zh`、`en`、`system`; 优先级: `--lang` > `M3F_LANG` > `CLIS_LANG` > 已保存配置 > 系统语言) |
| `M3F_SLICER_BIN` | 显式覆盖 Bambu Studio CLI 可执行文件路径 (优先于系统默认安装路径)                                    |
| `M3F_CACHE_DIR`  | 覆盖 Stage-2 SHA-256 切片缓存目录                                                                    |
| `NO_COLOR`       | 设置后彻底禁用终端 ANSI 颜色转义                                                                     |

## 退出码

| 退出码 | 含义                                                         |
| ------ | ------------------------------------------------------------ |
| `0`    | 体检通过 (`PASS` / `PASS_VERIFIED`) 或命令成功               |
| `1`    | 体检未通过 (`FAIL`)、回执失配或参数错误 (`INVALID_ARGUMENT`) |
| `2`    | 未校准试打放行 (`PASS_PROVISIONAL_UNCALIBRATED`)             |
| `3`    | 缺少物理前置前提 (`NEEDS_PREREQUISITES`)                     |
| `4`    | 缺少 Bambu Studio CLI 或真切失败 (`SLICER_NOT_FOUND`)        |
| `130`  | 收到 `SIGINT` 中断 (`CANCELLED`)                             |

## 性能实测对比 (Apple Silicon macOS)

与原 `solidware` Python + `lib3mf` 实现在全仓 16 份生产 `.bambu.3mf` 上的真实实测对比 (`-j 0` 与 `-j 1` 及冻结基线逐字节 SHA-256 一致, 0 失配):

| 测试场景                                                   | 原 Python + `lib3mf`                      | 纯 Rust `m3f` (`-j 0`)             | 加速比 / 内存降幅                                         |
| ---------------------------------------------------------- | ----------------------------------------- | ---------------------------------- | --------------------------------------------------------- |
| CLI 冷启动 (`--version` / `--help`)                        | `1,191.3 ms`                              | `3.28 ms`                          | **362.9× 提速**                                           |
| 单包静态审计 (`bicycle-fork-bracket`, 1.4 MB)              | `1,377.8 ms` 冷启 (`170.9 ms` 热进程)     | `37.4 ms` (`50.6 ms` `-j 1`)       | **36.8× 冷启提速** (`4.6×` 胜过热进程)                    |
| 超大包静态审计 (`jet-blower-mods`, 17.8 MB, 130 万面)      | `18,412.2 ms` 冷启 (`17,339.1 ms` 热进程) | `169.0 ms` (`1,080.0 ms` `-j 1`)   | **108.9× 冷启提速** (`102.6×` 热进程, **6.39×** 并发加速) |
| 全仓 16 份生产 3MF 批量复审 (10 个生产包)                  | `37,570.3 ms` 热进程                      | `1,496.4 ms` (`7,075.2 ms` `-j 1`) | **25.1× 提速** (**4.73×** 并发加速, 含 16 次冷启)         |
| 峰值 RSS 内存 (`bicycle-fork-bracket` / `jet-blower-mods`) | `456.6 MB` / `1,626.1 MB`                 | `45.3 MB` / `656.5 MB`             | **峰值内存降低 10.1× / 2.5×**                             |

## 架构设计与对撞基线

- 架构设计: [packages/m3f/docs/designs/m3f-architecture.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/designs/m3f-architecture.md)
- ADR 0055: [packages/m3f/docs/adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md)
- 零遗漏核对清单 (34 大门禁家族 / 160+ 子门禁): [packages/m3f/docs/m3f-parity-checklist.yaml](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/m3f-parity-checklist.yaml)
