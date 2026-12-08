# 工具清单与启动器单源流水线: 不靠人肉同步多 CLI 的安装与入口

> 适用范围: 本仓从单工具扩展到 7 个 CLI (`codd` / `create-clis` / `sweep` / `fan` / `wake` / `rim` / `doze`) 后的元数据登记、安装器生成、三端启动器派生与新增脚手架编排, 涵盖 `tools.manifest.json`、`sync:tools`、`generate-launchers.ts` 与 `new:tool` 四段链路。

## 目录

- [1. 为什么非得收成一条单源流水线](#1-为什么非得收成一条单源流水线)
- [2. 怎么靠一份总清单管住全部工具元数据](#2-怎么靠一份总清单管住全部工具元数据)
- [3. 一份清单怎么同步出全仓 16 份安装脚本](#3-一份清单怎么同步出全仓-16-份安装脚本)
- [4. 全部 35 份启动器怎么统一模板又防劫持](#4-全部-35-份启动器怎么统一模板又防劫持)
- [5. 除了安装和启动还有哪些下游直接读清单](#5-除了安装和启动还有哪些下游直接读清单)
- [6. 平时改了东西该跑哪条命令](#6-平时改了东西该跑哪条命令)

## 1. 为什么非得收成一条单源流水线

最开始仓库里只有 `sweep` 一个工具, 改改根目录的 `install.sh` 再补三套 `bin/sweep*`, 顺手就能收工。等到 `codd`、`fan`、`wake` 和 `create-clis` 陆续进了同一个仓库, 每加一个新 CLI 或者给启动器补一道安全防线, 我都得凭记忆去翻十几处分散在不同角落的文件。根目录的 `install.sh` 与 `install.ps1` 里各藏着一份工具帮助表、交互菜单、别名路由和环境变量前缀映射, 五个 CLI 包底下各挂着一对 `install.sh` / `install.ps1` 包装脚本; 每个包里还放着 `bin/<name>`、`bin/<name>.cmd`、`bin/<name>.mjs`、`bin/<name>.d.mts` 和 `bin/bunfig.toml` 五份文件, 凑在一起就是 25 份启动器; 就连 Homebrew Tap (macOS 与 Linux 上 Homebrew 包管理器的第三方软件仓库) 的简介表 (`homebrew-formula-core.ts`) 和安装器测试 (`scripts/install.test.ts`), 也各自抄了一份工具清单。

靠人眼盯十几份机械复制的文件, 出岔子只是早晚的事。实际维护里我很快就连续踩了两次坑: 一次是 `wake` 的 POSIX (类 Unix 系统标准, 覆盖 macOS 与 Linux) 壳层启动器漏掉了 `CDPATH=` (清空 shell 隐式目录搜索路径, 防切换目录跑偏) 和 40 跳符号链接上限, 和另外四个包悄悄分了叉; 另一次是新工具忘了给根 `install.ps1` 补菜单项, 直到跑安装冒烟才暴露出来。

于是我干脆把这条手工作坊收成一条单源流水线: 工具元数据统一收进 `tools.manifest.json`, 启动器实现统一收进 `scripts/lib/launcher-template.ts` 与 `scripts/lib/launcher-mjs-template.ts`, 其余派生文件全部由脚本确定性渲染, 再挂进 CI (持续集成自动检查) 闸门物理拦住手工漂移。这套单源流水线不是贴在墙上提醒人改完这里别忘了改那里的检查单, 而是把总数据源和模板钉死在唯一入口上、下游产物全靠脚本算出来: 就像连锁店共用的中央菜单库, 总表改一行, 所有门店的菜单牌和收银台按键一起重打, 不让每家店员各自手抄。缺了这层硬约束, 每多进一个 CLI, 漏改和静默分叉的窗口就再翻一倍。

整条流水线的上下游关系可以压成下面这张数据流图:

```text
tools.manifest.json (唯一工具元数据)
  ├── scripts/sync-tools.ts (CI 闸门 lint:tools)
  │     ├── 双向对账工作区全部带 bin 的 CLI 包 (零漏登 / 零幽灵)
  │     ├── 生成 N 包 x 2 = 14 份 packages/<cli>/install.{sh,ps1} (当前 N=7)
  │     │     └── 不含 win32 平台的工具 (如 fan) 直接产出 9 行零外网拒装脚本
  │     └── 覆写根 install.sh (11 块围栏) + install.ps1 (8 块围栏)
  ├── scripts/lib/homebrew-formula-core.ts
  │     └── buildHomebrewCatalog() 派生 Formula desc / macosOnly / caveats
  └── scripts/install.test.ts
        └── 按清单动态断言各工具单包脚本与根脚本覆盖率

packages/*/package.json (bin / scripts.build / clisLauncher)
  └── scripts/generate-launchers.ts (CI 闸门 lint:cli)
        └── 为全部 7 个 CLI 包生成 7 x 5 = 35 份 bin/* 文件

scripts/new-tool.ts (bun run new:tool <name>)
  └── 建包(含 5 渠道 CLI README) -> 写 tsconfig.json paths -> 写 tools.manifest.json -> 串联 generate-launchers + sync-tools -> 同步根 README/CONTRIBUTING/docs + bun fmt
```

## 2. 怎么靠一份总清单管住全部工具元数据

把名单收进一份文件只是第一步。如果清单本身没有强校验, 谁随手填错一个环境变量前缀或者漏掉一个平台的拒装提示, 下游渲染出来的安装脚本照样会翻车。所以我把根目录的 [tools.manifest.json](../../tools.manifest.json) 交给 [scripts/lib/tools-manifest.ts](../../scripts/lib/tools-manifest.ts) 里的 `parseToolsManifest` 做强类型把关, 字段缺项、重名或格式越界都会在生成前直接抛错截停。目前清单里登记了 7 个 CLI: `codd`、`create-clis`、`sweep`、`fan`、`wake`、`rim`、`doze`。

清单的顶层骨架很克制, 只有 4 个必填字段:

| 字段            | 必填 | 说明                                             |
| --------------- | ---- | ------------------------------------------------ |
| `schemaVersion` | 是   | 固定为 `1`, 遇到未知版本直接抛错                 |
| `repo`          | 是   | GitHub 仓坐标, 当前为 `iyowei/clis`              |
| `defaultBranch` | 是   | 生成 Raw 下载链接使用的默认分支名, 当前为 `main` |
| `tools`         | 是   | 工具条目数组 (`ToolManifestEntry[]`)             |

具体到 `tools` 数组里的每一条 `ToolManifestEntry`, 字段按职责分成三层:

- **身份与目录坐标 (全必填)**: 定义一个工具的身份、落盘路径与暴露入口。包含 `id` (须匹配 `/^[a-z0-9][a-z0-9-]*$/`, 全清单唯一)、`bin` (暴露命令名, 全清单唯一)、`package` (npm CLI 包名)、`cliDir` (CLI 包相对仓根路径)、`envPrefix` (环境变量前缀, 须匹配 `/^[A-Z][A-Z0-9_]*$/` 且全清单唯一, 如 `CREATE_CLIS`)、`aliases` (非空别名数组, 供 `--tool` 路由识别)、`platforms` (非空平台数组, 仅接受 `darwin` / `linux` / `win32`)、`entryFile` (`bin/` 下的 `.mjs` 文件名) 与 `distFile` (`dist/` 下的构建产物文件名, 如 `cli.js` 或 `create-clis.js`); 如果是双包产品, 再额外补上可选的 `apiPackage` 与 `apiDir`。
- **中英文展示与平台特化文案**: 管交互菜单和报错提示里的文字口径。`descZh` / `descEn` 必填; `menuDescZh` / `menuDescEn` 给交互式安装菜单提供更紧凑的短介绍; `windowsDescZh` / `windowsDescEn` 与 `windowsMenuDescZh` / `windowsMenuDescEn` 负责 Windows 帮助和菜单里的平台差异说明; `unsupportedOsReasonZh` / `unsupportedOsReasonEn` 则专门给不支持 Windows 的工具生成拒装提示。
- **Homebrew 可选段 (`homebrew`)**: 只为能进 Homebrew 分发的工具填写。包含 `desc` (须符合 `brew audit --strict` 即 Homebrew 官方严格合规检查的 80 字符内英文简介)、可选的 `macosOnly` (缺省按 `platforms` 是否仅为 `['darwin']` 自动推导)、可选的 `bundleMode` (`"npm-tarball"` 默认直用 npm `.tgz`; `"offline-bundle"` 用于纯 JS 运行期依赖 CLI 如 `rim`, 由流水线审计并挂载离线自包含包至 GitHub Release)、可选的 `caveats` (安装后提示, 例如 `fan` 会在这里交代 `LaunchDaemon` 即 macOS 系统级后台守护进程的卸载指令, `rim` 会说明内置引擎与本地浏览器复用) 以及可选的 `testHelpMatch` (`test do` 校验 `--help --lang en` 时的期望子串, 缺省为 `Usage`)。

并不是每个工具都非得填满三层。像 `create-clis` 因为运行期依赖 `prettier` 且未登记 `offline-bundle`, 在 Homebrew 断网的离线构建沙箱里没法直接安装, 清单里就干脆不写 `homebrew` 段; 下游的 `discoverHomebrewClis()` 也会因 `listRuntimeDeps(pkg).length > 0 && bundleMode !== 'offline-bundle'` 自动跳过 `create-clis`, 两边刚好对得上号。

## 3. 一份清单怎么同步出全仓 16 份安装脚本

有了总清单, 下一步就是让全部安装脚本只认这一份输入。同步逻辑统一收在 [scripts/sync-tools.ts](../../scripts/sync-tools.ts) 里, 同一个脚本分成写回和只读两种模式: 日常改完清单跑 `bun run sync:tools` 落盘刷新, CI 验证组里则并行跑 `lint:tools` (`bun scripts/sync-tools.ts --check`) 核对磁盘文件有没有偏离渲染结果。

### 3.1 先和工作区双向对账, 防漏登也防幽灵

最怕出现两种错位: 一种是新包建好了却忘了往 `tools.manifest.json` 里登记, 另一种是包名或入口文件名改了、清单里还留着旧影子。`auditManifestAgainstWorkspace()` 会先用 `listWorkspacePackages()` 把工作区里所有带 `bin` 的包全扫出来, 再和 `tools.manifest.json` 做双向核对:

- **清单向工作区核对**: 清单里登记的每条工具都必须在工作区里真实存在, 且 `package`、`bin`、`bin/<entryFile>` 与对应 `package.json` 逐字一致; 声明了 `apiDir` / `apiPackage` 时, 同样核对主包存在且包名匹配;
- **工作区向清单核对**: 只要工作区里冒出任何一个带 `bin` 却漏登进 `tools.manifest.json` 的包, 脚本直接报错叫停, 并提示先登记再跑 `bun run sync:tools`。

### 3.2 一次刷齐 16 份安装脚本, 不支持 Windows 就地拒装

对账通过后, 脚本按清单把全仓受管安装脚本一次性刷齐。按当前 7 个工具算, 受管文件一共对应 `7 x 2 + 2 = 16` 份 (`checkedFiles === manifest.tools.length * 2 + 2`), 分成三批处理:

1. **各包 `install.sh` (7 份)**: 由 [scripts/lib/tools-installer-render.ts](../../scripts/lib/tools-installer-render.ts) 的 `renderToolInstallSh()` 渲染并赋 `0755` 权限。这层包装脚本负责校验 `--tool` 不跨工具误用, 同时校验 `<PREFIX>_INSTALLER_URL` 的协议与字符安全; 身处本地源码仓内时直接 `exec` (用目标进程原地替换当前 shell 进程, 不多留父进程) 上两级目录的根 `install.sh`, 走远端管道执行时则用 `curl --proto` / `wget --max-redirect=0` 逐跳防降级与跨协议重定向拉取根 `install.sh`, 再带 `CLIS_INVOKED_BY_WRAPPER=1` 转发。
2. **各包 `install.ps1` (7 份)**: `renderToolInstallPs1()` 按 `supportsWindowsTool(tool)` 分流。支持 `win32` 的工具生成标准 PowerShell 包装脚本, 校验 `-Tool` / `-InstallerUrl` 与防 HTTPS 降级重定向, 并保留已有的 `UTF-8 BOM` (文件头字节顺序标记, 方便 Windows PowerShell 5.1 正确解码中文); 不支持 `win32` 的工具 (目前是 `platforms: ["darwin"]` 的 `fan`) **不生成任何网络请求代码**, 直接渲染成 9 行零外网秒拒脚本 ([packages/fan-cli/install.ps1](../../packages/fan-cli/install.ps1)), 读取 `CLIS_LANG` / `LC_ALL` / `LANG` 按中英文往 `stderr` (标准错误输出流) 报明需要 `AppleSMC` (macOS 硬件传感器与风扇控制内核接口) 并立刻 `exit 1`。
3. **根 `install.sh` 与 `install.ps1` (2 份)**: 根脚本里大段下载、解包和校验逻辑都是手写的, 同步脚本不是拿整份模板去覆写根脚本, 而是通过 `# BEGIN:GENERATED_TOOLS_<KEY>` 到 `# END:GENERATED_TOOLS_<KEY>` 围栏做定点替换 ([scripts/lib/tools-root-blocks.ts](../../scripts/lib/tools-root-blocks.ts))。就像活页手册里把常变的目录页夹在固定插槽中, 换清单只抽换围栏里那几块, 围栏以外的手写主逻辑一字不动; 缺了这套围栏, 要么手写逻辑被迫全塞进模板字符串里难以维护, 要么根菜单又得退回手工同步。受管围栏按两端分别如下:
   - `install.sh` 有 11 块围栏: `HELP_TOOLS_EN`、`HELP_ENV_EN`、`HELP_TOOLS_ZH`、`HELP_ENV_ZH`、`MENU_EN`、`MENU_ZH`、`MENU_CASE`、`NO_TOOL_EN`、`NO_TOOL_ZH`、`RESOLVE_TOOL_SPEC`、`GET_TOOL_ENV`;
   - `install.ps1` 有 8 块围栏: `HELP_TOOLS_EN`、`HELP_ENV_EN`、`HELP_TOOLS_ZH`、`HELP_ENV_ZH`、`RESOLVE_TOOL_SPEC`、`MENU_EN`、`MENU_ZH`、`MENU_SWITCH`。

### 3.3 装好后把运行时钉死进垫片, 省掉每次启动探测

每次敲一个命令行工具, 如果都要重新扫一遍 `PATH` 再起个 `--version` 子进程挑运行时, 会平白多出一截启动开销。因此在用户跑完根 `install.sh` 或 `install.ps1` 后, 安装器写进 `~/.local/bin/<tool>` (POSIX) 或 `%LOCALAPPDATA%\clis\bin\<tool>.cmd` (Windows) 的薄 `shim` (轻量命令包装脚本, 也就是垫片), 会把安装当下确认可用的运行时绝对路径写死进脚本变量:

- POSIX 端写成 `PINNED_RUNTIME='...'` 与 `PINNED_KIND='...'` ([install.sh](../../install.sh)), 每次执行先确认 `PINNED_RUNTIME` 指向的文件存在且可执行, 命中就直接 `exec`, 跳过每轮扫 `PATH` 与 `--version` 子进程探测;
- Windows 端写成 `set "CLIS_PINNED_RUNTIME=..."` 与 `set "CLIS_PINNED_KIND=..."` ([install.ps1](../../install.ps1)), 同样先查 `if exist "%CLIS_PINNED_RUNTIME%"` 再直启, 并在执行前设置 `CLIS_ENTRY_ARGV1=%~f0`, 供自更新与 Windows 延迟自卸载定位自身 `.cmd` 入口。

这层钉死机制不是一条写死就再也改不了的硬路径。如果用户后来手动删掉了当时钉死的系统 Bun 或 Node, `shim` 不会变成死链, 而是平滑回退到常规动态探测: 按绝对 `PATH` 顺次查找系统 `bun` -> 合格的系统 `node >= 22.18.0` -> 私有 `runtime/bun`。

## 4. 全部 35 份启动器怎么统一模板又防劫持

工具装进机器后, 真正把命令拉起来的是每个 CLI 包自带的 `bin/` 目录。这一块归 [scripts/generate-launchers.ts](../../scripts/generate-launchers.ts) 与两份模板模块 ([scripts/lib/launcher-template.ts](../../scripts/lib/launcher-template.ts)、[scripts/lib/launcher-mjs-template.ts](../../scripts/lib/launcher-mjs-template.ts)) 统一渲染。我刻意没有再给启动器另造第二份工具表, 而是让 `deriveLauncherSpec()` 直接从各 CLI 包的 `package.json` 推导规格:

- `cliFile`: 从 `scripts.build` 里的 `--outfile=dist/<file>` 正则提取, 缺省为 `cli.js`;
- `sourceFallback`: 读取 `package.json` 的可选字段 `clisLauncher.sourceFallback`, 仅显式设为 `false` 时禁用 `src/cli.ts` 回退。目前 `codd-cli` 与 `create-clis` 设为 `false`, 因为这两个包依赖构建期生成的模板资产, 没跑过 `build` 光靠源码跑不起来。

每个 CLI 包固定产出 5 份文件, 当前 7 个包加在一起共 35 份:

| 文件               | 是否进 npm 包 (`files`) | 角色                                                                                               |
| ------------------ | ----------------------- | -------------------------------------------------------------------------------------------------- |
| `bin/<name>`       | 否                      | POSIX 壳层入口 (本地源码直跑 / 调试用), 设 `CDPATH=`、40 跳 `readlink` (追踪符号链接真实路径) 防环 |
| `bin/<name>.cmd`   | 否                      | Windows 批处理入口 (本地源码直跑用), 用 `%%~$PATH:I` 强制只搜 `PATH` 防 `cwd` (当前工作目录) 劫持  |
| `bin/<name>.mjs`   | **是**                  | npm `bin` 唯一发布入口, 跨平台双运行时分发器, 导出纯函数供启动器单测导入                           |
| `bin/<name>.d.mts` | 否                      | `bin/<name>.mjs` 的 TypeScript 类型投影, 供单测带类型校验                                          |
| `bin/bunfig.toml`  | **是**                  | 固定写死 `env = false` 与 `preload = []`, 切断工作目录配置与 `.env` 注入                           |

真正随 npm 发到用户机器上的入口是 `bin/<name>.mjs`。它每次拉起真实业务代码前, 固定要过四道关口:

1. **产物摘要自证**: 找到 `dist/<cliFile>` 后, 启动器先读取相邻的 `dist/manifest.json`, 校验 `schemaVersion === 1` 且 `cliSha256` 等于对 `dist/<cliFile>` 实时计算的 SHA-256 (用来确认文件字节没被改过的 256 位密码学哈希摘要)。缺清单、清单损坏或摘要失配都会直接报人话拒执行, 不会拿来路不明的产物冒险。
2. **Bun 隔离态守卫 (`CLIS_BUN_ISOLATED=1`)**: `bin/bunfig.toml` 不是为了让工具按项目目录读配置, 恰恰相反, 它是把工作目录配置和 `.env` 挡在门外的挡板; 缺了这层挡板, 只要陌生仓库目录里放了带 `preload` 的 `bunfig.toml` 或 `.env`, 跑一次 CLI 就会把外部配置顺带注进进程。只要选中的是 Bun (不管是当前进程还是从 `PATH` 切过去), 启动器都会先查 `bin/bunfig.toml` 是否存在, 缺失直接拒跑。当前已在隔离态 (`CLIS_BUN_ISOLATED === '1'`) 就直接同进程 `await import()` 进真实入口; 未隔离时用 `--config=<pkg>/bin/bunfig.toml --no-env-file` 派生隔离态子进程并置位 `CLIS_BUN_ISOLATED=1`, 避免子进程起来后再递归隔离一层。
3. **入口溯源 (`CLIS_ENTRY_ARGV1`) 与前置 `--` 护送**: 跨运行时派生子进程时, 启动器会把最初的 `process.argv[1]` 透传到 `CLIS_ENTRY_ARGV1`, 这样 `@iyowei/cli-updater` 即使在二次派生后依然认得出 `bun link` 等源码软链或 Windows `.cmd` 入口。若用户首参是 `--` 且走 Bun 执行, POSIX 壳层与 `.mjs` 会多垫一个 `--`, Windows `.cmd` 垫片则无条件采用 `-- %*` 隔离, 防止 Bun 把第一个 `--` 当自身参数吃掉或触发批处理引号奇偶反转。
4. **防 `cwd` 劫持与信号收口**: 在陌生目录里跑命令最怕撞上同名假可执行文件。`resolvePosixExecutables` 只认 `/` 开头的绝对 `PATH` 目录, `resolveWin32Executables` 用匹配盘符与 `UNC` (Windows 网络共享路径 `\\server\share`) 的正则 `WIN32_ABS_DIR_RE` 过滤并只认 `.com` / `.exe`, 绝不执行当前工作目录下的同名 `bun` 或 `node`。跨运行时子进程运行期间, Windows 父进程忽略 `SIGINT` 并交由原生控制台 `CTRL_C_EVENT` 优雅收口 (避免 `child.kill('SIGINT')` 退化为强杀); POSIX 立即转发 `SIGTERM` / `SIGHUP`, 对 `SIGINT` 在非 TTY 下立即转发、在 TTY 下延后 100ms 仅于子进程仍存活时补发 (既避免前台进程组单次 `Ctrl+C` 双发中断, 又保证 raw-mode 外部 `kill -INT` 完整恢复终端且无孤儿), 子进程退出后解挂并如实透传退出码或终止信号。

只要任何一份 `bin/*` 被手工改歪, 或者某个包的 `package.json#files` 漏了 `bin/<name>.mjs` / `bin/bunfig.toml`、误发了原始 `bin/<name>` / `bin/<name>.cmd`, `lint:cli` ([scripts/lint-cli-contracts.ts](../../scripts/lint-cli-contracts.ts)) 会立刻红灯拦住。

## 5. 除了安装和启动还有哪些下游直接读清单

如果只有安装脚本认 `tools.manifest.json`, 而 Homebrew 配方和测试还在各抄各的名单, 这条单源流水线就只修了一半。所以仓库里另外两条只读链路也直接挂在同一份清单上, 不再各养一份工具表:

- **Homebrew Formula 生成器 ([scripts/lib/homebrew-formula-core.ts](../../scripts/lib/homebrew-formula-core.ts))**: `buildHomebrewCatalog()` 直接把 `tools.manifest.json` 里的 `homebrew` 段映射成 `HOMEBREW_TOOL_CATALOG`; `discoverHomebrewClis()` 联合工作区 `package.json` 过滤出「已公开发布 (`private !== true`) 且运行期零外部依赖 (`npm-tarball`) 或显式声明 `bundleMode: "offline-bundle"` (`rim`)」的 CLI, 同时带出 `distFile` 供离线捆绑包摘要核验。渲染 Ruby `Formula` (Homebrew 的软件安装配方脚本) 时, 生成器自动注入 `CLIS_ENTRY_ARGV1`、`CLIS_BUN_ISOLATED=1`、`--config="#{libexec}/bin/bunfig.toml"` 与 `--no-env-file`, 并用 npm registry 的 `SRI` (子资源完整性校验, 支持 `sha512` / `sha256`) 或 `SHA-1` 核验 `tarball` (npm 分发的 `.tgz` 压缩包) 完整性。详细发布编排见 [Homebrew Tap 分发管线](homebrew-tap-pipeline.md)。
- **安装器测试套件 ([scripts/install.test.ts](../../scripts/install.test.ts) 与 [scripts/sync-tools.test.ts](../../scripts/sync-tools.test.ts))**: 测试按 `tools.manifest.json` 动态遍历全部工具, 逐个校验单包脚本、根安装器围栏、`PINNED_RUNTIME` / `CLIS_PINNED_RUNTIME` 以及非 Windows 拒装逻辑。新增工具后测试自动覆盖, 不用手工加断言。

Homebrew 配方生成与安装器测试都是从清单往外读; 反过来, 往清单里添新工具的动作也被我收成了一条命令 ([scripts/new-tool.ts](../../scripts/new-tool.ts))。跑一条 `bun run new:tool <name>` (支持 `--single` 单包、`--macos-only`、`--scope`、`--desc-zh`、`--desc-en`、`--menu-desc-zh`、`--menu-desc-en`、`--homebrew-desc`、`--dry-run`), 脚手架会按顺序做完 5 件事:

1. 经 [scripts/lib/new-tool-templates.ts](../../scripts/lib/new-tool-templates.ts)、[scripts/lib/new-tool-cli-template.ts](../../scripts/lib/new-tool-cli-template.ts) 与 [scripts/lib/new-tool-readme-template.ts](../../scripts/lib/new-tool-readme-template.ts) 生成双包或单包骨架 (源码与构建、发布脚本兼容 Node 与 Bun 双运行时; `--macos-only` 自动写入 `"os": ["darwin"]` 与 Windows 拒装原因; CLI 包内置参考 `fan-cli` 的 5 渠道安装说明与契约文档, API 可编程包维持纯库精简形态);
2. 双包模式时把新 API 包的源码映射插进根 `tsconfig.json` 的 `compilerOptions.paths`;
3. 前置校验 `id` / `bin` / `envPrefix` / 包名零碰撞后往 `tools.manifest.json` 追加新条目;
4. 直接调用 `syncAllLaunchers()` 与 `syncTools()`, 一次性产出 5 份 `bin/*` 启动器、2 份单包安装脚本并刷新根 `install.{sh,ps1}`;
5. 经 [scripts/lib/new-tool-root-sync.ts](../../scripts/lib/new-tool-root-sync.ts) 自动向根 `README.{md,zh-CN.md}`、`CONTRIBUTING.{md,zh-CN.md}` 与 `docs/README.md` 追加条目并调用 `bun fmt` 格式化全部新建与更新文件 (`--dry-run` 零写盘预览全部新建与同步清单)。

## 6. 平时改了东西该跑哪条命令

整条流水线铺好之后, 平时维护不用再背那十几处散落文件的位置。不同改动该跑哪条命令, 记下面这四条就够了:

- **新增一个 CLI 工具**: 跑 `bun run new:tool <name> --desc-zh "..." --desc-en "..."`, 随后跑 `bun install && bun run ci`; 如果准备公开发布到 npm, 再按 [包分类与发布协议](package-classification.md) 去掉 `"private": true` 并补齐 `packages/<pkg>/docs/`。
- **改了工具描述、别名、平台支持或 Homebrew `caveats`**: 只改 `tools.manifest.json`, 然后跑 `bun run sync:tools` 刷新全仓 16 份安装脚本; 跑 `bun run sync:tools --check` 验证零漂移。
- **改了启动器逻辑**: 只改 `scripts/lib/launcher-template.ts` 或 `scripts/lib/launcher-mjs-template.ts`, 然后跑 `bun scripts/generate-launchers.ts` 同步全仓 35 份 `bin/*` 文件; 跑 `bun scripts/generate-launchers.ts --check` 验证零漂移。
- **改了某包 `package.json` 的 `clisLauncher.sourceFallback` 或 `--outfile`**: 同样跑一次 `bun scripts/generate-launchers.ts`, 否则 `lint:cli` 会直接报错。

平时只要改对源文件、跑对刷新命令, 剩下的派生安装脚本和启动器文件有没有漏改、有没有悄悄分叉, 全交给 `lint:tools` 和 `lint:cli` 去盯就行。

---

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者、贡献者与 AI Agent
> 对应架构决策: [ADR 0028](../adrs/0028-cross-cli-contract-and-json-envelope.md)、[ADR 0029](../adrs/0029-unified-installer-and-homebrew-distribution.md)、[ADR 0030](../adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md)、[ADR 0032](../adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md)

## 修订记录

| 日期       | 修订说明                                                                                                                     |
| ---------- | ---------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-04 | 初版: 依据 `tools.manifest.json`、`sync-tools.ts`、`generate-launchers.ts`、`new-tool.ts` 与 `homebrew-formula-core.ts` 整理 |
| 2026-12-06 | 同步 7 个 CLI (16 份安装脚本、35 份启动器) 及 `new:tool` 自动追加根 README 与 `bun fmt` 步骤                                 |
| 2026-12-07 | 同步 `homebrew.bundleMode: "offline-bundle"` 扩展 (`rim` 离线纯 JS 捆绑包模式与 `distFile` 摘要透传)                         |
| 2026-12-07 | 深度完善 `new:tool` 脚手架: CLI 包自动生成 5 渠道安装与契约双语 README、补齐 `CONTRIBUTING`/`docs/README` 同步与碰撞预检     |

## 相关

- 分发专篇: [跨平台统一安装器](unified-installer.md)、[Homebrew Tap 分发管线](homebrew-tap-pipeline.md)
- 工程治理: [包分类与发布协议](package-classification.md)、[跨平台 CI 防线与远端真机预演](cross-platform-ci-and-remote-precheck.md)
