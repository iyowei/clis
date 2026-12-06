# ADR 0032: OS 专属包平台物理拒装与 Windows 独立版延迟自卸载

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-04
> **关联**: [ADR 0029](0029-unified-installer-and-homebrew-distribution.md)、[ADR 0030](0030-cli-updater-single-bundle-and-explicit-boundaries.md)、[供应链校验与子进程隔离](../../packages/cli-updater/docs/designs/supply-chain-and-isolation.md)、[smoke-install.ts](../../scripts/smoke-install.ts)、[uninstall-win32-cleanup.ts](../../packages/cli-updater/src/uninstall-win32-cleanup.ts)

---

## 背景

仓里的五个 CLI 工具并不全是跨三端 (`darwin` / `linux` / `win32`) 的, 有一部分直接绑在特定操作系统的硬件上。我在 Linux / Windows / macOS 三路 CI 和 Windows 真机自卸载上跑过几轮, 撞上了两个靠通用逻辑兜不住的平台问题。

第一个问题是 macOS 专属包在 Linux 和 Windows 上照样能被 npm 装进去。如果在 Linux 或 Windows 机器上敲 `npm install -g @iyowei/fan-cli`, npm 之前会照单全收, 把包连同约 285 KiB (写作当日 252 KiB) 的 `Mach-O` (macOS 原生二进制可执行文件格式) 文件一起写进磁盘, 直到真正运行 `fan` 才报错。原因很直接: `@iyowei/fan` 与 `@iyowei/fan-cli` 底层靠原生 `IOKit` (macOS 系统硬件驱动框架) 调用 `AppleSMC` (苹果主板上的硬件传感器与风扇芯片), 离开 macOS 根本没法工作, 但此前这两个包的 `package.json` 一直没声明 `os` 字段。连带地, 全仓装包冒烟脚本 (`scripts/smoke-install.ts`) 也需要认出这类按 OS 受限的包, 在非匹配平台上不是跳过不管, 而是反过来验证「装不上」。

第二个问题是 Windows 独立版执行 `<tool> uninstall` 时删不掉自己。通过根目录 `install.ps1` 安装的独立版 CLI 落在 `%LOCALAPPDATA%\clis\` 下, 入口是 `bin\<tool>.cmd`, 运行时是同目录下的私有 `runtime\bun.exe`。在 macOS / Linux 这类 POSIX 系统上删掉一个正在执行的二进制文件只是解除目录项, 内核会等进程退出再回收 `inode` (类 Unix 文件系统里保存文件数据与元信息的索引节点); 换到 Windows 就不一样了, 正在运行的 `bun.exe` 映像与正在执行的 `.cmd` 批处理句柄会被系统死锁, 同步调用 `rmSync` 必报 `EBUSY` 或 `EPERM`。我试过把清理推到后台进程, 但在 Bun Windows 下直接 `spawn('powershell.exe', ..., { detached: true })` 还是行不通: 子进程依然留在父进程的 Windows `Job Object` (系统用来把父子进程捆绑回收的作业对象) 里, 主进程一退出, 刚拉起来的清理进程立刻被系统顺手杀掉, 清理还是半途而废。

## 备选方案

在定下最终方案之前, 我先排除了三条看似省事的路子:

- **只在运行期检查 `process.platform === 'darwin'`, 不在 `package.json` 声明 `os`**: 这样做会把注定跑不起来的 `fan` 放行进 `npm install`, 白白浪费下载体积, 还会把一条注定报错的全局命令留在本地。
- **Windows 自卸载碰到 `EBUSY` 时直接打印手动删除命令, 不做自动回收**: 独立版安装器建了私有 `runtime\` 和 `.cmd` 入口, 卸载时却让人自己翻进 `%LOCALAPPDATA%\clis\` 手删目录, 善后断在半路, 也很容易留下孤立的几十 MB 运行时目录。
- **在 Windows 上直接用 Node/Bun 的 `spawn('powershell.exe', { detached: true })`, 并把待删路径拼进 PowerShell 脚本字符串**: 在 Bun Windows 下这招逃不出父进程的 `Job Object`, 主进程退出时清理脚本会跟着被杀; 同时直接把路径拼进命令字符串会引入引号与特殊字符注入风险, 一旦目录下混进软链或目录联接 (Windows `ReparsePoint`, 系统用来做路径重定向的重解析点), 清理会顺着链接把目录外的文件误删掉。

## 决策

### 1. 用 `package.json` 声明 `os` 拦住跨平台误装, 并反向验证拒装

我把 OS 专属包的平台约束前移到包元数据本身, 同时把「非匹配平台装不上」做成 CI 的正向断言:

- **源头声明 `os` 字段**: 绑定特定操作系统的包, 必须在 API 主包与 CLI 包的 `package.json` 同步声明标准 npm `os` 字段。以 `fan` 为例, `@iyowei/fan` 与 `@iyowei/fan-cli` 都声明 `"os": ["darwin"]`; 执行 `bun run new:tool <name> --macos-only` 建新包时也会同步生成这个字段。
- **冒烟脚本按平台分流**: [scripts/lib/smoke-install-paths.ts](../../scripts/lib/smoke-install-paths.ts) 里的 `matchesPackageOs()` 按 npm `os` 语义 (同时支持正选列表与 `!os` 排除项) 判断包是否匹配当前宿主机 `process.platform`。拿到这个判断后, [scripts/smoke-install.ts](../../scripts/smoke-install.ts) 在打完 `.tgz` 后走两条路:
  - 平台匹配时, 照常跑完整的 `npm install --global`、`bun add` 以及含恶意 `bunfig.toml` 的双运行时 `shim` (包裹运行时路径与隔离参数的启动垫片) 冒烟。
  - 平台不匹配时, 调用 `assertNpmRejectsIncompatibleOs()` 真实执行离线 `npm install --global`, 断言退出码非零且输出命中 `EBADPLATFORM` (npm 的不兼容平台错误码) 或 `Unsupported platform`。这样一来, `@iyowei/fan-cli` 在 Linux 与 Windows CI 上不是「被跳过」, 而是实打实把「平台物理拒装」测绿。
- **三条分发通道口径拉齐**: 在一键安装器这边, 对 `platforms` 不含 `win32` 的工具会生成一份 9 行零外网的 `packages/<cli>/install.ps1` 拒装脚本 (详见 [工具清单与启动器单源流水线](../designs/tool-registry-and-launcher-pipeline.md))。加上 npm `os` 字段和 Homebrew 的 `depends_on :macos`, 三条分发入口的平台拦截规则完全对齐。

### 2. Windows 独立版卸载脱离 Job Object, 在后台延迟清理

我在 [packages/cli-updater/src/uninstall-win32-cleanup.ts](../../packages/cli-updater/src/uninstall-win32-cleanup.ts)、[packages/cli-updater/src/uninstall-exec.ts](../../packages/cli-updater/src/uninstall-exec.ts) 与 [packages/cli-updater/src/uninstall-runner.ts](../../packages/cli-updater/src/uninstall-runner.ts) 里实现了一套受控的延迟清理机制。这套机制只在 Windows 独立版卸载时触发, 且只覆盖两类删不掉自己的现场: 删完最后一个工具需要回收私有 `runtime`, 或者当前进程正由自身 `.cmd` 入口 `CLIS_ENTRY_ARGV1` 拉起、需要回收这份 `.cmd`。具体拆成四个环节:

1. **借 `cmd.exe` 的 `start /b` 逃出父 `Job Object`**: 卸载逻辑通过 `spawnSync(comspec, ['/d', '/s', '/c', cmdLine], { windowsVerbatimArguments: true, windowsHide: true, timeout: 5_000 })` 拉起一条 `cmd /d /s /c` 命令行, `cmdLine` 的命令主体是 `start "" /b "<powershell.exe>" -NoProfile -NonInteractive -WindowStyle Hidden -EncodedCommand <base64>` (外层套双引号交给 `cmd /s /c` 剥离)。启动前先经 `SystemRoot` / `SYSTEMROOT` / `WINDIR` 拼出绝对路径的 `cmd.exe` 与 `powershell.exe`, 防止被 `PATH` 劫持。靠 `start /b` 让 PowerShell 进程脱离当前 `Job Object`, 同时同步等 `cmd.exe` 返回, 就能确切知道调度是否成功; 如果调度失败, 回退为告警并给出手动删除路径。
2. **固定编码传脚本, 参数全走环境变量**: PowerShell 清理脚本以固定常量的 UTF-16LE Base64 编码经 `-EncodedCommand` (PowerShell 原生接受的编码脚本参数) 传入, 运行期不拼接脚本文本。父进程 PID 与所有待删路径一律通过环境变量 (`CLIS_CLEANUP_PID`、`CLIS_CLEANUP_BIN_PATH`、`CLIS_CLEANUP_BIN_DIR`、`CLIS_CLEANUP_RUNTIME_DIR`、`CLIS_CLEANUP_DATA_DIR`) 注入, 脚本内全部配合 `-LiteralPath` (按字面路径解析、不展开通配符) 使用, 免疫路径空格、通配符和引号注入。
3. **调度前卡死路径边界, 删除前拦住 `ReparsePoint`**:
   - 调度前先由 JS 侧做强校验: `isSafeScheduledRuntimeDir()` / `isSafeScheduledDataDir()` 要求 `runtimeDir` 严格落在 `dataDir` 之内 (`<dataDir>/runtime`)、拒绝 `C:\Windows` / `C:\Program Files*` / `C:\ProgramData` 及其子路径、拒绝 `C:\Users` 根目录本体 (放行 `C:\Users\<user>\...` 用户目录), 并拦截 `\\?\`、UNC、`.`/`..`、多斜杠与根下 8.3 短名绕过, 兼容自定义 `-DataDir` / `CLIS_INSTALL_HOME`; `isSafeScheduledBinPath()` 要求后缀为 `.cmd` 或 `.bat` 且无 `..` 穿越。
   - 执行期 PowerShell 脚本先跑 `Wait-Process -Id $p -Timeout 15` 等父进程退出, 再最多重试 20 轮 (每轮间隔 250 ms; 如果包含 `.cmd` 入口, 开头先让步 150 ms)。在删除 `binPath`、`binDir`、`runtimeDir` (递归检查子项) 以及收尾空 `dataDir` 之前, 逐一检测 `[IO.FileAttributes]::ReparsePoint`, 只要碰到符号链接或目录联接就立即跳过, 绝不穿越出去。
4. **把排队清理的路径透给调用方**: 计划在后台回收的路径会通过 `scheduledRemovalPaths` 字段透出到 `uninstall --json` 载荷中, 人类模式下则打印「已安排退出后自动清理」的提示。调用方和自动化测试都能准确区分哪些路径已经同步删完, 哪些路径已排队延迟删除。

## 后果

- **正面**: `fan` 在非 macOS 平台上从安装源头就被 npm、`install.ps1` 和 Homebrew 三路拦住, Linux 与 Windows CI 持续验证 `EBADPLATFORM` 拒装不回归。在 Windows 独立版上执行 `<tool> uninstall --yes`, 进程退出后数秒内就能把 `apps/<tool>`、`bin/<tool>.cmd`、`runtime\` 和空 `clis\` 根目录清理干净, 同时避开了路径注入与软链逃逸风险。
- **代价**: Windows 延迟清理依赖宿主机 `cmd.exe` 与 `powershell.exe` 可用, 在极少数锁死 PowerShell 的企业终端上会安全降级为打印手动删除提示。另外, 进程退出后存在百毫秒到数秒级的异步清理窗口, 测试与脚本如果在卸载后立刻检查目录残留, 需要留出短暂等待, 或者直接依赖 `scheduledRemovalPaths` 语义。
