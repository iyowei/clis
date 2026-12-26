# m3f

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/m3f/README.md) | **中文**

> **建模/3MF → 体检 → 无头切片 → 直接发给 P2S 开打, 全程不用开 Bambu Studio。**

100% 纯 Rust 原生实现的 3MF 建模生成、规范校验、FDM 工艺审计、物理求解与零 GUI 打印直发 CLI (免 Python、零 C++ `lib3mf`、零闭源网络插件、内存安全)。

在单一原生二进制中构成「生成 (`m3f build`) <-> 审查 (`m3f audit` / `m3f interop`)」的黑白闭环: 直接解析 `.step`/`.stp`/`.stl`/`.3mf` 几何并结合远程校验沉淀的真实打印机/热端/打印板硬件库与内置闭式 FDM 物理引擎自动推导最优工艺参数、排盘并生成 Shapr3D 与 Bambu Studio 双端兼容 3MF, 落盘前自动严检互通与流形; 交互态下需要前置硬件或工艺信息时自动弹出无废弃 API 的本地配置窗体 (亦可随时用 `m3f setup` / `m3f config` 调出更新), `--json` 与 CI 无头环境绝不弹窗阻塞; 同时提供 34 大工程门禁 (160+ 子门禁) 单文件与多文件多核并行批量审计、有界缓存有效期治理 (`m3f cache`), 以及可选的 Bambu Studio 真实切片 G-code 与配置往返校验, 在 macOS、Linux 与 Windows 上保持一致体验。

## 分层依赖说明

| 能力层级                    | 覆盖子命令                                                                                                                                                                                                                  | 外部依赖                                                                                                                    | 缺失策略                                                        |
| --------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| **内置原生引擎 (开箱即用)** | `setup`、`hardware`、`build` (`.step`/`.stl`/`.3mf`)、`audit` (静态与前置体检)、`interop`、`solve`、`record`、`materials`、`cache`、`doctor`、`lang`、`receipt verify`、`lan`、`send`、`watch`、`print` (已切 `.gcode.3mf`) | **无** (纯 Rust 原生单二进制, 内置 `rustls` FTPS 990 + MQTTS 8883, 零 Python、零 Node/Bun、零 C++ `lib3mf`、零第三方动态库) | macOS / Linux / Windows 开箱即用                                |
| **可选无头真实切片**        | `audit --with-cli`、`roundtrip`、`receipt verify --check-slicer-version`、`print` (未切 `.bambu.3mf` 自动切片)                                                                                                              | **OrbStack/Docker 官方 Linux 无头切片容器 (`m3f-bambu-slicer:latest`, 推荐)** 或本地 Bambu Studio CLI 回退                  | 未就绪时显式报错 (`SLICER_NOT_FOUND`, 退出码 `4`, 绝不静默跳过) |

随时运行 `m3f doctor` 或 `m3f doctor --json` 查看引擎健康状态、缓存空间与有效期, 以及 Bambu Studio 切片器就绪度。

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

### 4. 配置 Tier 2 真实切片后端

- **macOS (推荐: OrbStack 零弹窗无头 Linux 容器)**: 通过 OrbStack (`docker`, 探测顺序优先于 Podman 以避免占用业务服务容器环境) 构建基于官方 Linux 发行包的无头切片镜像 (`packages/m3f/docker/Dockerfile.headless-slicer`), 零桌面弹窗、零 Dock 图标且无需安装桌面版 `BambuStudio.app` (架构依据见 [ADR 0056](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0056-headless-linux-slicer-container-backend.md)):
  - 一次性构建: `docker build --platform linux/amd64 -f packages/m3f/docker/Dockerfile.headless-slicer -t m3f-bambu-slicer:latest packages/m3f/docker`
  - 可选环境变量: `M3F_SLICER_BACKEND=auto|container|native`、`M3F_SLICER_IMAGE`、`M3F_CONTAINER_RUNTIME`
  - 原生回退: `brew install --cask bambu-studio` (默认探测路径 `/Applications/BambuStudio.app/Contents/MacOS/BambuStudio`)。
- **Linux**: 安装 Bambu Studio AppImage 或发行版包并将 `bambu-studio` 加入 `PATH`, 或使用 Docker/Podman 构建 `m3f-bambu-slicer:latest`, 或通过 `M3F_SLICER_BIN` 指定可执行路径。
- **Windows**: 构建 `m3f-bambu-slicer:latest`, 或安装 Bambu Studio 至 `C:\Program Files\Bambu Studio\bambu-studio.exe` (自动发现), 或设置环境变量 `M3F_SLICER_BIN`。

## 快速上手

```shell
# 1. 诊断纯 Rust 运行态与 Bambu Studio CLI 就绪度
m3f doctor
m3f doctor --json

# 1b. 配置打印机、热端/喷嘴与打印板 (弹出交互窗体并永久保存, 随时可再次调出更新)
m3f setup
m3f hardware list
m3f hardware set --printer bambu_p2s --hotend bambu_tungsten_carbide_04 --plate engineering_plate

# 2. 分析 STEP/STL/3MF 几何并用最优工艺生成双端兼容 3MF (落盘前自动自检)
m3f build part_a.step part_b.stl -o assembly.bambu.3mf --stock titan_gray_petg_cf --project-tag demo
m3f build part_a.step --dry-run --json

# 3. 校验 3MF 规范、OPC 关系与水密流形 (支持多文件多核并行)
m3f interop model.bambu.3mf --json
m3f interop models/*.bambu.3mf -j 0 --json

# 4. 打印前置体检或全目录多文件多核并行批量审计
m3f audit model.bambu.3mf --offline --json
m3f audit models/*.bambu.3mf --track production --offline -j 0 --json

# 5. 查看或一键调整缓存有效期 (默认 7 天过期 + 512 MB 上限)
m3f cache
m3f cache ttl 14d
m3f cache max-size 1GB
m3f cache clean --expired-only

# 6. 原子登记烘干记录、流量/PA 实测校准与机箱状态
m3f record --context print_readiness.json \
  --dry bambu_petg_cf --dry-temp 65 --dry-hours 12 --sealed \
  --calibration bambu_petg_cf --material-type PETG-CF \
  --flow 0.95 --pa-k 0.027 --nozzle-temp 255 --mvs 11.5 --verified-physical \
  --enclosure enclosed_exhaust_100 --nozzle-hrc 60

# 7. 轨道 1 生产静态审计与 Stage-2 真切审计 (写出 slice_audit.json 回执)
m3f audit model.bambu.3mf --track production --profile precision_cf --offline --json
m3f audit model.bambu.3mf --track production --package bicycle-fork-bracket --with-cli --write-receipt slice_audit.json --json

# 8. 校验 Stage-2 slice_audit.json 切片回执
m3f receipt verify model.bambu.3mf slice_audit.json --json

# 9. 运行闭式 FDM 物理求解器
m3f solve initial-layer-flow --material PETG-CF --bed-type "Engineering Plate" --json
m3f solve airflow --material PLA --left-aux-fan on --min-layer-time 6 --right-occluded --json
m3f solve vlh-safe-speed --material bambu_petg_cf --heights 0.20,0.12 --json
m3f solve warping --material ABS --span 180 --height 60 --json
m3f solve interlayer-adhesion --material PETG-CF --nozzle-temp 255 --bed-temp 70 --json

# 10. 列出内置耗材物理参数与实库耗材目录
m3f materials --json

# 11. 零 Bambu Studio 双模式打印直发 (--mode lan 纯 Rust 局域网直连 / --mode connect 移交 Bambu Connect)
# 11a. 配置局域网打印机凭据 (仅落盘 0o600 ~/.config/m3f/lan_printer.json; 需机端开启 LAN Only + Developer Mode)
m3f lan set --ip 192.168.1.50 --serial 01P00A000000001 --access-code 12345678
m3f lan show --json

# 11b. 审计 -> 无头切片 -> FTPS 990 上传 + MQTTS 8883 校核实盘 AMS 后直接开打 (支持 --dry-run 预演)
m3f print model.bambu.3mf --plate 1 --mode lan --dry-run
m3f print model.bambu.3mf --plate 1 --mode lan
m3f send model.gcode.3mf --remote-name model.gcode.3mf
m3f watch --once --json

# 11c. 保留 Bambu Cloud / Handy 手机监控: 审计 + 无头切片后经 bambu-connect:// 移交轻量 Bambu Connect
m3f print model.bambu.3mf --plate 1 --mode connect --dry-run
m3f print model.bambu.3mf --plate 1 --mode connect
```

## 子命令与全局选项

| 命令                                    | 说明                                                                                                                                                                                                                                                                                                                   |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `m3f setup` / `config` / `init`         | 弹出本地交互配置窗体 (`--tui` 走终端向导) 配置并持久化打印机、热端/喷嘴、打印板、机箱与前置校准参数                                                                                                                                                                                                                    |
| `m3f hardware <list\|show\|set\|reset>` | 查看远程校验沉淀的打印机/热端/打印板硬件库, 或无窗体命令行直接设置/重置当前硬件配置                                                                                                                                                                                                                                    |
| `m3f audit <file.3mf...>`               | 执行打印前置体检或严格生产静态/真切审计 (交互态缺前置前提时自动弹出配置窗体确认后无缝继续, `--ui` 强制弹窗; 支持多文件并行批量扫描, `--track`、`--package`、`--profile`、`--policy-json`、`--ambient-json`、`--with-cli`、`--roundtrip`、`--plates`、`--cache-ttl`、`--write-receipt`)                                 |
| `m3f build <model...>`                  | 分析 `.step`/`.stp`/`.stl`/`.3mf` 几何 (或 `--manifest <spec.json>`), 由物理引擎与当前硬件档案自动综合最优工艺参数并多盘排布, 生成 Shapr3D + Bambu 双端兼容 3MF 且落盘前自动严检 (`--dry-run`、`--step-tolerance`、`--printer`、`--hotend`、`--plate`、`--ui`、`--stock`、`--material`、`--bed-type`、`--project-tag`) |
| `m3f interop <file.3mf...>`             | 纯 Rust 3MF Core 1.3、Production UUID、OPC 关系、XXE/ZIP 炸弹防护与网格流形校验 (支持多文件并行批量校验)                                                                                                                                                                                                               |
| `m3f cache [动作]`                      | 查看缓存占用与策略、轻松调整有效期 (`cache ttl 14d` / `12小时` / `never` / `default`) 与空间上限 (`cache max-size 1GB`) 或清理 (`cache clean [--expired-only]`)                                                                                                                                                        |
| `m3f roundtrip <file.3mf>`              | 校验 Bambu Studio CLI 打开再导出后的 `project_settings.config` 配置往返保真度                                                                                                                                                                                                                                          |
| `m3f receipt verify <3mf> <json>`       | 校验 `slice_audit.json` 回执的 SHA-256、门禁快照、分档与可选切片器版本                                                                                                                                                                                                                                                 |
| `m3f solve <solver>`                    | 闭式 FDM 物理求解器: `initial-layer-flow` (`ilf`)、`bridge`、`vlh-safe-speed` (`vlh`)、`overhang-cooling` (`overhang`)、`interlayer-adhesion` (`adhesion`)、`safe-speed` (`speed`)、`scarf-seam` (`scarf`)、`warping`、`tipping`、`delamination`、`buildup` (`anti-buildup`)、`airflow`、`chamber`、`hdt`、`ambient`   |
| `m3f record`                            | 原子更新耗材烘干、流量/PA 校准、自定义 TDS 与车间上下文账本                                                                                                                                                                                                                                                            |
| `m3f materials`                         | 列出内置耗材热力学/流变参数、热床面板与实库耗材目录                                                                                                                                                                                                                                                                    |
| `m3f lan <show\|set\|test\|clear>`      | 管理局域网直连打印机凭据与连通性测试 (`0o600` 隔离落盘至 `~/.config/m3f/lan_printer.json`, 全路径脱敏; `--mode lan` 需机端开启 `LAN Only` + `Developer Mode`)                                                                                                                                                          |
| `m3f send <file.3mf>`                   | 纯 Rust `rustls` 隐式 TLS FTPS (端口 `990`, 会话复用 + 反 SSRF) 仅上传 `.gcode.3mf` 至打印机存储 (`--dry-run`、`--remote-name`/`--remote`、`--cert-sha256`)                                                                                                                                                            |
| `m3f print <file.3mf>`                  | 零 Bambu Studio 一键审计 + 无头切片 + 双模式直发 (`--mode lan` 纯 Rust FTPS 990 + MQTTS 8883 + 实盘 AMS 材质/颜色安全联锁; `--mode connect` 移交 `bambu-connect://import-file` 保留 Bambu Cloud/Handy; 默认拒发未通过审计的 3MF, 支持 `--dry-run`)                                                                     |
| `m3f watch`                             | 纯 Rust MQTTS (端口 `8883`) 终端实时监控打印机温度、进度与 AMS 料盘状态 (`--once`、`--interval`、`--json`)                                                                                                                                                                                                             |
| `m3f doctor`                            | 诊断纯 Rust 运行状态、路径、环境变量、无头切片容器后端与 LAN 打印机就绪度                                                                                                                                                                                                                                              |
| `m3f lang [zh\|en\|system]`             | 查看或持久化保存显示语言偏好                                                                                                                                                                                                                                                                                           |

**全局选项**: `--json`、`--lang <zh|en|system>`、`-j, --jobs <N>` (`0`=自动, `1`=串行逐字节一致)、`-V, --version`、`-h, --help`。

## 环境变量

| 环境变量                  | 作用                                                                                                                                                         |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `M3F_LANG`                | 语言覆盖 (`zh`、`en`、`system`; 优先级: `--lang` > `M3F_LANG` > `CLIS_LANG` > 已保存配置 > 系统语言)                                                         |
| `M3F_SLICER_BACKEND`      | Stage-2 切片后端策略 (`auto`、`container`、`native`; macOS 默认 `auto` 优先 OrbStack 容器)                                                                   |
| `M3F_SLICER_IMAGE`        | 覆盖无头切片容器镜像名 (默认 `m3f-bambu-slicer:latest`)                                                                                                      |
| `M3F_CONTAINER_RUNTIME`   | 覆盖容器运行时二进制 (`docker` / `podman` / `nerdctl`, macOS 默认优先 OrbStack `docker`)                                                                     |
| `M3F_SLICER_TIMEOUT_SECS` | 覆盖单盘切片超时秒数 (原生默认 `180`, 跨架构 `linux/amd64` 仿真容器默认 `360`)                                                                               |
| `M3F_SLICER_BIN`          | 显式覆盖 Bambu Studio CLI 可执行文件路径 (优先于系统默认安装路径)                                                                                            |
| `M3F_PRINTER_IP`          | 覆盖局域网直连打印机 IP (连同 `M3F_PRINTER_SERIAL`、`M3F_PRINTER_ACCESS_CODE`、`M3F_PRINTER_CERT_SHA256`、`M3F_PRINTER_FTPS_PORT`、`M3F_PRINTER_MQTTS_PORT`) |
| `M3F_NO_OPEN`             | 设为 `1` 时禁止 `--mode connect` 调用 OS URL 打开器拉起桌面工具, 仅输出确定性 `bambu-connect://` URI                                                         |
| `M3F_CACHE_DIR`           | 覆盖切片缓存目录                                                                                                                                             |
| `M3F_CACHE_TTL`           | 覆盖切片缓存有效期 (如 `30m`、`12h`、`7d`、`7天`、`never`; 可被 `--cache-ttl` 覆盖)                                                                          |
| `M3F_CACHE_MAX_MB`        | 覆盖切片缓存空间上限 (MB, 默认 `512`, `0` = 不限)                                                                                                            |
| `M3F_HARDWARE_CONFIG`     | 覆盖持久化硬件档案 JSON 路径 (默认 `~/.config/m3f/hardware.json`)                                                                                            |
| `M3F_NO_GUI`              | 禁用交互配置弹窗 (自动回退终端向导或按 fail-closed 返回退出码 `3`)                                                                                           |
| `NO_COLOR`                | 设置后彻底禁用终端 ANSI 颜色转义                                                                                                                             |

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

在 Apple M5 Max (18 核, 36 GB RAM, macOS) 上与原 `solidware` Python + `lib3mf` 实现在全仓 16 份生产 `.bambu.3mf` 上的真实实测对比 (`-j 0` 与 `-j 1` 逐字节完全一致, 0 失配); 完整上下文、里程碑基线与复现脚本见 [Apple Silicon macOS 性能实测档案](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/benchmarks/apple-silicon-macos.md):

| 测试场景                                                   | 原 Python + `lib3mf`                      | 纯 Rust `m3f` (`-j 0`)               | 加速比 / 内存降幅                                         |
| ---------------------------------------------------------- | ----------------------------------------- | ------------------------------------ | --------------------------------------------------------- |
| CLI 冷启动 (`--version`)                                   | `1,191.3 ms`                              | `3.28 - 3.49 ms`                     | **341× - 363× 提速**                                      |
| 单件静态审计 (`bicycle-fork-bracket`, 1.4 MB)              | `1,377.8 ms` 冷启 (`170.9 ms` 热进程)     | `37.6 ms` (`53.3 ms` `-j 1`)         | **36.6× 冷启提速** (`4.5×` 胜过热进程)                    |
| 超大件静态审计 (`jet-blower-mods`, 17.8 MB, 130 万面)      | `18,412.2 ms` 冷启 (`17,339.1 ms` 热进程) | `167.2 ms` (`1,130.2 ms` `-j 1`)     | **110.1× 冷启提速** (`103.7×` 热进程, **6.76×** 并发加速) |
| 全仓 16 份生产 3MF 批量审计 (单进程多文件并行)             | `37,570.3 ms` 热进程                      | **`757.5 ms`** (`7,161.4 ms` `-j 1`) | **49.6× 提速** (**9.45×** 多核扩展)                       |
| 全仓 16 份生产 3MF 规范与流形互通 (单进程并行)             | -                                         | **`345.4 ms`** (`3,778.6 ms` `-j 1`) | **10.94×** 多核扩展 (零 `lib3mf`)                         |
| `m3f build` 分析+生成+自检 (6 万面 / 130 万面)             | -                                         | `77.6 ms` / `635.3 ms`               | `34.4 MB` / `469.6 MB` 峰值 RSS (**3.23×** 扩展)          |
| 峰值 RSS 内存 (`bicycle-fork-bracket` / `jet-blower-mods`) | `456.6 MB` / `1,626.1 MB`                 | `46.2 MB` / `673.5 MB`               | **峰值内存降低 9.9× / 2.4×**                              |

## 架构设计与对撞基线

- 架构设计: [packages/m3f/docs/designs/m3f-architecture.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/designs/m3f-architecture.md)
- 性能实测档案: [packages/m3f/docs/benchmarks/apple-silicon-macos.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/benchmarks/apple-silicon-macos.md)
- ADR 0055: [packages/m3f/docs/adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0055-m3f-pure-rust-3mf-auditor-and-native-distribution.md)
- ADR 0056: [packages/m3f/docs/adrs/0056-headless-linux-slicer-container-backend.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0056-headless-linux-slicer-container-backend.md)
- ADR 0057: [packages/m3f/docs/adrs/0057-bambu-dual-mode-print-dispatch.md](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/adrs/0057-bambu-dual-mode-print-dispatch.md)
- 零遗漏核对清单 (34 大门禁家族 / 160+ 子门禁): [packages/m3f/docs/m3f-parity-checklist.yaml](https://github.com/iyowei/clis/blob/main/packages/m3f/docs/m3f-parity-checklist.yaml)
