# 跨平台 CI 防线与远端真机预演

## 目录

- [1. 本地全绿上 CI 照挂的真实原因](#1-本地全绿上-ci-照挂的真实原因)
- [2. 把 GitHub Actions 踩坑压成 19 条静态红线](#2-把-github-actions-踩坑压成-19-条静态红线)
- [3. 锁文件对齐与 OIDC 发布凭据前置拦截](#3-锁文件对齐与-oidc-发布凭据前置拦截)
- [4. 单源步骤清单与三路 CI 分工](#4-单源步骤清单与三路-ci-分工)
- [5. 隔离 HOME 与宿主机探测诱饵](#5-隔离-home-与宿主机探测诱饵)
- [6. 为什么还要远端真机预演](#6-为什么还要远端真机预演)
- [7. 通用研发技能与转写基建的外迁收敛 (2026-12-04)](#7-通用研发技能与转写基建的外迁收敛-2026-12-04)

## 1. 本地全绿上 CI 照挂的真实原因

写测试和脚本的人都在 macOS 上顺手了, 机器里常备 `~/tmp` 目录, 全局装着常用命令, 刚构建好的 `dist/` 产物也一直躺在磁盘上。2026-09-29 到 30 这两天, 本地 `bun run ci` 跑得一片绿, 一推到 GitHub Actions 却连环翻车:

- **本机常备状态遮住了环境前提**: 转写验收的 Node 目标按 `exports` 去找 API 包的 `dist/`, 当时 `conformance` 任务没有先跑 `build`, 57 条验收全数报 `ERR_MODULE_NOT_FOUND`; 更隐蔽的是 `~/tmp` 目录, 本地机器上一直都在, GitHub Actions 虚拟机刚拉起来的空家目录下根本没有 `~/tmp`, 6 处调用点直接调 `mkdtemp` 集体报 `ENOENT`。
- **命令清单各写各的**: 当时步骤表散落在 `package.json`、`scripts/ci.ts`、`lefthook.yml` 和工作流配置里, yaml 里写死的路径多带了一层包目录, 推上去才报错找不到模块。
- **跨系统底层契约完全不同**: 推到 `windows-latest` 和 `ubuntu-latest` 后, 各种操作系统细节轮流现形, 比如 Windows `cmd.exe` 把命令里的双引号吞掉、直接 `spawn('npm')` 因 `.cmd` 包装找不到文件, 以及 macOS 虚拟机空家目录下调系统 `make` 拖死超时。
- **仓库外状态不会进代码差异**: 2026-09-30 仓库改名为 `iyowei/clis`, 代码和文档里的引用全跟着提交改完了, 但 npm 官方源登记的可信发布配置还指着旧仓库名, 每次发布都报出一个误导性的 `ENONPMTOKEN`。

这几次事故逼出了一条简单的工程铁律: 本地跑全绿只是在同一台 macOS 上对着同一堆既有缓存自嗨, 不能靠人脑记规矩防重演。凡是能被脚本静态扫描或环境隔离抓出来的坑, 一律写死进本地物理闸门; 本地硬件和内核无论如何模拟不出来的差异, 推送前直接通过 SSH 扔到真实 Windows 和 Linux 宿主机跑一遍。

## 2. 把 GitHub Actions 踩坑压成 19 条静态红线

很多跨平台问题其实不需要等到上虚拟机才能发现, 它们在源码里就长着固定的危险写法。`scripts/lint-cross-platform.ts` (协同 `scripts/lib/lint-cross-platform-hooks.ts`、`scripts/lib/lint-cross-platform-mask.ts` 与 `scripts/lib/lint-cross-platform-scan.ts`) 作为 `lint:platform` 并行只读闸门挂在 `scripts/ci.ts` 里, 每次本地预演和 `pre-push` 都会把全仓脚本、源码与测试扫一遍, 专门把在 GitHub Actions 与远端真机上摔过的 19 类坑钉死在本地。

其中有三类坑哪怕老手也很容易大意踩中:

- **Windows 的引号吞字 (`win32-cmd-verbatim`)**: 调 Windows 的 `cmd.exe` 或 `ComSpec` 时顺手传入 `['/c', ...]` 却漏掉 `windowsVerbatimArguments: true`, Node 默认转义会把命令里的双引号改写成 `\"`, 命令不会立刻崩, 而是带着错乱的参数静默跑偏, 必须统一改用 ``['/d', '/s', '/c', `"${cmd}"`]`` 并打开原样传参开关。
- **macOS 代理扫描超时 (`darwin-usr-bin-make`)**: 测试里想跑一下 `make`, 随手写个 `make` 或 `/usr/bin/make`, 本地机器因为早就装好命令行工具、路径也在缓存里, 毫秒级就过了; 到了 macOS 隔离 `HOME` 的冷启动虚拟机上, `/usr/bin/make` 其实是交给 `xcrun` (macOS 定位 Xcode 命令行工具的代理跳板程序) 分发的空壳, 冷启动下会满系统扫描工具链导致直接卡超时, 必须改调 `/Library/Developer/CommandLineTools/usr/bin/make` 或走依赖注入桩。
- **Windows 命令行字符天花板 (`python-inline-arg`)**: Windows 底层创建进程的原生接口 `CreateProcessW` 整条命令行上限只有 32,767 个字符。测试要是用模板往 `python -c` 里塞大段内联代码, 在 POSIX 上跑得好好的, 到 Windows 一旦撑破上限就会以 `status: null` 静默崩溃, 所以超过 120 字符的内联字面量以外的动态参数一律禁传, 改写进临时文件或走标准输入。

除了这三条最反直觉的写法, 完整 19 条红线覆盖了从环境变量回退、路径切分、`shim` (包管理器生成的命令包装入口, 在 POSIX 下是软链或脚本, Windows 下则是 `.cmd` 与 `.ps1` 包装文件)、Windows 裸名 `cwd` 劫持、PowerShell `-Command` 传参陷阱、macOS 伪终端回显、Windows 只读句柄 `fsync`、原生编解码/子进程超时余量到跨测试文件直接 `import` 防止 Bun 重复注册用例的全链路拦截,

| 规则号                        | 拦截对象                                                                                                                                                       | 真实踩坑诱因                                                                                       |
| ----------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| `win32-cmd-verbatim`          | `cmd.exe` / `ComSpec` 传裸 `['/c', ...]`                                                                                                                       | 双引号被转义成 `\"` 导致参数静默失效                                                               |
| `env-empty-fallback`          | 直接用 `??` 回退 `HOME` 或 `ComSpec`                                                                                                                           | 空串 `""` 截断回退, 且 Windows 环境块大小写 `COMSPEC` 混用                                         |
| `posix-on-runtime-home`       | 对运行期家目录调 `path.posix` 或测试未经归一直接匹配 `${dir}/`                                                                                                 | Windows 反斜杠路径切不开或跨盘符比较失配, 须按 `sep` / `[\\/]+` 处理                               |
| `isolated-home-win32`         | 子进程测试只覆写 `HOME` 未覆写 `USERPROFILE`                                                                                                                   | Windows 下子进程绕过 `HOME` 穿透回真实用户目录                                                     |
| `win32-bare-cmd-shim`         | 直接 `spawn` 裸 `npm` / `npx` / `pnpm` / `yarn`                                                                                                                | Windows 上它们都是 `.cmd` 包装脚本, 不经解析直接报 `ENOENT`                                        |
| `darwin-usr-bin-make`         | 测试直调 `make` 或 `/usr/bin/make`                                                                                                                             | 隔离 `HOME` 下触发 `xcrun` 代理冷启动扫路径超时                                                    |
| `python-inline-arg`           | 测试向 `python -c` 传变量或大段内联脚本                                                                                                                        | 撞穿 Windows `CreateProcessW` 32,767 字符上限静默挂死                                              |
| `win32-fileurltopath-host`    | 跨平台分支调 `fileURLToPath` 未传 `{ windows }`                                                                                                                | 测试结果偷偷绑死在宿主机 `process.platform` 上                                                     |
| `pty-wizard-unisolated-probe` | 伪终端 `init` 测试未隔离 `PATH`                                                                                                                                | 跑出虚拟机自带网卡的实时 ARP 邻居表, 导致本地与 CI 漂移                                            |
| `macos-pty-eof-echo`          | 伪终端 EOF / `Ctrl+C` 测试未剥 `^D\b\b` 直接匹配换行呼吸 regex                                                                                                 | `macos-26` BSD `script(1)` 关管瞬间在空行间打印 `^D\b\b` 击穿正则                                  |
| `win32-fsync-readonly-fd`     | 对 `openSync(..., "r")` 只读句柄调用 `fsyncSync`                                                                                                               | Win32 `FlushFileBuffers` 要求写权限, 只读句柄必抛 `EPERM`                                          |
| `test-hook-timeout`           | 含重夹具测试的清理钩子未设扩展超时                                                                                                                             | 并发下文件清理撞穿 Bun 默认 5s 钩子超时限制                                                        |
| `test-subprocess-timeout`     | 外部子进程、`makeTempRepo`、原生重型编解码 (`sharp`/`@napi-rs/image` 等)、多子进程 (含同文件辅助函数传递调用与循环内拉起)、内外超时失配与真机 COM 测试超时不足 | 冷启动 VM、ARM 并发、原生图像编解码与真机 PowerShell COM 轻易撞穿 Bun 默认 5s/30s 超时触发偶发红灯 |
| `win32-bare-exec-cwd`         | 生产源码裸名调用 `reg.exe` / `powershell.exe` / `git` 等系统命令                                                                                               | Windows `CreateProcessW` 优先检索当前工作目录 `cwd`, 引发二进制劫持                                |
| `pwsh-command-args`           | PowerShell `-Command` 脚本混用 `$args[...]` 传后续参数                                                                                                         | PowerShell `-Command` 将后续参数按空格拼入脚本而非绑定 `$args`, 必报语法错                         |
| `no-cross-test-import`        | 测试文件直接 `import` 另一个 `*.test.*` 文件                                                                                                                   | Bun 测试运行器会在导入方重复注册被导入文件的全部 `test()`, 引发并发串扰与重复执行                  |
| `test-runtime-fixed-pid`      | 测试向 `--runtime-pid` 传固定小整数                                                                                                                            | macOS/CI runner 上该 PID 真实存在时探测会挂满 5s 采样窗口触发超时                                  |
| `test-sh-naked-shift`         | 测试夹具中的 `#!/bin/sh` 脚本裸用 `shift` 且无 `$#`/`$1` 条件守卫                                                                                              | Linux `dash` 在 `$#=0` 时 `shift` 退出码 2, 击穿假 `redis-cli` 等夹具脚本                          |
| `test-temp-path-posix-style`  | 对 `mkdtemp` 真实临时目录调用 `removeTargets`/`validateTargets` 时硬编码 `POSIX_STYLE`                                                                         | Windows 路径分隔符不同, 嵌套根删除/校验断言在真机失败, 须用 `nativeStyle()`                        |

确实有些跨平台语义暂时没法靠文本规则静态拦住, 比如单测构建固定路径样例时必须显式传递 `POSIX_STYLE` / `WIN32_STYLE` 并让 `platform` 参数贯穿内部逻辑, Windows 下对比 `LCOV` (行覆盖率标准报告格式, 源码行以 `SF:` 开头) 路径前缀要忽略盘符大小写, 以及把 `AppleSMC` 与 `LaunchDaemon` 一类系统专属接口解耦成可注入参数等, 这些都收口在 [AGENTS.md](../../AGENTS.md) 的防线清单里作为编码纪律人工守住。

## 3. 锁文件对齐与 OIDC 发布凭据前置拦截

跨平台失配之外, 依赖锁文件和发布认证是另外两块极易造成「本地没事、线上爆掉」的盲区, 现在分别由 `scripts/lint-lockfile.ts` 和 `scripts/npm-trust-guard.ts` 把守。

GitHub Actions 上每个任务装依赖都强制带 `--frozen-lockfile`。以前改了某个子包的 `package.json` 依赖或版本号, 或者刚拉回 `@semantic-release/git` 推上主分支的升版提交却忘了补跑 `bun install`, 本地开发环境还能凑合跑绿, 一推上去立刻被锁文件冻结卡死。`scripts/lint-lockfile.ts` 在 5ms 内纯离线读取根 `bun.lock` 与全部工作区 `package.json`, 逐包比对 `name`、`version`、`bin` 以及四组依赖字典, 漏登记或版本漂移当场拦下来。同一份脚本还顺带盯着发布期的 npm 隔离配置, 检查根 `.npmrc` 与 [.github/workflows/release.yml](../../.github/workflows/release.yml) 是否同时锁死了 `package-lock=false` 与 `workspaces-update=false`。npm v11 默认开启 `workspaces-update=true`, 发布期间在子包里跑 `npm version` 会顺手吐出 `package-lock.json` 弄脏干净工作树, 甚至触发 Arborist 去远端拉兄弟包精确版本引爆 `ETARGET`。

发布凭据的问题更绕。本仓不往 GitHub Secrets 里放长期有效的 `NPM_TOKEN`, 而是走 npm 的 **Trusted Publisher** (可信发布方机制) 搭配 **OIDC** (OpenID Connect 开放身份协议): 每次发布由 GitHub Actions 向 npm 申请一张只管当次发布的短期凭证, npm 那边会逐字核对 `repository`、工作流文件名 `release.yml` 和部署环境名 `release`。仓库改名或改配置名都不会自动同步 npm 后台的登记表, 且旧登记不能就地修改。2026-09-30 改名踩坑后, 我们把 [npm-trust-guard.ts](../../scripts/npm-trust-guard.ts) 拆成了线上预检与本地修复两条路,

- **CI 预检 (`verify-oidc`)**: 放在 `release.yml` 的 `release` job 批准之后、发布之前, 由 `bun run ci -- --only npm-trust` 触发。脚本拿 GitHub OIDC 令牌对仓内每个非 `private` 包试换一次短期凭证 (换完当场丢弃, 不打印不落盘), 失配就立刻点名是哪个包没对上, 不让 `semantic-release` 报出误导人的 `ENONPMTOKEN`。这个步骤必须和发版同在带 `environment: release` 声明的 job 里, 2026-10-01 实测放进没有环境声明的 `verify` job 会被 npm 返回误导性的 404。
- **本地对账与修复 (`check` / `fix`)**: 跑 `bun scripts/npm-trust-guard.ts check` 只读核对, 发现漂移就跑 `bun scripts/npm-trust-guard.ts fix`。因为 npm 查询和修补可信发布方强制要求双 TTY 交互来完成浏览器网页二次认证, 脚本通过伪终端包装执行 `npm trust list`, 校验旧登记 ID 白名单后 `revoke` 并以最小权限 `--allow-publish` 重建, 再重读复查直到完全一致。

## 4. 单源步骤清单与三路 CI 分工

防线一多, 最怕规则清单在本地脚本、Git 钩子和 CI 配置之间来回分叉。现在全仓只留 [scripts/ci.ts](../../scripts/ci.ts) 一份步骤表作为单一事实来源, 手动 `bun run ci`、`.git/hooks/pre-push`、[.github/workflows/ci.yml](../../.github/workflows/ci.yml) 的三个任务以及 [.github/workflows/release.yml](../../.github/workflows/release.yml) 全部经由 `scripts/ci.ts` 调度, 不再往 yaml 文件里硬编码第二份命令。

执行引擎本身也做了动静分离: `build`、`typecheck`、`test`、`smoke:install` 等带写盘或强依赖的步骤严格串行; 碰到连续声明了 `parallel: true` 的 11 项只读闸门 (`lint`、`format-check`、`lint:refs`、`lint:examples`、`lint:deps`、`lint:cli`、`lint:tools`、`lint:c`、`lint:backups`、`lint:platform`、`lint:lockfile`, 其中 `lint:tools` 与 `lint:c` 带 `whenExists` 守卫以兼容脚手架生成物), `runSteps` 会自动整批并发跑完, 再按原声明顺序回放输出并在首个失败处截断退出。

到了 GitHub Actions 上, 三个并行检查任务各有各的物理职责, 并不盲目在三套系统上重跑所有相同任务,

- **`verify` (`ubuntu-latest`, `--verify`)**: Linux 权威全量底座。顺序跑通 `build`、`typecheck`、`test`、`smoke:install` (跨 `npm install -g` 与 `bun add` 的真实 `.tgz` 装包冒烟: 平台匹配的包在故意放置损坏 `bunfig.toml` 与恶意 `preload` 劫持文件的临时工作目录里分别用 Bun+Node 和剥离 `bun` 后的纯 Node 实测 `--version` 与 `--help`; 声明了 `os` 且不匹配当前平台的包如 `@iyowei/fan-cli` 则反向验证 `npm` 返回 `EBADPLATFORM` 拒装, 见 [ADR 0032](../adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md)) 和 11 项并行只读闸门。
- **`verify-windows` (`windows-latest`, `--verify-windows`)**: 专盯 Windows 路径分隔符、`.cmd`/`.ps1` `shim` 与文件系统句柄锁。上机先给工作区、临时目录和 `.bun` 缓存加上 Windows Defender 排除路径防止实时扫盘拖慢, 再用 `turbo run test --concurrency=2` 限并发配合 `CI_SKIP_PACK_TEST=1` 跳过已在 Linux 校验过的包内重复 `npm pack` 消耗, 最后串行跑 `test:scripts` 与完整跨包管理器 `smoke:install` (含 `fan-cli` `EBADPLATFORM` 拒装验证)。
- **`verify-macos` (`macos-latest`, `--verify-macos`)**: 专测苹果平台特有机理、原生 C11 辅助程序构建与三端统一装包冒烟, 跑通 `build`、`test`、`smoke:install` 与 `lint:c`。

`release.yml` 的 `checks` 直接通过 `workflow_call` 复用整套 `ci.yml`, 这样推送 `main` 时既不触发重复双跑, 又把 Windows 与 macOS 的真实装包验证纳入发版前置硬门; 同时把 `concurrency` 锁在 `release` 任务层级而非工作流顶层, 防止前一个待人工批准的发布单把后续推送的三平台检查堵死在排队里。

## 5. 隔离 HOME 与宿主机探测诱饵

既然 2026-09-30 已经证明「本地常备环境会掩盖真实缺陷」, 那么本地跑测试时就得主动把自己装进跟 CI 一样一无所有的沙箱。在 `scripts/ci.ts` 里, `test`、`test:windows`、`test:scripts` 与 `lint:cli` 全部启用了 `isolatedHome: true`, 启动前由 [scripts/lib/tmp-root.ts](../../scripts/lib/tmp-root.ts) 的 `makeTmpRoot` 与 [scripts/lib/ci-env.ts](../../scripts/lib/ci-env.ts) 的环境组装器搭出一座干净却暗藏陷阱的隔离家目录:

1. **先建父目录防 `ENOENT`**: 过去测试假设 `~/tmp` 永远存在, 一上空虚拟机就崩。现在所有临时根目录统一归口 `makeTmpRoot`, 在 `~/tmp` 缺失时先 `mkdirSync(..., { recursive: true })` 补建再建独占沙箱目录。
2. **全套平台目录与大小写无关覆写**: `prepareIsolatedHome` 预建 `.config/turborepo`、`.config/vercel`、`AppData/Roaming` 和 `AppData/Local`, `buildStepEnv` 随后通过 `setEnvCaseInsensitive` 清理掉 Windows 环境块中可能重复的大小写环境变量键, 同步覆写 `HOME`、`USERPROFILE`、`XDG_CONFIG_HOME`、`APPDATA`、`LOCALAPPDATA`、`TURBO_CONFIG_DIR_PATH` 与 `VERCEL_CONFIG_DIR_PATH`。
3. **置顶真实 `node` 路径保住 `PATH`**: 切空 `HOME` 之后, 如果开发机用 `nvm` / `fnm` / `volta` 一类版本管理器的 `shim`, 子进程切去空家目录就会丢失版本号配置直接报错。`resolveHostNodeBinDir` 在切换环境前先把真实 `node` 可执行文件所在目录解析出来置顶到 `PATH`, 避开空家目录让版本管理器失灵。
4. **POSIX 宿主机探测诱饵桩**: 非 Windows 环境下, `prepareIsolatedHome` 会在隔离家目录的 `.ci-host-trap-bin` 下写入假的 `arp` 和 `ip` 脚本并置顶到 `PATH`。要是哪个交互向导端到端测试忘了自己隔绝 `PATH` 就调起外部网络探测, 诱饵脚本立刻回传虚拟网关条目 (`192.0.2.254` / `02:00:00:00:00:fe`), 把原本会溜去云端虚拟机才偶发翻车的宿主网络依赖当场在本地炸出来。

子进程退场后, `removeIsolatedHome` 统一带着 `maxRetries: 5, retryDelay: 100` 清理沙箱目录, 专门吃掉 Windows 进程退出瞬间偶发的文件句柄占用延迟。

## 6. 为什么还要远端真机预演

静态扫描和隔离沙箱已经挡掉了九成常见错, 可本地这台 macOS 终究骗不了内核差异: 比如 `cmd.exe` 的实际边界、Windows Defender 实时扫盘引起的锁竞争、真机 `npm install -g` 落盘的 `.cmd` 垫片, 以及 Linux XDG 回收站跨文件系统表现, 单机上怎么测都只是逻辑自证。若每改一次跨平台代码都要 `git push` 拿 GitHub Actions 当试错机, 来回一趟几分钟, 提交历史还会被修修补补的试错提交塞满。

[scripts/ci-remote.ts](../../scripts/ci-remote.ts) (`bun run ci:remote`) 把这步真机验证提前到了推送之前。`scripts/ci-remote.ts` 跟纯函数核心 [scripts/lib/ci-remote-core.ts](../../scripts/lib/ci-remote-core.ts) 及远端路径安全守卫 [scripts/lib/ci-remote-safety.ts](../../scripts/lib/ci-remote-safety.ts) 配合工作:

- **不写死任何私人节点**: 主机别名全靠 `--host <ssh-host>` 或环境变量 `REMOTE_CI_HOSTS` 注入, 仓库源码零泄漏个人基础设施信息。
- **探测先行, 缺环境立刻停**: 连上远端第一件事是探测 OS 类型、家目录、`bun`、`node`、`git` 与 `tar` 版本。一旦远端 `node` 低于根 `package.json` 要求的 `engines.node` 或缺工具链, 立刻报错退 1 绝不假绿; 只想验机器连通性与执行计划可以加 `--dry-run`。
- **增量传输与干净视图重建**: 通过 `git ls-files -co --exclude-standard -z` 采出已跟踪与未忽略的新文件 (排除 `.DS_Store` 和已删项, 天然绕过 `node_modules`、`dist`、`.turbo`、`target` 与 `assets`), 打成 `.tar.gz` 流式解包到远端 `<HOME>/.cache/remote-ci/<repoName>`。预备目录时刻意保留远端 `node_modules`、`.turbo` 与 Rust `target` 缓存只清旧代码 (需要等价冷启动可加 `--clean`), 启动前自动把 `.cargo/bin` 与 `perl` 所在路径注入非登录 SSH 会话 `PATH`, 接着原地 `git init` 并做一次单提交把工作树变成干净态, 避免校验干净工作树的 `verify:release` 类用例因快照传输而报错, 再按需跑 `bun install --frozen-lockfile` 与对应系统分组 (`auto` 模式下 Windows 跑 `--verify-windows`、Linux 跑 `--verify`、macOS 跑 `--verify-macos`)。实机预演已提前拦截多起仅真机才暴露的底层缺口 (如远端 Windows 主机缺 `nasm`/`perl` 与非登录 shell 找不到 `.cargo/bin`、远端 Linux ARM64 缺 `libegl-dev` 导致 `khronos-egl` 编不过), 均在推送前沉淀回 `.github/workflows/ci.yml` 与 `ci-remote-core.ts`。
- **免疫 Windows `cmd.exe` 转义**: 连向 Windows 宿主机时, 所有探测、清目录和拉起 `ci.ts` 的 PowerShell 脚本全部经过 `encodePowerShellCommand` 编成 UTF-16LE Base64 再交给 `pwsh -NoProfile -NonInteractive -EncodedCommand` 执行, 默认缓存路径也主动转成正斜杠以兼容 Windows 自带 `bsdtar`, 彻底绕开 SSH 默认 shell 对引号和反斜杠的二次绞杀。

## 7. 通用研发技能与转写基建的外迁收敛 (2026-12-04)

早先本仓曾内置 `.agents/skills/` (含 `determinism-audit`、`extract-shared-package`、`harden-loop`、`perf-loop`) 与跨语言转写 `conformance` 套件。2026-12-04 起上述跨项目通用工程资产已统一迁出至外部 `dotAI` 单源资产仓 (`code-transcribe` 及四项治理技能), 本仓仅保留面向业务产品交付的 `verify` / `verify-windows` / `verify-macos` 三路跨平台门禁与远端预演, 显著降低日常 CI 与维护成本。

能靠静态扫描抓出来的写进红线, 能靠隔离 `HOME` 暴露的放进本地预演, 只有真机才跑得出的内核与包管理器行为推送前交给 `ci:remote` 去跑一趟。少一道靠人脑记忆, 本地全绿就多一分跟线上对齐的把握。

---

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者与 AI Agent
> 前置: [开发指南](../development.md)、[npm 发布与新包首发操作指南](../releasing.md)、[包分类与发布协议](package-classification.md)、[模板快照机制](scaffold-template-snapshot.md)

## 修订记录

| 日期       | 修订                                                                                                                                                                                                                                                                                                                                                               |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 2026-12-03 | 初稿: 整理 11 条跨平台静态红线、锁文件与 OIDC 预检、单源 `scripts/ci.ts` 四路分工、隔离 `HOME` 诱饵、`ci:remote` 真机预演与 `.agents/skills/` 隔离边界                                                                                                                                                                                                             |
| 2026-12-03 | 沉淀实机与 GitHub Actions 新暴露防线: 扩充第 12 条 `macos-pty-eof-echo`, 收紧多子进程/真机 PowerShell 回收站超时及测试路径分隔符检查                                                                                                                                                                                                                               |
| 2026-12-04 | 同步第 13 条 `win32-fsync-readonly-fd` 红线、11 项并行只读闸门 (`lint:tools`/`lint:c`)、三路 CI 分工 (`verify-macos` 含 `lint:c`)、`smoke:install` `EBADPLATFORM` 校验与第 7 节目录锚点                                                                                                                                                                            |
| 2026-12-07 | 补强 `test-subprocess-timeout` 静态扫描 (`lint-cross-platform-mask.ts` / `lint-cross-platform-scan.ts`): 文件级 UTF-16 词法屏蔽 (兼容 emoji、多行/嵌套模板 `${...}` 与正则/注释)、同文件泛型/箭头辅助函数 4 跳权重与循环/内层超时传递、嵌套 `test.skipIf(...)` 与 Bun 选项对象超时解析, 并在 `create-clis` `tier.e2e.test.ts` 中对两档生成模板实跑 `lint:platform` |
| 2026-12-19 | 扩充第 16 条红线 `no-cross-test-import` 与原生编解码超时扫描; 同步 `ci:remote` Rust `target/` 缓存保留、`.cargo/bin`/`perl` 非登录 shell `PATH` 注入及远端 Windows (`nasm`/`perl`) 与 Linux (`libegl-dev`) 真机预演沉淀                                                                                                                                            |
| 2026-12-20 | 扩充第 17~19 条红线 `test-runtime-fixed-pid` / `test-sh-naked-shift` / `test-temp-path-posix-style`, 新增 `bun run preflight:release` 本地发布预检脚本与 `rim-cli` 真实 `npm pack` 白名单对齐测试                                                                                                                                                                  |
