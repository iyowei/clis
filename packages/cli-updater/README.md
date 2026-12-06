# `@iyowei/cli-updater`

> 仓内私有共享库 (`"private": true`, `"clisRole": "shared-lib"`, 不单独发布到 npm)。

零外部依赖的跨包管理器自更新与自卸载引擎, 由本仓全部 7 个 CLI 包 (`@iyowei/fan-cli`、`@iyowei/wake-cli`、`@iyowei/doze-cli`、`@iyowei/sweep-cli`、`@iyowei/codd-cli`、`@iyowei/rim-cli`、`create-clis`) 通过 `devDependencies` 引入并在构建期全量内联进各自单文件产物 (`dist/cli.js` / `dist/create-clis.js`), 统一承载 `update` 与 `uninstall` 子命令, 并与 `@iyowei/cli-i18n` 协同支持中英双语输出 (`--lang <system|en|zh>`)。

## 核心能力与安全防线

- **跨安装器识别**: 按磁盘真实落位路径自动识别全局安装 (`bun`、`npm`、`pnpm`、`yarn`、`volta`)、Homebrew Formula 安装 (`homebrew`: 识别 Apple Silicon `/opt/homebrew/Cellar`、Intel `/usr/local/Cellar`、Linuxbrew 及自定义 `HOMEBREW_CELLAR` / `HOMEBREW_PREFIX`, 从 `INSTALL_RECEIPT.json` 解析 `source.tap` 并执行 `brew upgrade` / `brew reinstall` / `brew uninstall`, 升级后经 `opt/<formula>` 软链复核生效版本)、一键脚本独立安装 (`standalone`: 通过应用根下 `.clis-install.json` 识别, 在线下载 tarball 并校验 SRI (`sha512` / `sha256`) 或回退校验 `dist.shasum` (`sha1`) 安全解包与 `dependencies` 补装后原子切换目录; 卸载时同步删除命令入口、应用目录并在末项时回收私有 runtime)、临时执行源 (`npx` / `bunx` / `pnpm dlx` / `yarn dlx` / `deno`)、业务项目本地依赖 (`local-project`: 宿主目录含 `package.json` 的本地 `node_modules` 依赖, 默认拒绝静默改写业务项目锁文件并按锁文件给出项目级升级命令)、本地源码软链态 (自动探测并安全卸载 `~/.local/bin`、`bun link`、`npm link` 等外部源码软链后转装全局最新版, 失败自动回滚) 及无软链本地源码工作树;
- **默认彻底自卸载与声明式工具钩子 (`runSelfUninstall`)**: 按探测到的真实安装源自动路由卸载本体, 默认一并清理工具标准 XDG 配置目录 (`~/.config/<tool>` 或 `%APPDATA%\<tool>`); 各工具独有的清理项与可选保留旗标 (如工具自有后台服务、缓存目录及对应 `--keep-<item>` 旗标) 全部由各 CLI 通过 `hooks.keepFlags` / `hooks.inspect` / `hooks.cleanup` 声明注册, 本库零硬编码任何单一工具概念; 统一支持 `--dry-run` 预览、`--keep-config`、`-y/--yes`、`--json`、`--pm` 与卸载后 `PATH` 多副本残影复查; 源码检出 / `npx` / `bunx` / 本地依赖一律拒绝自卸载, 非 TTY 或 `--json` 未传 `--yes` 拒绝盲删; Windows 独立安装版在卸载最后一个工具或经 `.cmd` 垫片自卸载触发进程句柄锁定时, 通过内部 `scheduleWindowsDelayedRuntimeCleanup` (`uninstall-win32-cleanup.ts`, DI 回调属性名 `scheduleDelayedCleanup`, 经 `cmd.exe /d /s /c "start \"\" /b powershell.exe ... -EncodedCommand ..."` 逃逸 Windows Job Object 并通过 `CLIS_CLEANUP_*` 与 `ReparsePoint` 守卫完成退出后清理) 延迟回收私有运行时与 `.cmd` 入口, 并在 `--json` 成功载荷中以 `scheduledRemovalPaths` 如实上报延迟清理路径 (详见 [供应链校验与子进程隔离](https://github.com/iyowei/clis/blob/main/packages/cli-updater/docs/designs/supply-chain-and-isolation.md) 与 [ADR 0032](https://github.com/iyowei/clis/blob/main/docs/adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md));
- **家目录源配置按管理器分流**: 严格按目标包管理器读取家目录源与同源鉴权配置 (`bun` 优先读取 `~/.bunfig.toml` 并回退 `~/.npmrc`; `npm` / `pnpm` / `yarn` / `volta` 仅读取 `~/.npmrc`, 绝不混读 `~/.bunfig.toml`; 未确定管理器时优先 `~/.npmrc` 回退 `~/.bunfig.toml`), 且绝不读取当前工作目录配置防劫持;
- **隔离执行与子进程环境净化**: 子进程强制在独立临时空目录执行 (隔绝当前工作目录的 `.npmrc` / `.yarnrc.yml` / `bunfig.toml` / `package.json` 污染), 并通过 `buildIsolatedEnv` 剥离 `npm_execpath`、`npm_lifecycle_event`、`npm_lifecycle_script`、`npm_package_json`、`INIT_CWD` 等宿主生命周期残留变量 (探测子进程额外注入 `COREPACK_ENABLE_DOWNLOAD_PROMPT=0` 防阻塞挂起); PATH 仅按绝对目录解析防 cwd 劫持; Windows 优先直调 `node.exe` + JS 入口规避 `.cmd` 壳层风险;
- **静默捕获与进度接管**: 默认异步捕获 (64 KiB 环形尾部防 OOM) + TTY 旋转流光 (`renderShimmerText` 跑马灯) 指示器, 失败展开净化后的底层日志, 传 `--verbose` 实时透传原始输出。

## 公开导出 (`src/index.ts`)

入口为 `src/index.ts` (编译产物 `dist/index.js` + `dist/index.d.ts`), 仅暴露 6 个值导出与 10 个稳定类型 (内部来源探测、tarball 解包与进程隔离实现不从顶层 barrel 泄漏; 详细设计见 [包级文档入口](https://github.com/iyowei/clis/blob/main/packages/cli-updater/docs/README.md) 与 [仓库文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)):

- **值导出 (6)**:
  - `runSelfUpdate(options)` / `readPackageMeta`: `update` 子命令主编排入口与包元数据解析;
  - `UPDATE_VALUE_FLAGS`: `update` 子命令带值旗标集合;
  - `runSelfUninstall(options)` / `UNINSTALL_VALUE_FLAGS`: `uninstall` 自卸载主编排入口与带值旗标集合;
  - `isWithinDir(child, parent)`: 跨平台路径边界归属判定原语。
- **类型导出 (10)**:
  - 更新编排: `PackageMeta`、`SelfUpdateRunOptions`、`UpdateIO`、`UpgradePlanExecutor`;
  - 卸载编排与钩子: `UninstallKeepFlagSpec`、`SelfUninstallRunOptions`、`UninstallConfirmResult`、`UninstallExtraHooks`、`UninstallHookCleanupResult`、`UninstallHookPlanItem`。

## 环境变量

- `<TOOL>_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY` (空串或未设时自动回退 `npm_config_registry`): 覆盖默认 npm 注册表地址 (优先级低于显式 `--registry`, 高于目标包管理器对应的家目录配置, 与一键安装脚本环境变量前缀对齐);
- `HOMEBREW_CELLAR` / `HOMEBREW_PREFIX` / `VOLTA_HOME` / `BUN_INSTALL` (`BUN_INSTALL_GLOBAL_DIR`) / `PNPM_HOME` / `NPM_CONFIG_PREFIX` (空串或未设时自动回退 `npm_config_prefix`): 自定义包管理器与 Homebrew 安装根目录探测线索;
- `PATH` / `Path`、`ComSpec` / `COMSPEC` 与 `SystemRoot` / `SYSTEMROOT` / `WINDIR` / `windir` (Windows): 首选变量为空串或纯空白时自动回退备选大小写变量 (`pickComSpec` 最终回退 `C:\Windows\System32\cmd.exe`, 绝不回退裸 `cmd.exe`; `scheduleWindowsDelayedRuntimeCleanup` 找不到磁盘绝对路径时直接返回 `false`), 用于绝对路径解析 `cmd.exe` 与 `powershell.exe`;
- `CLIS_ENTRY_ARGV1`: 由各 CLI 启动器或 Windows `.cmd` 垫片 (`%~f0`) 透传的原始入口路径, 用于识别 `bun link` / `npm link` 外部软链及判定当前进程是否经待卸载 `.cmd` 垫片拉起 (触发延迟清理);
- `NO_COLOR` / `TERM=dumb`: 禁用终端 ANSI 颜色转义并同时关闭 `stderr` 动态旋转指示器 (`stderrSupportsSpinner` 委托 `supportsStreamColor`), 严格降级为纯文本。
