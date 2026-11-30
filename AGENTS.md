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
- **包级 / 产品文档 (`packages/<pkg>/docs/`, 按需创建)**: 每个工具产品的整体设计、协议套件与产品 ADR 全部内聚在其主包 (API 包) 下 (`packages/sweep/docs/README.md`、`packages/codd/docs/README.md`); CLI 薄壳从包按需仅保留命令面契约 (`packages/sweep-cli/docs/README.md`、`packages/codd-cli/docs/README.md`), 无独立包内文档的包 (如 `create-clis`) 不建空壳目录;
- **ADR 编号全局唯一、永不重编**: 仓库级工程 ADR 留在 `docs/adrs/`, 产品 ADR 随主包住在 `packages/<pkg>/docs/adrs/`, 引用闸门联合扫描两级并拦截重号;
- **读取顺序**: 总索引 (`docs/README.md`) → 仓库级设计或对应产品主包 `packages/<pkg>/docs/README.md` → 明细。

## 结构事实

- 默认双包范式与三类包判定见 [包分类与发布协议](docs/designs/package-classification.md); 包间依赖方向由 `scripts/lint-dependency-direction.ts` 物理强制 ([依赖方向纪律](docs/designs/dependency-direction.md));
- 通用多技术栈清理器双包为 `packages/sweep` (`@iyowei/sweep`) 与 `packages/sweep-cli` (`@iyowei/sweep-cli`, 命令 `sweep`, 配置环境变量 `SWEEP_CONFIG`, 默认路径 `~/.config/sweep/config.json`, 当前均标 `"private": true` 隔离于自动发布链之外);
- **工程闸门链**: 只有一份步骤清单, 就是 `scripts/ci.ts` (本地全链、pre-push、CI 与 Release 前置门禁共用; Release 获批后额外经 `--only npm-trust` 跑 OIDC 凭据预检, 见 [开发指南](docs/development.md)「发布」章); 跨 OS 改动推送前可按需经 `bun run ci:remote -- --host <ssh-host>` (`scripts/ci-remote.ts`, 亦支持 `REMOTE_CI_HOSTS`) 在真实远端 Windows / Linux 主机执行等价预演;
- **跨工作区 CLI 契约与共享原语**: 工作区全部带 `bin` 的 CLI 包均受 [lint-cli-contracts.ts](scripts/lint-cli-contracts.ts) (`scripts/ci.ts` 的 `lint:cli` 并行闸门) 物理约束, 具体契约项以该脚本为准; 通用帮助视觉原语 (`HELP_RULE` / `createHelpStyles` / `formatExitAndDocsSection`) 由 `@iyowei/cli-i18n` 单源导出, `update` 带值旗标 (`UPDATE_VALUE_FLAGS`) 由 `@iyowei/cli-updater` 单源导出;
- **仓内确定性工程技能 (`.agents/skills/`)**: [determinism-audit](.agents/skills/determinism-audit/SKILL.md) (技能确定性审计)、[extract-shared-package](.agents/skills/extract-shared-package/SKILL.md) (跨包共享库提炼与退化回收闭环)、[harden-loop](.agents/skills/harden-loop/SKILL.md) (多轮确定性功能加固与对抗验真闭环) 与 [perf-loop](.agents/skills/perf-loop/SKILL.md) (多维度性能调优闭环);
- 提交信息与发布链约定见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## GitHub Actions 跨平台稳定性防线 (AI Agent 必守)

> 本地 `pre-push` 仅在单一开发宿主机 (常驻热缓存的 macOS) 执行, 而远端 CI (`.github/workflows/ci.yml`) 同时在 `ubuntu-latest`、`windows-latest`、`macos-latest` 冷启动虚拟机与隔离空 `HOME` 下并发验证。所有代码与测试改动提交前必须逐条自检以下五道红线, 并受 [lint-cross-platform.ts](scripts/lint-cross-platform.ts) (`lint:platform` 并行闸门) 与 [lint-lockfile.ts](scripts/lint-lockfile.ts) (`lint:lockfile` 并行闸门) 物理拦截 (每次远端 CI 出现新类型跨平台失败, 都须先根治再沉淀规则进静态闸门, 防止同类错误二次登台):

1. **禁止隐式绑定宿主机路径风味与平台门控 (防本地 macOS 绿、Windows/Linux 红)**:
   - 纯函数与单测一旦构造固定路径样例 (如 `/Users/demo/...` 或 `C:\Users\demo\...`), 必须显式传入对应的路径风味 (`POSIX_STYLE` / `WIN32_STYLE` 或 `path.posix` / `path.win32`), 且解耦后的 `platform` 参数必须同时管住内部的 `fileURLToPath(..., { windows })` 与 `resolve`, 严禁表面注入 `platform` 却在内部继续隐式读取宿主默认 `process.platform`;
   - 仅特定 OS 支持的硬件或守护能力 (如 macOS AppleSMC / `LaunchDaemon`), 业务入口必须允许通过参数注入 (`platform` / `transport` / `persistOps`) 解耦宿主平台判定, 真实宿主机黑盒测试须按平台条件守卫 (`process.platform === 'darwin'`);
   - 对运行期动态路径 (如 `os.homedir()` / `APPDATA` 派生路径) 做裁剪、缩写或家目录前缀折叠时, 严禁调用 `path.posix.basename` / `path.posix.dirname` 或仅按 `/` 切分拼接, 必须按 `[\\/]+` 切分或显式按宿主平台风味 (`path.posix` / `path.win32`) 处理; Windows 下盘符大小写可能不一致 (`d:\...` vs `D:\...`), 剥离根前缀 (如 LCOV `SF:`) 时须对盘符前缀做大小写无关比对;
2. **隔离家目录必须覆盖 Windows 全套环境变量与大小写回退**:
   - Windows 下 `os.homedir()` 读 `USERPROFILE`, 应用配置读 `APPDATA` / `LOCALAPPDATA`, 且环境变量名存在 `PATH`/`Path`、`ComSpec`/`COMSPEC` 差异 (空串不得阻断备选变量回退, 一律用 `env.X?.trim() || fallback` 禁止裸 `??`);
   - 任何单测或 E2E 子进程重写 `HOME` 隔离配置状态时, 必须同步设置 `USERPROFILE: home`、`APPDATA: join(home, 'AppData', 'Roaming')`、`LOCALAPPDATA: join(home, 'AppData', 'Local')` 与 `XDG_CONFIG_HOME: join(home, '.config')`, 预建 `AppData/Roaming` 与 `AppData/Local` 目录, 并在克隆 `process.env` 时按大小写无关去重被覆写的键, 严防穿透 runner 真实目录或 Windows 环境块重键;
   - 等价性对比单测 (如 `--help` / `-h` 输出一致性校验) 若输出含隔离家目录派生路径及其截断片段, 多次对比调用必须复用同一隔离家目录, 严禁对各自 `mkdtempSync` 随机目录产生的输出直接做全文本相等断言;
3. **敬畏 CI 冷启动 VM、高并发 I/O 与 Windows `cmd.exe` 转义陷阱 (严禁裸奔 5000ms 默认超时)**:
   - GitHub Actions 虚拟机无热缓存且 `turbo run test` 多包并发争抢 3~4 核 CPU: macOS `/usr/bin/make` 等 `xcrun` 代理壳层在隔离空 `HOME` 下首次冷启动扫描 Xcode 可能超过 `5s`, `hdiutil`、`npm pack`、多轮子进程 E2E 同样存在秒级波动;
   - 测试调用系统工具时优先直调原生二进制 (如存在时优先取 `/Library/Developer/CommandLineTools/usr/bin/make`) 或注入内存桩; 凡派生外部进程的单测与钩子必须显式声明充裕超时 (`20_000`~`60_000ms`), `spawnSync` 必须带 `timeout` 与非交互 `stdio` (`stdin: 'ignore'`) 防止挂死;
   - **Windows 禁止裸调 `spawnSync(ComSpec, ['/c', cmdText])`**: 缺 `windowsVerbatimArguments: true` 时, Node/Bun 会按 MSVCRT 规则将 `cmdText` 内部双引号转义为 `\"`, 而 `cmd.exe /c` 不解析 `\"` 会原样透传给子进程 (例如 `bun -e "console.log(1)"` 会变成求值裸字符串字面量, 退出码 `0` 却静默输出空串); 凡必须在 Windows 经 `cmd.exe` 执行字符串命令或 `.cmd/.bat`, 必须统一用 `ComSpec?.trim() || COMSPEC?.trim() || 'cmd.exe'` + `['/d', '/s', '/c', \`"${cmdText}"\`]`+`windowsVerbatimArguments: true`, 并抽出纯函数对 `platform: 'win32'` 做跨平台单测锁定;
   - 严禁向跨平台子进程命令行传递大段动态文本 (如 `python3 -c <大脚本>` 或超长 argv): Windows `CreateProcessW` 整条命令行上限仅 `32,767` 字符, 超限会在拉起子进程前直接返回 `status: null`; 大段测试脚手架统一写入临时脚本文件或经 `stdin` 传递, 并在失败断言同时打印 `res.error?.message` 与 `res.stderr`;
4. **消除环境隐式状态依赖 (Locale / TTY / 外网 / 本机配置)**:
   - CI runner 默认无 TTY、英文或 `C.UTF-8` locale 且公网受限: 涉及多语言文案或系统命令输出 (`du` 等) 的测试必须显式固定语言环境 (如 `CLIS_TEST_OS_LOCALE` / `LC_ALL`), 屏蔽开发者本机 `~/.config/<tool>/` 真实配置干扰, 且单测严禁依赖真实外网请求;
5. **严守 `--frozen-lockfile` 与脚手架清单联动**:
   - CI 全任务强制执行 `bun install --frozen-lockfile` (本地由 [lint-lockfile.ts](scripts/lint-lockfile.ts) 离线预检): 每次新增/修改任意 `package.json` 或拉取 `semantic-release` 自动回推的 `chore(release): ... [skip ci]` 版本提交后, 必须执行 `bun install` 校验并同步提交 `bun.lock`; 即使 `.github/workflows/release.yml` 的 `release` 任务失败, 只要 `@semantic-release/git` 已先推入版本提交与 tag, 推送修复前也必须先 `git fetch` 并轨并同法校准 `bun.lock`, 同时为对应包补一条 `fix:` / `chore:` 提交以触发补发;
   - 新增仓内包、顶层配置或文档时, 必须同步登记 `packages/create-clis/scripts/template-manifest.ts` 与 `docs/README.md` 入链, 并遵守仓库中文工程文档半角标点规范 (跑通 `bun scripts/lint-doc-references.ts`);
   - 拆分或增删库包导出模块 `.d.ts` 或构建产物时, 必须同步更新对应包 `scripts/verify-release.ts` 或 `scripts/release-artifact.ts` 中的发行白名单, 且在 `scripts/verify-release.test.ts` 中调用 `scripts/lib/release-verify.ts` 的 `readPackFiles` 对齐真实 `npm pack` 清单, 仅在缺 `dist` 或 `CI_SKIP_PACK_TEST=1` 时跳过, 确保白名单漂移在 `checks` 阶段即被拦截, 严防拖到 `release` 打标后才失败。
