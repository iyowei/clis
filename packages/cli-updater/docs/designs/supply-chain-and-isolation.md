# 供应链校验与子进程隔离

> 文档类型: 包级设计
> 所属包: `@iyowei/cli-updater` (见 [包级文档入口](../README.md))

自更新模块跑在用户本机, 一边连着公网 npm registry (包注册表) 下载可执行代码, 一边在各种奇奇怪怪的工作目录里拉起 `npm`、`bun`、`pnpm`、`yarn` 或 `brew` 子进程。这两条路只要有一条没拦住, 轻则被当前目录的配置带偏装错源, 重则被恶意压缩包写穿系统目录。

## 独立安装态的下载校验: SRI 与 `timingSafeEqual`

`standalone` (一键脚本独立安装) 不走包管理器, 由 `src/tarball.ts` 直接从 registry 拉 `.tgz` 压缩包。这一步卡死三道门:

1. **下载上限与流式截断**: `DEFAULT_MAX_TARBALL_BYTES` 设为 `64 MiB`。先看响应头 `Content-Length`, 超限直接取消响应流; 流式读取时也会逐块累加字节数, 防止服务端虚报或省略 `Content-Length` 把内存撑爆。
2. **同源鉴权不外泄**: 从 `~/.npmrc` 或 `~/.bunfig.toml` 拿到的 `authToken` 经过控制字符清洗 (`sanitizeToken`), 并且只在请求 `dist.tarball` 与 registry 同源 (`sameOrigin`) 时才附带 `Authorization: Bearer` 头。所有异常消息都会经 `cleanMsg` 把 token 替换成 `[REDACTED]`, 不往终端漏半个凭据字符。
3. **摘要校验与常量时间比对 (`verifyTarballDigest`)**: 优先核对 npm 元数据里的 `dist.integrity` (即 SRI, Subresource Integrity 子资源完整性校验, 支持 `sha512` 和 `sha256`), 缺 `integrity` 时回退到 40 位十六进制 `dist.shasum` (`sha1`)。两者都没有直接拒绝安装。比对摘要时统一用 `node:crypto` 的 `timingSafeEqual` 做常量时间比对, 避免按字节短路泄露。

## 纯 JS 解包器怎么防炸弹和 Zip-Slip

为了让单文件 CLI 不依赖系统里有没有 `tar` 命令 (尤其在精简容器或 Windows 上), `src/tar-extract.ts` 用纯 TypeScript 写了 POSIX `USTAR` (标准 tar 归档头格式) / `PAX` (支持长文件名的扩展头格式) / `GNU` `.tgz` 解包器, 硬性阻断四类恶意压缩包:

- **解压炸弹 (Gzip / Tar Bomb)**: 压缩包上限 `64 MiB` (`MAX_TARBALL_COMPRESSED_BYTES`), 解压后总字节上限 `256 MiB` (`MAX_TARBALL_UNCOMPRESSED_BYTES`), 文件条目上限 `20,000` (`MAX_TARBALL_ENTRY_COUNT`)。`gunzipSync` 也传入了 `maxOutputLength`, 在解压阶段就直接掐断超限流。
- **Zip-Slip 路径穿越**: 每个条目的路径会剥离 npm tarball 默认的顶层 `package/` 目录, 拒绝 NUL 字节、拒绝以 `/` 或 Windows 盘符开头的绝对路径, 也拒绝任何包含 `..` 的段 (`sanitizeArchiveRelativePath`), 防止压缩包借 `../` 写到目标目录外面去。落盘前再做一次 `resolve(targetDir, relPath)` 前缀归属核对。
- **链接逃逸**: 遇到符号链接 (`typeFlag === '2'`) 或硬链接 (`typeFlag === '1'`) 一律直接报错拒绝, 不给压缩包借软链跳出目标目录的机会。
- **头部校验与产物自检**: 逐块验证 512 字节 tar 头的无符号校验和 (`verifyHeaderChecksum`), 兼容 `PAX` 扩展长文件名 (`typeFlag === 'x'` / `'g'`) 与 GNU 长路径 (`'L'`), 并保留原文件可执行权限位。解包完成后还会调用 `verifyExtractedCliBundle` 核对 `package.json`、声明的 `bin` 入口、隔离配置 `bin/bunfig.toml` 以及 `dist/manifest.json` 产物摘要确实匹配。

## 家目录源配置按管理器分流

很多用户的机器上同时装了 `bun` 和 `npm`, 且 `~/.bunfig.toml` 与 `~/.npmrc` 里的源地址和鉴权 token 并不相同。如果查版本走一套配置, 真正装包走另一套配置, 就会出现"查到有新版, 一更新却 404 或 401"。

`src/registry.ts` 与 `src/config-parse.ts` 按这个优先级推导 registry 和同源 token:

```text
显式 --registry > 环境变量 (<TOOL>_REGISTRY > CLIS_REGISTRY > NPM_CONFIG_REGISTRY / npm_config_registry) > 家目录配置 > https://registry.npmjs.org
```

读取家目录配置时, 严格按目标包管理器 `pm` 分流:

- `pm === 'bun'`: 先读 `~/.bunfig.toml`, 未命中再回退 `~/.npmrc`。
- `pm` 为 `npm` / `pnpm` / `yarn` / `volta`: **只读** `~/.npmrc`, 绝不混读 `~/.bunfig.toml`。
- `pm` 未确定 (例如检查阶段或 `unknown`): 优先 `~/.npmrc`, 未命中回退 `~/.bunfig.toml`。

另外有一条安全硬底线: **绝不读取当前工作目录 (cwd) 下的 `.npmrc` 或 `bunfig.toml`**。不然用户只要在一个陌生仓库里跑了更新命令, 对方项目里的恶意 `.npmrc` 就能把 CLI 的更新源和鉴权请求劫持走。

## 空 cwd 隔离与 `buildIsolatedEnv`

不光查源时不读当前目录, 真正拉起包管理器子进程时也一样要防当前目录污染。例如项目目录下如果有 `package.json`、`bunfig.toml` 或 `.yarnrc.yml`, 在里面跑全局更新可能会被当成项目本地操作, 甚至被 `package.json` 的生命周期脚本带偏。

`src/exec-core.ts` 用三层隔离把子进程关进干净的沙箱:

1. **独立空工作目录 (`withIsolatedCwd`)**: 每次执行前在系统临时目录新建一个空的 `cli-update-*` 目录作为子进程 `cwd`, 跑完在 `finally` 里清理。
2. **环境净化 (`buildIsolatedEnv`)**: 剥离宿主进程可能残留的 `npm_execpath`、`npm_lifecycle_event`、`npm_lifecycle_script`、`npm_package_json` 和 `INIT_CWD`。跑只读版本/全局根探测命令 (`src/probe.ts`) 时还会额外注入 `COREPACK_ENABLE_DOWNLOAD_PROMPT=0`, 防止 Corepack (Node.js 自带的包管理器垫片工具) 弹出交互确认把探测卡死。
3. **绝对 PATH 解析 (`parseAbsolutePathDirs`)**: 找可执行文件时主动剔除 `PATH` 里的空串和相对路径 (包括 `.` 以及 Git Bash 常见的非盘符路径), 只认绝对目录, 堵死当前目录同名可执行文件劫持。

## Windows 为什么要绕开 `.cmd` 直调 `node.exe`

在 Windows 上, `npm`、`pnpm`、`yarn` 放在 `PATH` 里的通常是 `.cmd` 批处理脚本。按 Node.js 安全规范禁用 `shell: true` 后, 直接 `spawn` 一个 `.cmd` 会失败; 而如果转给 `cmd.exe /c`, 批处理内部再通过 `%*` 转发参数时, 空格、引号以及 `& | < > ^ ( ) % !` 这些元字符会经历两次解析, 极易被断句甚至命令注入。

`src/windows-exec.ts` 的处理分两步:

1. **优先直调 `node.exe` + JS 入口 (`resolveWindowsBatchDirectJs`)**: 找到 `npm.cmd` / `pnpm.cmd` / `yarn.cmd` 所在目录后, 直接去相邻位置找 `node_modules/npm/bin/npm-cli.js`、`node_modules/pnpm/bin/pnpm.cjs` 或 `yarn.js` (含 Corepack 路径), 配上同目录或 `PATH` 里的原生 `node.exe`, 彻底绕开 `cmd.exe` 壳层。
2. **兜底精确转义 (`buildWindowsBatchCommandLine`)**: 万一找不到对应的 JS 入口 (例如某些自定义封装), 才通过 `ComSpec` (`/d /s /c`) 搭配 `windowsVerbatimArguments: true` 调用批处理。此时会拒绝 `\r`、`\n`、`\0`、`"` 等无法安全转义的字符, 并将 `%` 与 `!` 拆出双引号做 `^^^%` / `^^^!` 多层转义, 对末尾反斜杠加倍防吞引号。

## Windows 独立版自卸载的延迟清理 (私有运行时与 `.cmd` 入口)

在 Windows 一键脚本独立安装 (`standalone`) 形态下, 自卸载存在两类 Windows 专属进程自锁问题: 一是卸载最后一个工具并回收共享私有运行时 (`%LOCALAPPDATA%\clis\runtime`) 时, 若当前进程本身正由该目录下的 `bun.exe` 执行, 同步删除会因文件句柄锁定触发 `EBUSY`/`EPERM`; 二是用户经 `bin/<tool>.cmd` 包装脚本执行卸载时 (`install.ps1` 注入 `CLIS_ENTRY_ARGV1=%~f0`), 若在 `bun.exe` 退出前同步删掉 `.cmd` 与 `bin/`, 退回 `cmd.exe` 执行后续 `exit /b %ERRORLEVEL%` 会报错并返回非零退出码。

`src/uninstall-win32-cleanup.ts` 的 `scheduleWindowsDelayedRuntimeCleanup` 处理策略如下:

1. **严格路径边界守卫**: `isSafeScheduledRuntimeDir` / `isSafeScheduledDataDir` 仅放行无控制符、`\\?\`/UNC、`.`/`..` 穿越、多斜杠与首层 8.3 短名、严格位于 `<dataDir>/runtime` 且非系统保留目录 (`Windows` / `Program Files*` / `ProgramData` 及其子路径, 以及 `Users` 根目录本体) 的目录 (兼容自定义 `-DataDir` / `CLIS_INSTALL_HOME`); `isSafeScheduledBinPath` 仅放行无控制符、`\\?\`/UNC、`.`/`..`、多斜杠、系统保留目录及首层 8.3 短名、严格位于非根非用户根目录下的 `.cmd`/`.bat` 入口, 空 `binDir` 仅在位于 `dataDir` 内部时才一并清理。
2. **脱离父 Job Object 的零注入延迟清理**: 经 `cmd.exe /d /s /c "start \"\" /b powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand ..."` (`windowsVerbatimArguments: true`、`stdio: 'ignore'`、`windowsHide: true`) 派生脱离父进程生命周期的隐藏 PowerShell 清理进程, 并同步校验 `cmd.exe` 退出码确认调度生效 (避免 Bun Windows 下直接 `spawn(..., { detached: true })` 随父进程退出被 Job Object 终止); 全部动态路径与父 PID 经 `CLIS_CLEANUP_*` 环境变量与 `-LiteralPath` 传入固定 Base64 常量脚本, 先 `Wait-Process` 等父进程退出, 再对目标本体及 `runtimeDir` 全部子项校验非 `ReparsePoint` 软链/NTFS Junction 后重试清理, 并在收尾后清理空 `dataDir`。
3. **兜底提示**: 仅当延迟清理进程无法调度或路径不满足安全边界时, 才回退为清晰告警提示用户手动删除残留目录。

## 修订记录

| 日期       | 修订说明                                                                           |
| ---------- | ---------------------------------------------------------------------------------- |
| 2026-12-03 | 初版: 依据 `tarball.ts`、`tar-extract.ts`、`registry.ts`、`windows-exec.ts` 等整理 |
| 2026-12-04 | 补充 Windows 独立版自卸载私有运行时延迟清理与 `ReparsePoint` 守卫设计              |
