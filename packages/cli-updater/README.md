# `@iyowei/cli-updater`

> 仓内私有共享库 (`"private": true`, `"clisRole": "shared-lib"`, 不单独发布到 npm)。

零外部依赖的跨包管理器自更新与自卸载引擎, 由本仓全部 CLI 包 (`@iyowei/fan-cli`、`@iyowei/wake-cli`、`@iyowei/sweep-cli`、`@iyowei/codd-cli`、`create-clis`) 通过 `devDependencies` 引入并在构建期全量内联进各自单文件产物 (`dist/cli.js` / `dist/create-clis.js`), 统一承载 `update` 与 `uninstall` 子命令, 并与 `@iyowei/cli-i18n` 协同支持中英双语输出 (`--lang <system|en|zh>`)。

## 核心能力与安全防线

- **跨安装器识别**: 按磁盘真实落位路径自动识别全局安装 (`bun`、`npm`、`pnpm`、`yarn`、`volta`)、Homebrew Formula 安装 (`homebrew`: 识别 Apple Silicon `/opt/homebrew/Cellar`、Intel `/usr/local/Cellar`、Linuxbrew 及自定义 `HOMEBREW_CELLAR` / `HOMEBREW_PREFIX`, 从 `INSTALL_RECEIPT.json` 解析 `source.tap` 并执行 `brew upgrade` / `brew reinstall` / `brew uninstall`, 升级后经 `opt/<formula>` 软链复核生效版本)、一键脚本独立安装 (`standalone`: 通过应用根下 `.clis-install.json` 识别, 在线下载 tarball 并校验 SRI SHA-512 / SHA-1 安全解包与 `dependencies` 补装后原子切换目录; 卸载时同步删除命令入口、应用目录并在末项时回收私有 runtime)、临时执行源 (`npx` / `bunx` / `pnpm dlx` / `yarn dlx` / `deno`)、业务项目本地依赖 (`local-project`: 宿主目录含 `package.json` 的本地 `node_modules` 依赖, 默认拒绝静默改写业务项目锁文件并按锁文件给出项目级升级命令)、本地源码软链态 (自动探测并安全卸载 `~/.local/bin`、`bun link`、`npm link` 等外部源码软链后转装全局最新版, 失败自动回滚) 及无软链本地源码工作树;
- **默认彻底自卸载与声明式工具钩子 (`runSelfUninstall`)**: 按探测到的真实安装源自动路由卸载本体, 默认一并清理工具标准 XDG 配置目录 (`~/.config/<tool>` 或 `%APPDATA%\<tool>`); 各工具独有的清理项与可选保留旗标 (如工具自有后台服务、缓存目录及对应 `--keep-<item>` 旗标) 全部由各 CLI 通过 `hooks.keepFlags` / `hooks.inspect` / `hooks.cleanup` 声明注册, 本库零硬编码任何单一工具概念; 统一支持 `--dry-run` 预览、`--keep-config`、`-y/--yes`、`--json`、`--pm` 与卸载后 `PATH` 多副本残影复查; 源码检出 / `npx` / `bunx` / 本地依赖一律拒绝自卸载, 非 TTY 或 `--json` 未传 `--yes` 拒绝盲删;
- **家目录源配置按管理器分流**: 严格按目标包管理器读取家目录源与同源鉴权配置 (`bun` 优先读取 `~/.bunfig.toml` 并回退 `~/.npmrc`; `npm` / `pnpm` / `yarn` / `volta` 仅读取 `~/.npmrc`, 绝不混读 `~/.bunfig.toml`; 未确定管理器时优先 `~/.npmrc` 回退 `~/.bunfig.toml`), 且绝不读取当前工作目录配置防劫持;
- **隔离执行与子进程环境净化**: 子进程强制在独立临时空目录执行 (隔绝当前工作目录的 `.npmrc` / `.yarnrc.yml` / `bunfig.toml` / `package.json` 污染), 并通过 `buildIsolatedEnv` 剥离 `npm_execpath`、`npm_lifecycle_event`、`npm_lifecycle_script`、`npm_package_json`、`INIT_CWD` 等宿主生命周期残留变量 (探测子进程额外注入 `COREPACK_ENABLE_DOWNLOAD_PROMPT=0` 防阻塞挂起); PATH 仅按绝对目录解析防 cwd 劫持; Windows 优先直调 `node.exe` + JS 入口规避 `.cmd` 壳层风险;
- **静默捕获与进度接管**: 默认异步捕获 (64 KiB 环形尾部防 OOM) + TTY 旋转流光 (`renderShimmerText` 跑马灯) 指示器, 失败展开净化后的底层日志, 传 `--verbose` 实时透传原始输出。

## 主要导出

入口为 `src/index.ts` (编译产物 `dist/index.js` + `dist/index.d.ts`, 完整公开导出符号与常量以 `src/index.ts` 为准):

- `runSelfUpdate(options)` / `readPackageMeta`: `update` 子命令主编排入口与包元数据解析;
- `parseUpdateArgs` / `formatUpdateHelp` / `UPDATE_VALUE_FLAGS`: `update` 参数解析、带值旗标与帮助文案;
- `runSelfUninstall(options)` / `parseUninstallArgs` / `formatUninstallHelp` / `UNINSTALL_VALUE_FLAGS`: `uninstall` 自卸载主编排、参数解析与帮助文案;
- `detectInstallOriginFromPath` / `parseHomebrewReceiptTap` / `parseStandaloneInstallMarker` / `probeGlobalRoots` / `buildUpgradePlan` / `buildIsolatedEnv` / `executeUpgradePlan` / `executeUpgradePlanAsync`: 来源探测、Homebrew 回执与独立安装标记解析、全局根实查与隔离升级原语;
- `fetchTarballMetadata` / `verifyTarballDigest` / `downloadAndVerifyTarball` / `extractNpmTarball`: 独立脚本安装态原生 tarball 下载、完整性校验与防 Zip-Slip USTAR 解包;
- `fetchLatestVersion` / `resolveRegistry` / `resolveRegistryAuthToken` / `compareSemver` / `renderShimmerText`: 远端版本查询、同源鉴权凭据提取、SemVer 比较与终端流光效果渲染。

## 环境变量

- `<TOOL>_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY` (空串或未设时自动回退 `npm_config_registry`): 覆盖默认 npm 注册表地址 (优先级低于显式 `--registry`, 高于目标包管理器对应的家目录配置, 与一键安装脚本环境变量前缀对齐);
- `HOMEBREW_CELLAR` / `HOMEBREW_PREFIX` / `VOLTA_HOME` / `BUN_INSTALL` (`BUN_INSTALL_GLOBAL_DIR`) / `PNPM_HOME` / `NPM_CONFIG_PREFIX` (空串或未设时自动回退 `npm_config_prefix`): 自定义包管理器与 Homebrew 安装根目录探测线索;
- `PATH` / `Path` 与 `ComSpec` / `COMSPEC` (Windows): 首选变量为空串或纯空白时自动回退备选大小写变量或默认 `cmd.exe`;
- `NO_COLOR` / `TERM=dumb`: 禁用终端 ANSI 颜色转义 (`TERM=dumb` 同时关闭 `stderr` 动态旋转指示器, 严格降级为纯文本)。
