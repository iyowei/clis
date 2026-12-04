# 安装源探测与生命周期编排

> 文档类型: 包级设计
> 所属包: `@iyowei/cli-updater` (见 [包级文档入口](../README.md))

用户装一个 CLI 的路子五花八门: 可能是 `bun add -g`、`npm i -g`、`brew install`、一键安装脚本, 也可能是 `npx` 临时拉起, 甚至是在仓里 `bun link` 挂出来的开发版。一旦敲下 `<tool> update` 或 `<tool> uninstall`, 引擎必须先认准自己当初是怎么进系统的, 再决定是原地升级、拒绝盲删, 还是提示用户回项目目录处理。

## 为什么不能看当前进程运行时猜安装器

本仓所有 CLI 启动器都优先用 Bun 跑。用户哪怕是用 `npm install -g` 或 `pnpm add -g` 装的命令, 跑起来之后 `process.versions.bun` 依然有值。如果图省事按运行时猜安装器, 就会拿 `bun add -g` 去覆盖 `npm` 装出来的目录, 最后在 `PATH` 里留下一堆版本打架的副本。

唯一可信的证据是**包本体在磁盘上的真实落位路径**。`detectInstallOriginFromPath` (`src/detect.ts`) 把所有外设探针 (`pathExists`、`readText`、`realpath`、`env`、`globalRoots`) 都做成可注入参数, 按确定性从高到低依次判定 7 类安装源。

## 7 类安装源怎么认

判定顺序刻意把边界最死的特征放在前面, 防止低可信线索抢跑:

1. **本地源码开发态 (`source`)**: 真实包根不在 `/node_modules/` 下, 且同级存在 `src/cli.ts`。这条最先命中, 覆盖直接跑源码、`~/.local/bin` 软链以及 `npm link` / `bun link` 挂到全局的开发目录。
2. **一键脚本独立安装 (`standalone`)**: 包根不在 `/node_modules/` 下, 且根目录存在合法的 `.clis-install.json` (`resolveStandaloneOrigin`)。解析器 (`src/standalone-marker.ts`) 会逐项核验 `tool` 格式 (`^[a-z0-9][a-z0-9-]{0,31}$`)、合法 npm 包名、`dataDir`/`appDir`/`runtimeDir`/`binPath` 全为绝对路径且无 `..` 或控制字符, 还要确认 `appDir` 和 `runtimeDir` 严格落在 `dataDir` 里面, 且 `marker.appDir` 和当前包根目录吻合。
3. **Homebrew Formula 安装 (`homebrew`)**: 路径落在 Apple Silicon (`/opt/homebrew/Cellar`)、Intel (`/usr/local/Cellar`)、Linuxbrew (`/home/linuxbrew/.linuxbrew/Cellar`) 或 `HOMEBREW_CELLAR` / `HOMEBREW_PREFIX` 下的 `<formula>/<version>/...` (`src/homebrew-origin.ts`)。这里专门加了一道防误判守卫: 如果 `<formula>` 是 `node`、`bun`、`nvm`、`fnm`、`volta`、`pnpm`、`yarn` 这类运行时 keg (Homebrew 里单个包的版本目录) 且路径里包含 `/node_modules/`, 说明用户是借 Homebrew 装的 Node 来跑 `npm i -g`, 直接放行给后续全局包管理器规则去认。找到真实 Formula 后, 再读 keg 下的 `INSTALL_RECEIPT.json` 解析 `source.tap`, 并对 `formula` 与 `tap` 做严格字符白名单校验, 防止拼进 `brew upgrade` 时出现旗标注入或路径穿越。
4. **临时一次性运行器 (`ephemeral`)**: 路径命中 `/_npx/`、`/bunx-`、`/pnpm/dlx/` (含 `pnpm-cache/dlx` / `pnpm-dlx`)、`/xfs-.../dlx-` / `/berry/cache/.../dlx` 或 `/deno/npm/`。这类目录用完即弃, 无论更新还是卸载都只给提示命令, 不在临时缓存里硬改。
5. **五大全局包管理器 (`global`: `bun` / `npm` / `pnpm` / `yarn` / `volta`)**: 先拿高可信的真实 `packageRoot` 匹配, 全部落空才回退低可信的 `rawPaths` / `argv[1]`。每一轮内部再按三层递进: 先查显式环境变量 (`VOLTA_HOME`、`BUN_INSTALL`、`BUN_INSTALL_GLOBAL_DIR`、`PNPM_HOME`、`NPM_CONFIG_PREFIX` 展开 `realpath` 兼容 Windows 8.3 短路径), 再查静态目录特征 (`GLOBAL_PATH_SIGNATURES`), 最后查动态探针实查出来的 `globalRoots`。标准 `<prefix>/lib/node_modules/` 启发式兜底故意放在动态实查之后, 免得抢跑非 npm 的自定义全局目录。
6. **业务项目本地依赖 (`local-project`)**: 路径含 `/node_modules/` (取首个 `/node_modules/` 而不是最后一个, 防止被 pnpm 嵌套的 `.pnpm` 依赖子目录带偏), 且宿主项目目录存在 `package.json`。它会顺便根据 `bun.lock` / `pnpm-lock.yaml` / `yarn.lock` 推导出项目在用的管理器 (`suggestedPm`), 默认拒绝静默改写业务锁文件。
7. **无法定位 (`unknown`)**: 上述全未命中时安全拒绝盲装, 引导用户显式传 `--pm` 指定。

## `update` 怎么编排, 源码软链怎么安全替换

主入口 `runSelfUpdate` (`src/update.ts`) 串起这条链路: 读包元数据 (`readPackageMeta`) -> 探测安装源 (`resolveUpdateTargetState`) -> 查远端最新版本号 -> 按来源分支执行。

平时开发时, 作者经常用 `bun link` 或在 `~/.local/bin` 建软链来测本地源码。如果这时候用户跑 `<tool> update` 想切回正式全局版, 直接装新包往往被 PATH 里靠前的源码软链遮住。`src/source-cleanup.ts` 与 `src/source-link-ops.ts` 处理了两种情况:

- **主身份就是源码软链**: `update` 会先自动识别软链指向哪个管理器, 确认远端包存在且校验通过后, 先摘除旧源码软链, 再执行全局安装; 如果安装中途失败, 通过 `rollbackRemovedDevLinks` 把刚才摘掉的软链原样恢复, 不把用户命令弄丢。
- **影子源码软链 (Shadow Links)**: 哪怕主包已经装在全局目录里, `PATH` 靠前位置可能还残留着以前测试留下的源码软链。更新后会扫描并提示或清理这些影子软链, 免得用户升级完一敲命令跑的还是旧源码。

对于 `standalone` 来源 (`src/standalone-flow.ts`), `update` 会拉取包元数据与 tarball, 验完摘要并在临时沙箱目录解包后, 检查新版 `package.json` 是否声明了 `dependencies` (例如 `create-clis` 依赖 `prettier`), 若有则在隔离目录用独立 `bun` 或 `npm` 补装生产依赖, 写回更新后的 `.clis-install.json`, 最后用带重试的目录重命名 (`renameWithRetry`) 原子切换 `appDir`, 失败则把备份目录换回来。

## `uninstall` 怎么防止误删, 怎么扩展工具专属清理

自卸载比自更新更危险, 删错了找不回来。`runSelfUninstall` (`src/uninstall.ts`) 按这套顺序推进:

1. **硬拒绝非受管来源**: 未显式传 `--pm` 时, `source` (源码工作树及其开发软链)、`ephemeral` (`npx` / `bunx` 等)、`local-project` 和 `unknown` 一律拒绝自卸载, 避免删掉用户正在开发的代码仓或业务项目依赖。
2. **防盲删闸门 (`confirmUninstallExecution`)**: 只要传了 `--json` 或处于非交互终端 (`!interactive`), 如果没显式传 `--yes` (`-y`), 直接以 `CONFIRMATION_REQUIRED` 报错退出。交互终端下则会先打印完整的待清理清单, 经确认再动手。`--dry-run` 只打印计划和预览 JSON, 零文件改动。
3. **按顺序收口: 先停后台服务, 再删 CLI 本体, 最后清配置**:
   - **声明式工具钩子 (`hooks`)**: 像 `fan` 有 root `LaunchDaemon`, 其他工具可能有自己的缓存或状态目录。`cli-updater` 本身不硬编码任何单一工具的概念, 而是让各 CLI 通过 `UninstallExtraHooks` (`keepFlags` / `inspect` / `cleanup` / `externalConfigNote`) 注册自己的保留旗标 (如 `--keep-daemon`) 与预检/清理动作。执行时永远先调 `hooks.cleanup` 停掉后台服务, 再删 CLI 本体。
   - **卸载本体**: 按来源路由到 `brew uninstall`、五大包管理器卸载命令, 或 `standalone` 专用清理 (先删除 `appDir`, 确认成功后再删除 `binPath` 入口防半途丢失入口; 若这是 `dataDir` 下最后一个工具, 一并回收私有 `runtimeDir`; Windows 若命中运行中 `.cmd`/私有 `bun.exe` 自锁, 经后台延迟助手在进程退出后接力回收并写入 `scheduledRemovalPaths`, 见 [ADR 0032](../../../../docs/adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md))。
   - **清理标准配置与 PATH 残影复查**: 未传 `--keep-config` 时清理标准 XDG 配置目录 (Unix 桌面与 CLI 通用的用户配置目录规范: POSIX 为 `~/.config/<tool>`, Windows 为 `%APPDATA%\<tool>`, 通过 `isSafeRemovableConfigDir` 校验绝不是根目录或家目录本体)。全程收尾后再扫一遍 `PATH`, 若发现还有同名可执行文件残留, 明确列出位置提醒用户。

## 修订记录

| 日期       | 修订说明                                                       |
| ---------- | -------------------------------------------------------------- |
| 2026-12-03 | 初版: 依据 `detect.ts`、`update.ts`、`uninstall.ts` 等源码整理 |
