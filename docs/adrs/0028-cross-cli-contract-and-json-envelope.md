# ADR 0028: 统一跨 CLI 公共契约与分级 JSON 输出信封

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-03
> **决策者**: 沈委
> **标签**: [工程, 架构, 契约]
> **影响范围**: [packages/cli-i18n, packages/cli-tty, packages/cli-updater, packages/sweep-cli, packages/codd-cli, packages/fan-cli, packages/wake-cli, packages/create-clis, scripts/generate-launchers.ts, scripts/lint-cli-contracts.ts]

---

## 五个工具各自长大后, 公共边界开始漏风

仓库刚起步时只有 `sweep` (工作区多技术栈清理器) 这一个命令行工具, 怎么写参数解析、怎么排帮助页, 我一个人盯得过来。后来 `codd` (MongoDB 9.0 部署装配器)、`fan` (Mac 风扇转速控制器)、`wake` (跨网段与 SSH 跳板机远程唤醒工具) 和 `create-clis` (集合仓脚手架生成器) 陆续进来, 带 `bin` 的 CLI 一字排开变成了五个。工具一多, 单包时代顺手凭习惯写的入口就开始从接缝处漏风。

最先撞到墙的是启动器。按 [ADR 0009](0009-npm-distribution-form.md) 的分发架构, 每个 CLI 都在 `bin/` 下挂着以 `#!/usr/bin/env node` 开头的 `.mjs` 入口, 跑起来后先按「Bun 优先, Node `>= 22.18.0` 回退」挑运行时。问题出在 Bun 默认太勤快, 它会自动读取当前工作目录 (就是用户敲命令时所在的目录, 简称 `cwd`) 下的 `bunfig.toml` 和 `.env`。有一次我在一个测试目录里随手敲了全局命令, 目录里恰好躺着一份配坏的 `bunfig.toml`, 结果全局工具连业务代码一行都没跑就先崩在预加载钩子 (`preload`) 上。Windows 那边更麻烦: `cmd` 找可执行文件默认先翻当前目录再查 `PATH`, Git Bash 又常把 `/usr/bin` 这种不带盘符的路径塞进 `PATH`, 如果启动器直接拿裸命令名起子进程, 站在不可信目录里运行随时可能命中别人放的同名脚本。还有个更隐蔽的坑: 用户传 `--` 想告诉命令行「后面全当普通文件或目录名处理」, 结果经过 `bun entry.mjs -- ...` 启动时, Bun 会先把排在脚本后面的第一个 `--` 当成自己的分界符吞掉, 业务代码里的 `process.argv` 根本接不到那个 `--`。

接着走样的是人机界面与双语帮助。用户或者脚本设了 `NO_COLOR=1` 关掉颜色, 个别错误分支还是会往外漏 ANSI SGR 转义码 (终端用来染色的控制序列, 写进纯文本日志里就是一串 `[1;34m` 乱码)。帮助页里的排版也容易各算各的: 等宽终端里汉字占 2 个显示列、ASCII 占 1 列, 一旦某个工具按字符数凑空格, 或者把子命令、选项、退出码分开算左栏宽度, 80 列窄窗里右侧说明就会拧成锯齿甚至直接折行溢出。

更大的一块断层落在给脚本和 AI Agent 调用的时候。人坐在屏幕前看终端能认出绿色的 `✓` 和红色的 `✗`, 机器调命令行靠正则去抠彩色文本是在赌命。早期有的工具没在 `--help` 里标明支持 `--json`, 有的传了 `--json` 却在报错时往 `stderr` 吐一串纯文本, 还有的在非交互管道 (即没有关联真实键盘屏幕的运行环境, 与 `TTY` 交互终端相对) 里照样弹出确认提示, 直接把自动化进程卡死在标准输入上。除此之外, 集合仓里所有非 `private` 包共用同一个 Git 仓库, 新包一旦漏改 `package.json` 里的 `repository.directory` 或把 `homepage` 指回仓库根目录, 发到 npm 后包主页链接全指错了地方。

## 试过又放下的几条路

**[方案 A: 抽一个大一统 CLI 框架基座, 从参数解析到全部领域命令的 JSON 返回结构一刀切拉齐]**
放弃理由: 五个工具在交互现场上的脾气差别太大了。`codd` 要拉起 4 步交互向导并画参数公式卡片; `fan` 调速后要在真实终端里每隔 80 毫秒原地刷新监控风扇实际转速爬升; `wake` 等待目标机器开机时要刷单行流光进度并接住 `Ctrl+C` 双击强退; `sweep` 遇到危险路径则要靠安全闸整批拒绝。把这些流程塞进一套重框架里, 既会引入多余耦合、破坏各 CLI 零第三方运行时依赖的单文件分发承诺 (见 [ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md)), 也会逼着已经稳态运行的 `fan`、`wake` 领域报告在 1.x 内硬拆字段结构, 打破既有脚本兼容性。

**[方案 B: 只立一份文档规范, 靠 Code Review 人工对照]**
放弃理由: 这条路我在 [ADR 0005](0005-engineering-gates-and-hooks.md) 里早就放弃过。五个 CLI 加上各自的双语子命令、三端启动器和错误分支, 指望每次改完代码靠人脑同时记住 `lang --help --lang en` 没超过 80 列、未知参数加 `--json` 吐没吐 `INVALID_ARGUMENT`、以及 `.cmd` 有没有防吞 `--`, 等于指望维护者永远不走神。没有机检闸门拦在前面, 契约走样只是早晚的事。

**[方案 C: 只靠每个包自己的单元测试覆写内存 IO 钩子自证]**
放弃理由: 各包的单测为了跑得快、免受本机配置干扰, 通常直接调内部 `runCli` 函数并把读写流换成内存数组。单测跑全绿只能说明解析器逻辑对了, 测不到真实 `bin/*.mjs` 入口经受隔离家目录 `HOME`、`TERM=dumb`、`LC_ALL=C` 以及跨进程透传退出码时的完整行为。

## 公共壳拉齐与分级 JSON 信封方案

思来想去, 真正该钉死的是「所有工具共用的那层外壳」, 而不是把各个工具独特的业务手脚捆住。我把这套跨 CLI 约束分成五块落地。

### 三端启动器落死环境隔离与前置 `--` 护送

各包沿用 [ADR 0009](0009-npm-distribution-form.md) 的 `dist/manifest.json` 摘要自证 (核对 `schemaVersion === 1` 与 `cliSha256`, 拒收不匹配产物; 默认支持开发态回退 `src/cli.ts`, `codd` 与 `create-clis` 在各自 `package.json` 通过 `"clisLauncher": { "sourceFallback": false }` 声明严格只认构建产物), 全部五个 CLI 包的 `bin/<name>`、`bin/<name>.cmd`、`bin/<name>.mjs`、`bin/<name>.d.mts` 与 `bin/bunfig.toml` 统一由 [generate-launchers.ts](../../scripts/generate-launchers.ts) 与 [launcher-template.ts](../../scripts/lib/launcher-template.ts) 单源生成, 并在所有入口守住三道防线:

- **只认绝对 `PATH`, 绝不踩 `cwd`**: `bin/*.mjs` 在 POSIX 下只扫描 `/` 开头的绝对 `PATH` 目录; 在 Windows 下用 `WIN32_ABS_DIR_RE` (校验盘符路径或形如 `\\server\share` 的 UNC 网络路径) 过滤 `PATH` 并只认 `.com`/`.exe`, 挡掉 Git Bash 混进来的 `/usr/bin` 盘根相对路径。Windows `.cmd` 包装统一用 `%%~$PATH:I` 强制只搜 `PATH` (仅在命中 Bun 时置位 `IS_BUN=1` 与 `CLIS_BUN_ISOLATED=1`), 绕开 `cmd` 默认优先搜索当前目录的行为; 全部五个包的 POSIX `sh` 包装 (Linux 与 macOS 的通用壳脚本, 包含 `sweep`、`codd`、`fan`、`wake` 与 `create-clis`) 均在壳层清空 `CDPATH`, 执行 `/` 开头绝对路径遍历 (`find_abs_exec`), 并对 `readlink` 符号链接解析设 40 跳上限防环。
- **Bun 启动隔离配置 (`bin/bunfig.toml`)**: 每个 CLI 包的 `bin/` 目录下必须自带一份只写着 `preload = []` 和 `env = false` 的 `bunfig.toml`。只要启动器选中 Bun, 就必须强制传入 `--config=<pkg>/bin/bunfig.toml` 与 `--no-env-file` 并注入 `CLIS_BUN_ISOLATED=1`; 如果缺失这份文件直接拒绝执行, 绝不退回到无隔离态。这相当于让全局 CLI 自带干净钥匙进门, 不碰当前项目目录下任何可能带毒的 `bunfig.toml` 或 `.env`。启动器同时把初始入口路径存进 `CLIS_ENTRY_ARGV1`, 方便后续自更新引擎认出 `bun link` 一类源码开发软链。
- **防吞前置 `--`**: 无论是在 POSIX `sh` (`set -- -- "$@"`), Windows `.cmd` (对 Bun 无条件追加 `-- %*`, 避免读取 `%~1` 引发引号奇偶反转注入), 还是在 `.mjs` (`extra[0] === '--' ? ['--', ...extra] : extra`) 里, 只要走 Bun 执行路径, 启动器就人为在前面垫一个 `--`, 替后面的真参数把 Bun 吞掉的那一刀先挡下来。

### 三座私有共享库收口人机界面与双语排版

按照 [依赖方向纪律](../designs/dependency-direction.md) 与 [包分类与发布协议](../designs/package-classification.md), 通用能力下沉到三个标记 `"private": true`、`"clisRole": "shared-lib"` 的仓内私有库, 在各 CLI 构建期直接内联进单文件产物, 不发 npm 也不增加终端用户的运行时依赖:

- `@iyowei/cli-tty` ([包 README](../../packages/cli-tty/README.md)) 提供纯函数东亚显示列宽计算、基于 `NO_COLOR` / `TERM=dumb` / TTY 的双通道着色判定、ANSI SGR 样式以及旋转器与确认提示基座;
- `@iyowei/cli-i18n` ([包 README](../../packages/cli-i18n/README.md)) 统一处理中英双语探测与四层优先级 (`--lang` > `<TOOL>_LANG` > `CLIS_LANG` > 工具独立 `lang.json`, 默认跟随操作系统语言 `system`), 导出 `stripLangArgs` 前置剥离 `--lang` (允许各工具传入自身的 `valueFlags` 集合, 防止 `--exclude --lang` 这类连写被误拆), 并在帮助视觉原语模块 [help-primitives.ts](../../packages/cli-i18n/src/help-primitives.ts) 单源维护帮助页标题徽标 `HELP_BAR_BLOCK`、`HELP_RULE` (76 列横线)、统一色盘 `createHelpStyles` 与尾部 `formatExitAndDocsSection` (`退出码 / Exit Codes` 及 `文档与源码 / Docs & Source`);
- `@iyowei/cli-updater` ([ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md) 与 [入口契约](../../packages/cli-updater/src/index.ts)) 统一承接 `update` 与 `uninstall`, 单源导出 `UPDATE_VALUE_FLAGS` 与 `UNINSTALL_VALUE_FLAGS` 给各工具的 `stripLangArgs` 复用, 同时提供 `UninstallExtraHooks` 让具体工具申报专属清理逻辑 (例如 `fan` 挂接 `--keep-daemon` 与 macOS `LaunchDaemon` 后台守护服务的卸载清理, `sweep` 与 `wake` 在 `SWEEP_CONFIG` / `WAKE_CONFIG` 指向外部配置时给出保留提醒)。

在此基础上, 全部 CLI 的基础人类界面严守四条红线: `-V` / `--version` 退出 `0` 且输出精确等于 `package.json` 版本号 (`codd` 另兼容 `-v`); `--help` 与 `-h` 逐字一致、退出 `0`、`stderr` 为空且 `NO_COLOR=1` 下零 ANSI 泄漏; 同一帮助页内所有两栏区 (子命令、选项、示例、说明、退出码) 必须把左栏文本一次性汇总给 `computeHelpDescColumn` 算出全页唯一的右栏起点 `descCol` 再由 `alignHelpRow` 输出对齐, 换行续行同样对齐到 `4 + descCol`; 主帮助页以及 `lang` / `update` / `uninstall` 子命令的中英双语帮助页, 每行在东亚宽度下严格 `<= 80` 显示列且必须带有退出码分区。

### 分级 JSON 信封: 公共控制面统一, 领域输出如实分层

用 JSON 信封 (即用 `{ ok: true, ... }` 或 `{ ok: false, error: { code, message } }` 包一层确定性成功或失败标志) 给机器调命令行时, 我没有拿理想化的统一大表掩盖现实差异, 而是按当前代码实情定下明确的分级边界:

> **分级边界**: 全部 CLI 的公共控制面 (`--version --json`、`--help --json`、`lang --json`、`update --json`、`uninstall --json`)、错误通道与非交互拒执行规则 100% 强制走统一信封; 各工具自己的领域命令按既有演进现状分档管理, 所有后续新进仓的 CLI 工具领域命令从第 1 天起一律走 `ok: true` 信封。

把全仓五个 CLI 当前真实的 `--json` 行为摊开对照,

| 层面 / 工具                     | 覆盖命令或入口                                                                   | `stdout` 正常输出结构                                                                                                                                                                                                                                                                                                                                                                                                                                                | `stderr` 错误与退出码行为                                                                                                                                                                                                              |
| ------------------------------- | -------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **公共控制面 (全仓统一)**       | `--version --json` / `-V --json`、`--help --json`、`lang`、`update`、`uninstall` | 版本返回 `{ ok: true, version }`; 帮助返回 `{ ok: true, help }` (纯文本无 ANSI); `lang` / `update` / `uninstall` 均返回带 `ok: true` 的结构化对象 (`fan` 的 `lang` 子命令已按同结构对齐)                                                                                                                                                                                                                                                                             | 参数非法、来源受拒或执行失败时 `stdout` 为空、`stderr` 输出单行无 ANSI 的 `{ ok: false, error: { code, message } }` 并退非零; 未知选项统一为 `INVALID_ARGUMENT`, 非交互 `uninstall --json` 缺 `--yes` 统一返回 `CONFIRMATION_REQUIRED` |
| **sweep (`@iyowei/sweep-cli`)** | 扫描预览、执行清理、`config`、`init --default`、`migrate`                        | 全部带 `ok` 顶层标志: 预览返回 `{ ok: true, mode: "preview", roots, totalBytes, entries, skipped, trailer, warnings }`; 执行返回 `{ ok: <bool>, mode: "execute", status, roots, releasedBytes, summary, entries, aborted?, warnings }`; 其余配置子命令同样带 `ok: true`                                                                                                                                                                                              | 整批未过安全闸 (`status === "rejected"`) 向 `stderr` 输出 `{ ok: false, error: { code: "BATCH_REJECTED", message, rejected } }` 退 `1`; 执行存在失败或中止时 `stdout` 的 `ok` 为 `false` 并退 `1`; 缺配置非交互拒盲扫等走标准错误信封  |
| **codd (`@iyowei/codd-cli`)**   | `init`、清单生成与 `--dry-run`                                                   | `init --json` 返回 `{ ok: true, schemaFile, sampleFile, sampleCreated, gitignoreFile, gitignoreCreated }`; 生成或预览返回 `{ ok: true, dryRun, deployId, mode, fingerprint, sizing, bundleDirs, backupDirs, stateFile, credentialsFile, warnings }`                                                                                                                                                                                                                  | `CliArgError` 映为 `INVALID_ARGUMENT`, `ConfigError` (含 `--json` 下拉起向导被拒) 映为 `CONFIG_ERROR`, 其余映为 `CODD_ERROR`, 均走 `stderr` 退 `1`; 交互取消在 `--json` 下输出 `code: "CANCELLED"` 并退 `130`                          |
| **create-clis**                 | 脚手架生成                                                                       | 必须同时传 `--yes --json`, 成功返回 `{ ok: true, targetDir, tier, vocabulary, executed }`                                                                                                                                                                                                                                                                                                                                                                            | 缺 `--yes` 映为 `INVALID_ARGUMENT`, 目标目录非空被拒映为 `TARGET_REJECTED`, 其余生成错误映为 `SCAFFOLD_ERROR`, 均走 `stderr` 退 `1`                                                                                                    |
| **fan (`@iyowei/fan-cli`)**     | `status`、`set`、`max`、`min`、`auto`、`boost`、`apply`、`persist`               | 领域命令直接返回强类型报告, 暂未包 `ok: true` 外壳: 控制与修改动作直接输出 `FanStatusReport`; 无参 `boost` 输出散热曲线状态对象 (`{ boostTempC, defaultBoostTempC, isDefault, minTempC, maxTempC, fullTempC, defaultFullTempC, minFullTempC, maxFullTempC, minSpanC, autoReleaseTempC, hotspotTempC?, persisted, fans, warnings }`); `persist` 输出 `PersistDaemonStatus` (`persist sync` 附带 `action`); `status --watch <sec>` 按行输出 `{ timestamp, ...report }` | 参数错误、非 macOS 平台、AppleSMC (Mac 硬件温控管理芯片) 或守护错误统一经 `emitCliError` 向 `stderr` 输出 `{ ok: false, error: { code, message, hint? } }` 并退 `1`                                                                    |
| **wake (`@iyowei/wake-cli`)**   | 唤醒目标、`list`、`doctor`、`init`                                               | 领域命令直接返回强类型报告, 暂未包 `ok: true` 外壳: 唤醒输出 `WakeReport`; `list` 输出 `{ configPath, defaultTarget, targets }`; `doctor` 输出 `WakeDoctorReport`; `init` 输出 `{ configPath, savedTarget, defaultTarget, target }`                                                                                                                                                                                                                                  | 参数、配置或初始化缺必选参数走 `{ ok: false, error: { code, message } }` 退 `1`; 但 `wake --json` 等待上线超时 (`status === "timeout"`) 时先向 `stdout` 输出完整 `WakeReport` 再跳过 `stderr` 错误信封, 直接返回退出码 `1`             |

同时立一条全仓通用的交互防挂死底线: 只要命令行带了 `--json`, 任何会阻塞等待标准输入确认的交互向导 (`codd` 向导、`sweep init`、缺少 `--name`/`--mac` 的 `wake init`、缺少 `--yes` 的 `create-clis` 或 `uninstall`) 必须立刻按错误信封拒绝执行并退 `1`, 不允许挂在输入流上等人类敲键盘。

### npm 发布包的元数据定位契约

仓内全部没有标 `"private": true` 的公开包 (涵盖 API 主包、CLI 包与 `create-clis`), `package.json` 里的 `repository.directory` 必须精确等于包相对仓库根的路径 (如 `packages/sweep-cli`), `homepage` 也必须包含对应的包相对路径段 (如 `https://github.com/iyowei/clis/tree/main/packages/sweep-cli#readme`), 禁止拿仓库根地址糊弄了事。

### 跨工作区契约闸门: 把规矩写进自动探测

为了防止这些契约变成墙上的摆设, 仓库在 [lint-cli-contracts.ts](../../scripts/lint-cli-contracts.ts) 实现了一条跨工作区只读闸门, 并作为 `lint:cli` 并行步骤挂进 [ci.ts](../../scripts/ci.ts) 的验证组。闸门通过 `listWorkspacePackages` 自动发现所有带 `bin` 的包 (新工具进仓即刻入网, 不用维护手工名单), 在隔离的临时 `HOME`/`USERPROFILE` 与受控环境 (`NO_COLOR=1` 禁色、`TERM=dumb` 模拟无高级控制码的哑终端、`LC_ALL=C` 固定基准区域、`CI_SKIP_UPDATE_CHECK=1` 跳过联网版本探针) 里起真实子进程核对:

- `-V` 与 `--version` 均退出 `0` 且版本串匹配 `package.json`;
- `--help` 与 `-h` 逐字一致、退出 `0`、`stderr` 为空、零 ANSI、带退出码分区且每行 (把临时家目录路径替换成 `~` 后) `<= 80` 显示列;
- 按 `package.json` 依赖自动探测 `@iyowei/cli-i18n` 与 `@iyowei/cli-updater`, 在中英文 (`--lang zh` 与 `--lang en`) 下逐项验证 `lang --help`、`update --help`、`uninstall --help` 的 80 列约束、退出码分区与零 ANSI;
- 检查 `package.json` `files` 白名单 (`bin/*.mjs` 与 `bin/bunfig.toml` 齐全且不漏发未泛化的 `bin/<name>` / `bin/<name>.cmd`), 并核对全部五个生成启动器文件 (含前置 `--` 转发守卫与 `bin/bunfig.toml`) 与单源模板逐字节一致;
- 检查 `--help` 文本是否声明了 `--json`, `--version --json` 是否返回 `{ ok: true, version }`, `--unknown-contract-probe --json` 是否在空 `stdout` + 非零退出下于 `stderr` 输出 `{ ok: false, error: { code: "INVALID_ARGUMENT", message } }` (无 ANSI), 以及按依赖探测 `lang --json` (`{ ok: true, locale }`)、`uninstall --help --json` (`{ ok: true, help }`) 和非交互无 `--yes` 的 `uninstall --json` 拒执行错误信封;
- 检查工作区全部非 `private` 包的 `repository.directory` 与 `homepage`。

## 这么定带来的收益与还留着的窟窿

把公共外壳用共享库加上真实进程闸门钉死后, 我自己再往集合仓里添新工具明显省心了很多。语言切换、80 列单轴线帮助排版、自更新自卸载和基础 JSON 控制面直接靠三个私有库开箱齐活, 写完不用担心因为某一次改文案不小心在英文模式下把某行撑爆到 82 列, 也不用担心新工具的 `.mjs` 启动器忘了防 `cwd` 劫持或吞掉前置 `--`。机器调用方拿到任意一个仓内工具时, 查版本、切语言、自更新、跑 `--help` 甚至出错时的 `INVALID_ARGUMENT` 都能走完全一样的判断逻辑, 不会被交互提示卡死。

代价和现状里还没拉齐的窟窿我也得一五一十记在这里, 省得后来人误以为全仓已经铁板一块:

- **两套领域 JSON 形态并存带来的适配负担**: 现在 `sweep`、`codd`、`create-clis` 的领域命令带了 `ok: true` 顶层信封, 而 `fan` 和 `wake` 直接序列化 API 主包的强类型报告 (`FanStatusReport`、只读 `fan boost` 阈值状态对象、`PersistDaemonStatus`、`WakeReport`、`WakeDoctorReport`), 尤其是 `wake [target] --json` 在超时场景下把 `WakeReport` 打到 `stdout` 后直接返回 `1` 而不写 `stderr`。这意味着在 1.x 周期内, 消费领域命令的外部脚本或 Agent 不能无脑只认 `ok: true`, 得按「分级 JSON 信封: 公共控制面统一, 领域输出如实分层」小节里的对照表区分工具处理 (`fan` 直接输出 `FanStatusReport` / `boost` 状态对象、`wake` 直接输出 `WakeReport`); 等 `fan` 和 `wake` 走到 `2.0.0` 大版本升级窗口时, 再把它们领域层的成功包装与超时错误输出口径一并对齐。
- **物理闸门的盲区与子进程开销**: 每多一个 CLI 包, `lint:cli` 就要在隔离 `HOME` 下多跑十几轮真实子进程探针 (设了 20 秒超时保护)。另外, 目前 `lint:cli` 为了不绑死各工具的领域演化, 故意没有检查各工具专属的领域命令字段, 也还没有把 `--help --json` 与 `-V --json` 写进自动探针 (全套启动器文件与 `bin/bunfig.toml` 存在性及内容已由单源模板对账直接锁死)。眼下这些口子由各包的单元测试、端到端 (e2e) 测试和 `verify:release` (各包的发布前置自证脚本) 白名单兜住; 以后哪个地方真出了跨包漂移, 直接把对应的黑盒探针塞进 [lint-cli-contracts.ts](../../scripts/lint-cli-contracts.ts) 即可。
- **启动器单源收口消除历史不对称**: 早期五个包的 POSIX `sh` 包装各自手工复制维护, 曾出现 `wake` 的 `sh` 壳层滞后于其余四包的情况。现已通过 [generate-launchers.ts](../../scripts/generate-launchers.ts) 与 [launcher-template.ts](../../scripts/lib/launcher-template.ts) 把五套启动器全部收归单源生成, 并由 `lint:cli` 与 [generate-launchers.test.ts](../../scripts/generate-launchers.test.ts) 拦截任何手工改写漂移。

---

## 验证方式与关联引用

**核验口径 (2026-12-03 源码核对与门禁机制):**

1. 跨工作区 CLI 契约闸门: 仓库根脚本 `bun scripts/lint-cli-contracts.ts` (即 `bun run ci` 的 `lint:cli` 并行步骤) 自动覆盖全部五个带 `bin` 的 CLI 包 (`@iyowei/sweep-cli`、`@iyowei/codd-cli`、`@iyowei/fan-cli`、`@iyowei/wake-cli`、`create-clis`)、单源启动器模板一致性 (`bun scripts/generate-launchers.ts --check`) 与全部非 `private` 包元数据;
2. 共享库与各工具独立测试: `@iyowei/cli-tty`、`@iyowei/cli-i18n`、`@iyowei/cli-updater` 各自单元测试以及五个 CLI 包自身的命令面单测与端到端 (e2e) 测试覆盖双运行时、`NO_COLOR=1` 降级与领域命令各自 JSON 结构;
3. 本文列出的全部控制面字段、领域命令现状差异 (`fan`/`wake` 无 `ok: true` 外壳与 `wake` 超时输出流向) 以及启动器行为, 均按 2026-12-03 仓内实际源码核对写入。

**关联引用:**

- 工程闸门体系与 `lint:cli` 单源编排见 [ADR 0005](0005-engineering-gates-and-hooks.md) 与 [ci.ts](../../scripts/ci.ts);
- 双运行时策略与 npm 分发启动器架构见 [ADR 0006](0006-dual-runtime-bun-first.md) 与 [ADR 0009](0009-npm-distribution-form.md);
- 双包结构演进与两级文档分层见 [ADR 0010](0010-dual-package-monorepo.md)、[ADR 0019](0019-two-tier-package-owned-docs.md) 与 [文档分层协议](../designs/docs-layering.md);
- 三类包判定与依赖方向红线见 [包分类与发布协议](../designs/package-classification.md) 与 [依赖方向纪律](../designs/dependency-direction.md);
- 仓内私有共享库契约见 [@iyowei/cli-i18n README](../../packages/cli-i18n/README.md)、[@iyowei/cli-tty README](../../packages/cli-tty/README.md) 与 [@iyowei/cli-updater ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md);
- 其余相关产品 ADR (含 `wake` `ADR 0025` 与 `fan` `ADR 0026`) 索引见 [wake 文档入口](../../packages/wake/docs/README.md) 与 [fan 文档入口](../../packages/fan/docs/README.md)。

## 演进注记 (2026-12-04)

- 随 [ADR 0031](0031-native-library-locale-and-sigint-contract.md) 落地, 跨 CLI 公共契约新增两项物理约束: ① 全部 API 主包在源头支持原生双语 (`*Locale`), 取代 CLI 层对异常文本的正则反译, 并由 `lint:cli` 对 `--lang en` 与 `--lang en --json` 强制零 CJK 字符校验; ② 明确跨 CLI `SIGINT` 分流契约, 任务或生成向导中断 (`create-clis`、`codd wizard`、`sweep` 扫描/清理 `SIGINT`、`wake` 探测/等待上线) 统一退 `130` (`--json` 下向 `stderr` 输出 `{ ok: false, error: { code: "CANCELLED", message } }`), 而流式监听命令 (如 `fan status -w`) 与仅放弃写入的交互确认 (`sweep init` / `migrate` / `wake init` / `uninstall`) 安静退 `0`。
- `packages/create-clis` 随跨语言转写契约套件外迁同步收敛为 `core` 与 `standard` 两档 (移除 `full` 档)。
