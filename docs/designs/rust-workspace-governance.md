# Rust Workspace 治理与原生 CLI 工程标准

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [集合仓定位](collection-positioning.md) / [包分类与发布协议](package-classification.md) / [ADR 0042](../adrs/0042-rust-workspace-and-native-cli-ecosystem.md)

## 1. 定位与目录布局

`iyowei/clis` 在既有的 **`packages/*`** 目录下同时容纳 TypeScript / Bun 包与原生 Rust 包 (后者用于承载对冷启动延迟、内存零常驻、三端系统图形接口或硬件 FFI 有硬约束的 CLI 工具), **不另建平行顶层目录**:

```text
<repo-root>/
├── packages/                # 统一产品与库宿主目录
│   ├── <ts-pkg>/            # TS/Bun 包 (含 package.json, 受 Bun workspaces 与 Turbo 管辖)
│   └── snap/                # Rust 包 (含 Cargo.toml, 不含 package.json, 受根 Cargo.toml 管辖)
│       ├── Cargo.toml
│       ├── src/
│       └── docs/            # 直接复用既有 packages/<pkg>/docs/ 分层体系
├── Cargo.toml               # 根 Rust Workspace 清单 (显式 members = ["packages/snap"])
├── Cargo.lock               # 根二进制精确锁定文件 (入库以保障三端可复现构建)
├── docs/                    # 纯仓库级工程治理与仓级 ADR
└── scripts/                 # 统一工程闸门与流水线 (ci.ts / lint-*.ts)
```

两套包管理机制通过清单文件正交隔离:

- **TS / Bun 侧**: [workspace.ts](../../scripts/lib/workspace.ts) (`listWorkspacePackages`)、Bun workspaces 与 Turbo 仅识别含 `package.json` 的目录, 自动跳过纯 Rust 目录 (`tsconfig.json` 的 `exclude` 亦同步排除 `target`, 避免 `bun check` 误扫 CMake 生成的 `compiler_depend.ts` 时间戳文件);
- **Rust / Cargo 侧**: 根 `Cargo.toml` 采用 `resolver = "2"`, 通过 `members = ["packages/snap", ...]` **显式列举** Rust 包 (禁止通配 `packages/*`), 并以 `[workspace.lints.rust]` 与 `[workspace.lints.clippy]` 统一全局 lint 基线 (`unsafe_op_in_unsafe_fn = "deny"` 与 `-D warnings`)。
- **文档与 ADR 侧**: `packages/<rust-pkg>/docs/` 直接沿用 [文档分层协议](docs-layering.md), 由既有 [lint-doc-references.ts](../../scripts/lint-doc-references.ts) 原封不动扫入全仓文档可达性与全局四位 ADR 防重号网; [lint-doc-shared.ts](../../scripts/lint-doc-shared.ts) 仅需将 Cargo 产物目录 `target` 加入 `SKIP_DIRS`。

## 2. Rust Crate 分类与依赖方向

对标 [包分类与发布协议](package-classification.md) 与 [依赖方向纪律](dependency-direction.md), `Cargo.toml` `members` 下的每个 Rust 包按确定性特征归为三类之一:

| 类别                | 判定依据 (`Cargo.toml`)             | 产物与发布                                    | 例子                                                     |
| ------------------- | ----------------------------------- | --------------------------------------------- | -------------------------------------------------------- |
| **CLI 原生工具**    | 定义 `[[bin]]` 目标或 `src/main.rs` | 编译三端单二进制; 未首发前 `publish = false`  | `packages/snap`                                          |
| **公开/产品核心库** | 仅暴露 `[lib]`, 非仓内共享私有角色  | 可随独立 crate 或嵌入产品双层拆分使用         | 预留 (随工具体量按需拆分)                                |
| **仓内私有共享库**  | 仅暴露 `[lib]` 且 `publish = false` | 不独立发 crates.io, 直接静态编入各 CLI 二进制 | `packages/clis-rs-core` (第二个 Rust CLI 入仓时按需抽离) |

**依赖方向铁律 (静态有向无环图)**:

- 允许: `CLI crate -> 产品核心库`、`CLI crate -> 仓内私有共享库`、`产品核心库 -> 仓内私有共享库`、`仓内私有共享库 -> 仓内私有共享库` (无环);
- 禁止: 任何库反向依赖 CLI crate; CLI crate 之间互相依赖 (出现共性时必须下沉为私有共享库, YAGNI 起步时不提前造空壳库);
- 与 TS 包边界: Rust 包与 TS 包之间禁止隐式互引源码路径; 若将来确需跨生态集成, 只通过已定义的 CLI `--json` 协议或显式构建产物资产边界通信。

## 3. 跨 CLI 契约对齐清单 (对标 ADR 0028 与 ADR 0031)

所有进入 `Cargo.toml` `members` 的用户向 CLI 工具必须在第 1 天即对齐全仓跨 CLI 契约, 不因实现语言切换而降级体验或机器调用一致性:

1. **版本与帮助对称**:
   - `-V` 与 `--version` 退出 `0` 且精确输出 `Cargo.toml` 版本号;
   - `--help` 与 `-h` 输出逐字一致, 退出 `0`、`stderr` 为空;
   - `NO_COLOR=1` 或 `TERM=dumb` 下严禁输出任何 ANSI SGR 控制序列;
   - 帮助页包含 `退出码 / Exit Codes` 分区, 所有两栏对齐文本在东亚显示宽度下严格 `<= 80` 列 (独立 URL 行豁免), 沿用与 `@iyowei/cli-i18n` 一致的 76 列分割线视觉规范。
2. **源头原生双语 (`--lang zh|en|system`)**:
   - 支持 `--lang`、`<TOOL>_LANG`、`CLIS_LANG` 与持久化偏好 (`lang.json`), 默认跟随操作系统真实 UI 语言 (`system`);
   - 全部错误、提示与状态文本由内部消息目录按目标语言源头生成, 禁止在 CLI 尾部做正则反译; `--lang en` 与 `--lang en --json` 下严禁出现任何 CJK 字符。
3. **确定性 JSON 信封与防挂死**:
   - `--help` 显式声明 `--json`;
   - 公共控制面 (`--version --json`、`--help --json`、`lang --json`) 与所有新工具领域命令统一使用 `{ "ok": true, ... }` 成功信封;
   - 错误统一置空 `stdout`、向 `stderr` 输出单行无 ANSI 的 `{ "ok": false, "error": { "code": "...", "message": "..." } }` 并返回非零退出码 (未知参数统一为 `INVALID_ARGUMENT`);
   - 命令行带有 `--json` 时, 严禁阻塞等待标准输入交互或拉起无参图形等待死锁。
4. **`SIGINT` / 取消信号契约**:
   - 显式取消操作或交互/捕获任务被 `SIGINT` / `Esc` 中断时统一退出 `130` (`--json` 下向 `stderr` 输出 `{ ok: false, error: { code: "CANCELLED", message } }`)。
5. **未来 `lint:cli` 扩展约定**:
   - [lint-cli-contracts.ts](../../scripts/lint-cli-contracts.ts) 已自动探测 `tools.manifest.json` 中 `runtime: "native-binary"` 且已编译的原生二进制, 执行与 TS CLI 同等的契约核验 (版本、80 列帮助、`NO_COLOR=1`、`--lang en` 零 CJK、`--json` 控制面与错误信封)。
6. **面向人类的高质感交互与零内部黑话 (`fan-cli` 视觉标准)**:
   - 人类终端输出采用与 `fan-cli` 一致的克制视觉体系: 胶囊顶栏 (`▍ <TOOL>`)、东亚显示宽度单轴对齐、平滑渐变进度条 (`◼`/`▪`)、语义图标 (`✓`/`✗`/`!`/`░`)、控制序列/BiDi 消毒与未知命令拼写纠错 (`did you mean`);
   - `doctor`、帮助页与状态卡片严禁向最终用户直接暴露内部实现黑话 (如 `#![forbid(unsafe_code)]`、`Stage-1`、`fail-closed`), 必须译为人类一眼能懂的自然语言。
7. **有界缓存治理与无摩擦调参**:
   - 凡维护本地磁盘缓存的 Rust CLI 必须自第 1 天内建「有效期 (TTL) + 空间上限」双重有界约束与过期/最旧优先自动清理, 禁止缓存无限膨胀;
   - 同时提供零心智压力的 `cache` 子命令 (`cache` 查看占用、`cache ttl 14d` / `12小时` / `never` / `default` 改有效期、`cache max-size 1GB` 改上限、`cache clean [--expired-only]` 清理), 优先级统一为 `--cache-ttl > <TOOL>_CACHE_TTL > cache.json > 默认值`。
8. **默认榨满多核且确定性一致 (`-j/--jobs`)**:
   - 批量文件、网格/图像块与独立只读检查优先基于 Rayon 工作窃取线程池并发执行, 并通过有序归并 (`BTreeMap` / 索引重排) 保证 `-j 0` (自动多核) 与 `-j 1` (串行) 逐字节输出一致。
9. **统一双语言脚手架 (`bun run new:tool <name> [--lang ts|rust]`)**:
   - [scripts/new-tool.ts](../../scripts/new-tool.ts) 与 [scripts/lib/new-tool-rust-template.ts](../../scripts/lib/new-tool-rust-template.ts) 支持通过 `--lang ts|rust` (别名 `--template`, 交互终端省略时自动询问协商) 一键产出合规 Rust CLI 工程, 开箱内嵌上述全部契约、`Cargo.toml` `members` 登记、`tools.manifest.json` (`native-binary`)、`install.{sh,ps1}` 与 `scripts/verify-release.sh`, 并由 [scripts/new-tool-rust.test.ts](../../scripts/new-tool-rust.test.ts) 以真实 `cargo clippy -- -D warnings` + `cargo test` 守护模板零退化。

## 4. 工程闸门与 CI 三平台接入

为确保「单一事实来源」([scripts/ci.ts](../../scripts/ci.ts)) 与「`create-clis` 纯白名单模板零污染」两大基建纪律同时成立, Rust 工程门禁复用 [lint-native-c.ts](../../scripts/lint-native-c.ts) 已验证的守卫模式:

1. **统一脚本入口 ([scripts/lint-rust.ts](../../scripts/lint-rust.ts))**:
   - 支持 `--check` / `--lint` / `--format` / `--fix` / `--format-check` / `--test` 模式;
   - 若仓根不存在 `Cargo.toml` (例如经 `create-clis` 生成的纯 TS 新仓), 脚本打印跳过说明并直接退出 `0`, 绝不要求无关项目安装 Rust 工具链;
   - 存在 `Cargo.toml` 时依次执行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace`。
2. **`scripts/ci.ts` 与 `lefthook.yml` 挂接**:
   - [scripts/ci.ts](../../scripts/ci.ts) 的 `STEPS` 登记 `lint:rust` (携带 `whenExists: 'scripts/lint-rust.ts'`), 并在 Linux (`--verify`)、Windows (`--verify-windows`) 与 macOS (`--verify-macos`) 三组同步触发;
   - [lefthook.yml](../../lefthook.yml) 的 `pre-commit` 新增仅匹配 `*.rs` 的 `fmt-rs` 钩子, 通过存在性判定 `existsSync('scripts/lint-rust.ts')` 后运行 `cargo fmt` 并自动 `stage_fixed: true`, 对只写 TS 的提交零耗时影响。
3. **GitHub Actions 三平台工具链 (已接入 `.github/workflows/ci.yml`, 统一以 `if: hashFiles('Cargo.toml') != ''` 守卫以兼容纯 TS 脚手架新仓)**:
   - `verify` (`ubuntu-latest`)、`verify-windows` (`windows-latest`) 与 `verify-macos` (`macos-latest`) 均设 `timeout-minutes: 30`, 自动补齐 `rustup component add rustfmt clippy` 并经 `Swatinem/rust-cache@v2` (`cache-on-failure: 'true'`) 自动按工具链、`RUSTFLAGS` 与 `Cargo.lock` 切键缓存并裁剪失效依赖; `scripts/lint-rust.ts` 为 `cargo clippy` / `cargo test` 设 `900_000ms` 超时以兜底冷启动原生编解码编译;
   - 平台原生构建依赖按 OS 精确注入: Linux 装 `pkg-config`、`cmake`、`nasm`、`mold` (经 `cc -fuse-ld=mold` 自探针验证通过后写入 `RUSTFLAGS` 加速链接, 否则安全回退默认链接器)、`libclang-dev`、`libegl-dev`、`libgl-dev`、`libx11-dev`、`libxkbcommon-dev`、`libxcb1-dev`、`libxrandr-dev`、`libxfixes-dev`、`libwayland-dev`、`libpipewire-0.3-dev`、`libspa-0.2-dev`、`libdbus-1-dev`、`libgbm-dev`、`libdrm-dev`; Windows 装 `nasm` + `perl` (含 Defender 排除 `$env:USERPROFILE\.cargo`); macOS 按需确保 `nasm`。
   - 根 `Cargo.toml` 同时保留 `[profile.release]` (`lto = "fat"`, `codegen-units = 1`, 用于正式交付) 与 `[profile.release-fast]` (`inherits = "release"`, `lto = "thin"`, `codegen-units = 16`, 用于本地高频端到端优化验证)。
4. **`create-clis` 零泄漏守卫**:
   - [template-manifest.ts](../../packages/create-clis/scripts/template-manifest.ts) 采用纯白名单制, `Cargo.toml`、`scripts/lint-rust.ts` 与任何 Rust 包目录默认**不入模**;
   - `whenExists: 'scripts/lint-rust.ts'` 保证快照进新仓的 `scripts/ci.ts` 与 `lefthook.yml` 在纯 TS 新工程下自动静默跳过。

### 4.5 原生 CLI 性能、内存与安全交付基线

凡纳入本仓的 Rust / 原生 CLI (不限具体产品), 除满足 `lint:rust` 与跨 CLI 契约外, 在交付与升级阶段统一遵守以下工程红线:

1. **产物新鲜度与链接纯净度**:
   - 交付前必须重编 `release` 产物并通过对应验证脚本与 `taut <pkg> --only copy,artifact --lang en --json` 门禁 (`0` findings), 确保产物 `mtime >= 最新源码`、macOS 单架构 (`Non-fat`) 且 `0` 非系统动态库依赖;
   - 仅非目标平台回退的 crate (如桌面抓屏、字体光栅化、跨端剪贴板) 必须隔离在 `[target.'cfg(...)'.dependencies]` 下, 严禁污染默认依赖树。
2. **FFI 与 `unsafe` 自包含防线**:
   - 所有暴露给 C / Swift / Objective-C 的 `extern "C"` 回调必须以 `std::panic::catch_unwind` 兜底, 严禁 panic 跨越 FFI 边界;
   - 所有 `unsafe` 图像/像素/指针原语必须在入口自包含校验维度、步长与乘法溢出 (禁止隐式信任调用方), 后台工作线程触碰 Cocoa/AppKit/CoreGraphics 对象时必须显式包裹 `autoreleasepool`。
3. **本地文件系统、IPC 与有界输入**:
   - 私有配置/运行时目录与临时交接文件在 Unix 下统一执行 `0o700`/`0o600`、`create_new(true)` 与 `O_NOFOLLOW`, 并在调用 `chmod` (`set_permissions`) 之前先以 `symlink_metadata` 核验 `!is_symlink() && is_dir()` 与属主 `uid == geteuid()`;
   - 全部本地配置、清单、管道与 socket 读取必须设置显式字节上限 (`.take(max + 1)`), 内部子命令浮点坐标/尺寸参数必须校验 `is_finite()` 与正值上界。
4. **常驻/长生命周期进程子进程回收**:
   - 从长生命周期进程 (如热待机、GUI 设置/历史面板、后台队列 worker) 派生的分离式子进程必须通过非阻塞收割机制回收退出码 (禁止直接 `mem::forget(child)` 遗留 `<defunct>` 僵尸进程, 亦禁止修改进程全局 `SIGCHLD = SIG_IGN` 破坏同步 `child.wait()`)。

## 5. 构建、版本与三端分发蓝图

Rust CLI 工具不通过 npm registry 与 `.mjs` 垫片包装分发, 避免额外 JS 运行时依赖并保证毫秒级启动:

1. **版本与 Tag 规则**:
   - 遵循 SemVer 独立版本 (`packages/<name>/Cargo.toml`), 未就绪期间固定保留 `publish = false` 防误发 crates.io;
   - 发布 Tag 格式为 `<crate>@v<x.y.z>` (与 TS 包的 `@iyowei/<pkg>@<x.y.z>` 天然隔离不冲突)。
2. **三端 6 目标编译矩阵**:
   - macOS: `aarch64-apple-darwin` (Apple Silicon)、`x86_64-apple-darwin` (Intel), 强制各自独立打包分发 (禁止发布混合 Universal 二进制, 避免 Apple Silicon 机器安装 Intel 架构包, 并通过 `lipo -info` 单架构门禁校验);
   - Windows: `x86_64-pc-windows-msvc`、`aarch64-pc-windows-msvc`;
   - Linux: `x86_64-unknown-linux-gnu`、`aarch64-unknown-linux-gnu`。
3. **发行资产与安装器对接**:
   - 每次 Release 在 GitHub Releases 挂载各目标压缩归档 (`.tar.gz` / `.zip`) 及统一的 `SHA256SUMS` 校验清单;
   - 扩展 [tools.manifest.json](../../tools.manifest.json) 与 [scripts/homebrew-formula.ts](../../scripts/homebrew-formula.ts), 为 Rust CLI 标记原生二进制通道 (`runtime: "native-binary"`, 不声明 `depends_on "bun"`), Homebrew Formula 直接下载对应平台归档安装二进制至 `bin/`;
   - 根目录 [install.sh](../../install.sh) 与 [install.ps1](../../install.ps1) 对原生二进制条目跳过 JS 运行时探测与下载, 直接校验 `SHA256SUMS` 后落盘至标准用户二进制目录并写 `.clis-install.json` 来源标记。

## 6. 修订记录

| 日期       | 修订                                                                                                                                                                                                                          |
| ---------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-18 | 初稿: 确立复用于 `packages/*` 的 Rust Workspace 目录布局、Crate 分类与依赖方向、跨 CLI 契约对齐清单、门禁接入与三端原生分发蓝图 (对应 [ADR 0042](../adrs/0042-rust-workspace-and-native-cli-ecosystem.md))                    |
| 2026-12-18 | 新增 §4.5「原生 CLI 性能、内存与安全交付基线」, 将产物新鲜度与 `taut` 门禁、FFI `catch_unwind` / `unsafe` 自包含校验、Unix 私有目录/文件防软链与有界读取、长生命周期子进程回收及平台条件依赖沉淀为全仓原生 CLI 通用规范       |
| 2026-12-19 | 同步 §4.3 GitHub Actions 三平台 Rust CI 正式落地状态 (`hashFiles('Cargo.toml') != ''` 守卫、Linux `libegl-dev`/`libpipewire-0.3-dev`/`cmake`/`nasm`、Windows `nasm`+`perl`、Cargo `target` 缓存与 `900s` `lint-rust.ts` 超时) |
| 2026-12-22 | 新增 §3.6~3.9: 固化 `fan-cli` 级视觉体系与零黑话诊断、有界缓存 TTL 治理 (`cache`)、Rayon 多核确定性并行 (`-j 0 == -j 1`) 以及 `bun run new:tool <name> --lang rust` (`ts`/`rust` 协商脚手架) 全仓标准                         |
| 2026-12-27 | §4.3 升级三端 Cargo 缓存至 `Swatinem/rust-cache@v2` (`cache-on-failure: 'true'`), Linux `verify` 接入 `mold` 链接器自探针加速, 根 `Cargo.toml` 新增 `[profile.release-fast]` (薄 LTO + 16 codegen-units) 供本地高频验证       |
