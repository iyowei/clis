<!-- BEGIN:turborepo-agent-rules -->

# This is NOT the Turborepo you know

Turborepo configuration, task behavior, and CLI commands can vary between installed versions and may differ from your training data. Resolve the `turbo` package from this file's directory or relevant workspace; in monorepos, it may not be visible from the repository root. For example, run `node -p "require.resolve('turbo/package.json')"` from a workspace that depends on `turbo`.

Read `docs/README.md` inside that installed package first, then read the relevant pages from its `docs/` directory before changing Turborepo configuration or commands. Heed deprecation notices. These bundled docs match the installed package version and are available without network access.

This block is written and re-added by `turbo` before repository-scoped commands when an AI agent is detected. In the Turborepo source repository, its template is defined in `crates/turborepo-cli/src/cli/agent_guidance.rs`. Removing the managed block while updates are enabled means a later qualifying invocation will add it again. Set `"agentGuidance": false` in the root `turbo.json` or `turbo.jsonc` to opt out; this does not remove an existing block. Keep the block committed with your work to avoid an uncommitted change on the next agent invocation.
<!-- END:turborepo-agent-rules -->

# 仓库导航 (供 AI Agent 与人类读者)

> 本仓库是 CLI 工具集合仓 (仓库名 `iyowei/clis`; 边界与结构见 [集合仓定位](docs/designs/collection-positioning.md))。文档采用极简两级结构 (见 [文档分层协议](docs/designs/docs-layering.md) 与 [ADR 0019](docs/adrs/0019-two-tier-package-owned-docs.md))。

## 文档分层与读取路径

- **仓库级文档 (`docs/`)**: 纯工程治理与脚手架机制, 从 [文档总索引](docs/README.md) 进; 仓库级设计入口是 [设计文档索引](docs/designs/README.md), 仓库级工程 ADR 入口是 [docs/adrs/README.md](docs/adrs/README.md);
- **包级 / 产品文档 (`packages/<pkg>/docs/`, 按需创建)**: 每个工具产品的整体设计与产品 ADR 全部内聚在其主包 (API 包) 下 (`packages/sweep/docs/README.md`、`packages/codd/docs/README.md`、`packages/fan/docs/README.md`、`packages/wake/docs/README.md`、`packages/rim/docs/README.md`、`packages/doze/docs/README.md`、`packages/redd/docs/README.md`); CLI 薄壳从包按需仅保留命令面契约 (`packages/sweep-cli/docs/README.md`、`packages/codd-cli/docs/README.md`、`packages/fan-cli/docs/README.md`、`packages/wake-cli/docs/README.md`、`packages/rim-cli/docs/README.md`、`packages/doze-cli/docs/README.md`、`packages/redd-cli/docs/README.md`), 社区宣传文案按需存放于 `packages/<cli>/docs/social.txt`, 无独立包内文档的包 (如 `create-clis`) 不建空壳目录;
- **ADR 编号全局唯一、永不重编**: 仓库级工程 ADR 留在 `docs/adrs/`, 产品 ADR 随主包住在 `packages/<pkg>/docs/adrs/`, 引用闸门联合扫描两级并拦截重号;
- **读取顺序**: 总索引 (`docs/README.md`) → 仓库级设计或对应产品主包 `packages/<pkg>/docs/README.md` → 明细。

## 结构事实

- 默认双包范式与三类包判定见 [包分类与发布协议](docs/designs/package-classification.md); 包间依赖方向由 `scripts/lint-dependency-direction.ts` 物理强制 ([依赖方向纪律](docs/designs/dependency-direction.md));
- 通用多技术栈清理器双包为 `packages/sweep` (`@iyowei/sweep`) 与 `packages/sweep-cli` (`@iyowei/sweep-cli`, 命令 `sweep`, 配置环境变量 `SWEEP_CONFIG`, 默认路径 `~/.config/sweep/config.json`);
- **工程闸门链**: 只有一份步骤清单, 就是 `scripts/ci.ts` (本地全链、pre-push、CI 与 Release 前置门禁共用; Release 获批后额外经 `--only npm-trust` 跑 OIDC 凭据预检, 见 [开发指南](docs/development.md)「发布」章); 跨 OS 改动推送前可按需经 `bun run ci:remote -- --host <ssh-host>` (`scripts/ci-remote.ts`, 亦支持 `REMOTE_CI_HOSTS`) 在真实远端 Windows / Linux 主机执行等价预演;
- **跨工作区 CLI 契约与共享原语**: 工作区全部带 `bin` 的 CLI 包均受 [lint-cli-contracts.ts](scripts/lint-cli-contracts.ts) (`scripts/ci.ts` 的 `lint:cli` 并行闸门, 含英文 `--lang en` / `--lang en --json` 零 CJK 校验) 物理约束, 具体契约项以该脚本为准; 全部工具元数据统一登记在 [tools.manifest.json](tools.manifest.json), 由 `bun run sync:tools` (`scripts/sync-tools.ts`, 闸门 `lint:tools`) 单源同步单包与根安装器, 新增工具走 `bun run new:tool <name>`; 原生 C11 (`packages/fan/native/`) 格式化与静态分析由 `bun run lint:c` / `bun run format:c` (`scripts/lint-native-c.ts`, 闸门 `lint:c`) 物理守卫; 通用帮助视觉原语 (`HELP_RULE` / `createHelpStyles` / `formatExitAndDocsSection`) 由 `@iyowei/cli-i18n` 单源导出, `update` / `uninstall` 带值旗标 (`UPDATE_VALUE_FLAGS` / `UNINSTALL_VALUE_FLAGS`) 由 `@iyowei/cli-updater` 单源导出;
- **原生 Rust CLI 交付门禁**: 原生 Rust CLI (如 `packages/snap`) 交付前须重新构建 `release` 产物, 并执行 `packages/snap/scripts/verify-release.sh` 与 `taut packages/snap --only copy,artifact --lang en --json` 校验二进制新鲜度、单架构/系统库纯净度、零拷贝热边界、英文契约零 CJK 与内核隔离, 完整工作区规范见 [Rust Workspace 治理与原生 CLI 工程标准](docs/designs/rust-workspace-governance.md);
- 提交信息与发布链约定见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## GitHub Actions 跨平台稳定性防线 (AI Agent 必守)

> 远端 CI (`.github/workflows/ci.yml`) 同时在 `ubuntu-latest`、`windows-latest`、`macos-latest` 冷启动虚拟机下并发验证。所有可机检红线均已由 `scripts/ci.ts` 及配套静态闸门物理强制 (`lint:platform` 16 项跨平台红线见 [lint-cross-platform.ts](scripts/lint-cross-platform.ts)、`lint:lockfile` 锁文件同步见 [lint-lockfile.ts](scripts/lint-lockfile.ts)、`lint:refs` 文档入链与排版见 [lint-doc-references.ts](scripts/lint-doc-references.ts)、脚手架骨架纯白名单自证见 `template-manifest.test.ts`、`npm pack` 发行白名单见各包 `verify-release.test.ts` 与 `readPackFiles`, 运行时隔离 `HOME` 与宿主机 `arp`/`ip` 诱饵见 [ci.ts](scripts/ci.ts)), 具体规则以各闸门源码为准, 此处不复述。每次远端 CI 出现新类型跨平台失败, 先根治再直接沉淀规则进 `scripts/ci.ts` 或静态闸门, 下方仅保留尚未静态化的跨 OS 语义与运维约定:

1. **纯函数路径风味与平台解耦 (防本地 macOS 绿、Linux/Windows 红)**:
   - 纯函数与单测构造固定路径样例 (如 `/Users/demo/...` 或 `C:\Users\demo\...`) 时显式传 `POSIX_STYLE`/`WIN32_STYLE` 或 `path.posix`/`path.win32`, `platform` 参数须贯穿内部所有平台逻辑, Windows 盘符前缀 (如 LCOV `SF:`) 做大小写无关比对; OS 专属硬件/守护入口 (`AppleSMC` / `LaunchDaemon`) 须可注入解耦 (`platform`/`transport`/`persistOps`), 宿主机黑盒测试按 `process.platform` 守卫;
2. **子进程时延、隔离对比与无外网约束**:
   - 并发 3~4 核冷启动 VM 易超默认 `5s`, 外部进程显式设充裕超时 (`20_000`~`60_000ms`) 与 `stdin: 'ignore'`; 对比 `--help`/`-h` 等含隔离家目录路径的多次输出须复用同一隔离目录; 单测严禁依赖真实外网请求;
3. **Release 半途失败后的并轨收口 (CI 无法代做的 git 运维)**:
   - 若 `.github/workflows/release.yml` 在 `@semantic-release/git` 已推入版本提交/tag 后失败, 推送修复前须先 `git fetch` 并轨再经 `bun install` 校准 `bun.lock`, 并为对应包补一条 `fix:`/`chore:` 提交触发补发。
