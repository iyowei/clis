# ADR 0042: 复用 `packages/*` 目录接纳 Rust Workspace 以承载零常驻原生 CLI

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [工程, 架构, Rust, 多语言]
> **影响范围**: [Cargo.toml, packages/snap, scripts/lint-doc-shared.ts, scripts/ci.ts, lefthook.yml]

---

## 上下文与问题 (Context & Problem)

`iyowei/clis` 自立仓以来一直以 TypeScript + Bun 优先双运行时作为主体工程底座 ([ADR 0006](0006-dual-runtime-bun-first.md)、[ADR 0009](0009-npm-distribution-form.md))。这一形态服务配置编译、容器装配、站点门禁与远程电源控制等纯 CLI 工具非常顺手, 但当仓内开始孵化需要**全局快捷键唤起、毫秒级冷启动、零常驻内存开销与三端原生图形叠加层**的系统工具 (首个目标产品为跨平台截图与标注 CLI `snap`) 时, 既有纯 JS / npm 分发架构暴露出三类难以调和的摩擦:

1. **热键冷启动与运行时常驻包袱**: 用户通过 `skhd`、Shortcuts、Karabiner-Elements、AutoHotkey 或 Wayland 快捷键高频触发交互工具时, 每次经过 `.mjs` 启动器探测并冷启动 Bun 或 Node 解释器会带来可感知的延迟与几十 MB 起步的运行时基线内存; 编译型单二进制可将冷启动压缩至几毫秒。
2. **三端 GUI 与系统底层 FFI 边界**: 跨平台屏幕采集 (`ScreenCaptureKit` / Windows Graphics Capture / X11 & Wayland)、全局窗口列表枚举与无边框高置顶画布渲染需要直接调用操作系统原生图形与系统 API。维持双运行时 npm 纯包路线无法支撑此类三端桌面渲染与实时 2D 矢量交互。
3. **复用既有仓库骨架与目录体系的硬约束**: 新生态成员应当直接复用既有 `packages/<name>/` 与 `packages/<name>/docs/` 结构、跨 CLI 命令面契约 ([ADR 0028](0028-cross-cli-contract-and-json-envelope.md)、[ADR 0031](0031-native-library-locale-and-sigint-contract.md))、全局 ADR 唯一编号 ([ADR 0019](0019-two-tier-package-owned-docs.md)) 与统一门禁, 不另开平行顶层目录增加认知分叉。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 新建平行顶层目录 `crates/` 存放 Rust 工具及文档]**

放弃理由: 仓内全部产品源码、产品文档与产品 ADR 都统一收口在 `packages/<name>/` 下; 另辟 `crates/<name>/docs/` 会破坏「仓根 `docs/` + 包内 `packages/<name>/docs/`」两级目录的单一心智, 并迫使引用闸门与导航脚本多维护一套平行的 `crates/` 目录扫描分支。

**[方案 B: 维持 `packages/<name>` + `packages/<name>-cli` TS 混合双包, 仅以 N-API 或子进程包装 Rust 二进制]**

放弃理由: 每次通过全局快捷键触发仍须先拉起 Bun/Node 执行 `.mjs` 启动器, 随后再派生或加载原生图形二进制, 平白叠加 JS 运行时冷启动与内存占用; 同时把三端预编译 GUI 原生资产塞进 npm tarball 分发既笨重又破坏「轻盈 npm 单文件 JS 包」边界 ([ADR 0029](0029-unified-installer-and-homebrew-distribution.md))。

**[方案 C: 另起独立 Git 仓库 (`iyowei/snap`), 不进入 `clis` monorepo]**

放弃理由: 会立刻割裂文档与 ADR 全局编号体系、迫使作者在两个仓库重复维护三端工程闸门、安装器/Homebrew 发布管线以及统一的 `--json` / `--lang` / 80 列帮助契约, 违背[集合仓定位](../designs/collection-positioning.md)「同仓沉淀、统一基建」的初衷。

**[方案 D: 沿用 `fan` 的 `packages/<pkg>/native/` 纯 C11 嵌入式助手模式 ([ADR 0026](../../packages/fan/docs/adrs/0026-native-macos-c-helper.md))]**

放弃理由: `fan-helper` 是仅面向 macOS AppleSMC 的单一无界面 285 KB C 助手; 跨平台截图与标注工具需同时支持 macOS、Windows 与 Linux 三端多架构、窗口事件循环、2D 矢量软渲染与沙箱插件宿主, 需要 Rust Cargo 依赖治理与三端原生编译链。

## 决策与理由 (Decision & Why)

采用**同目录多生态并存 (`packages/*` 统一容纳 TS 包与 Rust 包)**, 通过清单元数据显式区分归属, 实现零新目录、零重复基建:

1. **统一落位 `packages/<name>/` 与仓根 Cargo Workspace 显式成员登记**:
   - 在仓库根设立 `Cargo.toml` (`[workspace]`, `resolver = "2"`), **显式枚举** `members = ["packages/snap"]` (不写 `packages/*`, 避免误扫 TS 包);
   - Rust 包 (`packages/<name>/`) 内只放 `Cargo.toml` 与 Rust 源码, **不放 `package.json`**。由于 [workspace.ts](../../scripts/lib/workspace.ts) 的 `listWorkspacePackages` 与 Bun/Turbo 天然忽略无 `package.json` 的目录, TS 构建、依赖方向检查与 `multi-semantic-release` 完全零干扰。
2. **100% 复用既有两级文档与全局 ADR 体系**:
   - Rust 包的产品设计与产品 ADR 直接复用 `packages/<name>/docs/` (例如 [snap 产品文档入口](../../packages/snap/docs/README.md));
   - [scripts/lint-doc-references.ts](../../scripts/lint-doc-references.ts) 无需新增目录分支, 原封不动自动扫描全部 `packages/*/docs/adrs/` 完成全局四位 ADR 防重号与幽灵编号检查; 仅需在 [scripts/lint-doc-shared.ts](../../scripts/lint-doc-shared.ts) 将 Cargo 构建产物目录 `target` 加入 `SKIP_DIRS`。
3. **跨 CLI 契约 100% 同源对齐 ([ADR 0028](0028-cross-cli-contract-and-json-envelope.md) / [ADR 0031](0031-native-library-locale-and-sigint-contract.md))**:
   - 仓内所有 Rust CLI 遵守与 TS CLI 完全一致的用户与 Agent 契约: `-V` / `--version` 精确输出版本、`--help` 与 `-h` 逐字一致且 `NO_COLOR=1` 零 ANSI、中英双语帮助页每行东亚显示宽度 `<= 80` 列且含退出码分区、`--lang zh|en|system` (英文模式下零 CJK 字符)、公共控制面与新工具领域命令从第 1 天起统一 `{ ok: true, ... }` / `{ ok: false, error: { code, message } }` JSON 信封、`--json` 下禁止阻塞等待交互、`SIGINT` 取消退出 `130` 并返回 `CANCELLED`;
   - 遵循 YAGNI 原则, 首个 Rust CLI (`snap`) 先在内部按模块化原语实现上述契约; 待第二个 Rust CLI 入仓出现复用需求时, 再抽离仓内私有共享库 (`packages/clis-rs-core`, `publish = false`), 对标 TS 侧 `@iyowei/cli-i18n` / `@iyowei/cli-tty`。
4. **单源工程闸门与 `create-clis` 零污染防线**:
   - 仿照 [lint-native-c.ts](../../scripts/lint-native-c.ts) 的存在性守卫设计: 新增 `scripts/lint-rust.ts` (封装 `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo test --workspace`), 经 `whenExists: 'scripts/lint-rust.ts'` 接入 [scripts/ci.ts](../../scripts/ci.ts), 并在 [lefthook.yml](../../lefthook.yml) 仅对存在 `scripts/lint-rust.ts` 且暂存 `*.rs` 时触发增量 `cargo fmt`;
   - 由于 `create-clis` 直接快照 `scripts/ci.ts` 与 `lefthook.yml` 而不将 `Cargo.toml` 或 `scripts/lint-rust.ts` 纳入白名单, 基于脚手架生成的新纯 TS 项目自动跳过 Rust 门禁, 保持零模板污染。
5. **独立三端原生分发通道与未首发隔离**:
   - 尚未正式发版的 Rust 包在 `Cargo.toml` 中设置 `publish = false` 维持隔离;
   - 公开发版时通过 GitHub Actions 在 `macos-latest`、`windows-latest` 与 `ubuntu-latest` 产出 6 目标三元组 (`aarch64`/`x86_64` 组合 `apple-darwin`/`pc-windows-msvc`/`unknown-linux-gnu`) 预编译二进制归档与 `SHA256SUMS`, 并按 `tools.manifest.json` 的扩展原生二进制描述对接 Homebrew 原生 Formula (不依赖 `bun`) 及 `install.{sh,ps1}` 直装通路。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **目录与文档体系零分裂**: 人与 AI 只需记住唯一位置 `packages/<pkg>/`, 既有 [lint-doc-references.ts](../../scripts/lint-doc-references.ts) 与 `docs-layering.md` 规则零改写即生效;
- **保持既有 TS 工具零回退**: TS 工具链只认带 `package.json` 的目录, 原生 Rust 包与其天然隔离, 零重构迁移税;
- **解锁三端毫秒级原生系统工具**: 编译型单二进制消除解释器冷启动与常驻内存开销。

**代价与边界**

- **新增 Rust 包需显式登记到根 `Cargo.toml`**: 由于 `packages/*` 内混居 TS 包, 无法使用通配符 `members = ["packages/*"]`, 每新增一个 Rust 包需顺手把 `packages/<name>` 加入根 `Cargo.toml` `members` 数组;
- **CI 工具链与双发布编排**: 三端 CI 需逐步补齐 Rust toolchain 与 Cargo cache, 发布链与 TS npm 包分通道管理。

## 验证方式与关联引用 (Validation & References)

**工程核验**

1. `scripts/lint-doc-shared.ts` 将 `target` 纳入 `SKIP_DIRS`; `scripts/lint-doc-references.ts` 与 `scripts/lint-doc-examples.ts` 自动覆盖 `packages/snap/docs/` 全部文档零断裂、零孤儿文档、零全角标点违规;
2. `bun scripts/lint-rust.ts --check` 与 `bun test ./scripts/lint-rust.test.ts` 验证格式化、`clippy` 零告警、单测及无 `Cargo.toml` 新仓静默跳过语义;
3. `bun scripts/lint-dependency-direction.ts` 与 `bun scripts/lint-lockfile.ts` 验证共存于 `packages/` 下的无 `package.json` Rust 目录对既有 TS 闸门零影响。

**关联引用**

- 仓库级治理细节: [Rust Workspace 治理与原生 CLI 工程标准](../designs/rust-workspace-governance.md)、[文档分层协议](../designs/docs-layering.md)、[包分类与发布协议](../designs/package-classification.md)、[依赖方向纪律](../designs/dependency-direction.md)
- 前置与关联仓级 ADR: [ADR 0006](0006-dual-runtime-bun-first.md)、[ADR 0019](0019-two-tier-package-owned-docs.md)、[ADR 0028](0028-cross-cli-contract-and-json-envelope.md)、[ADR 0029](0029-unified-installer-and-homebrew-distribution.md)、[ADR 0031](0031-native-library-locale-and-sigint-contract.md)
- 首个 Rust 产品文档入口: [snap 产品文档入口](../../packages/snap/docs/README.md)
