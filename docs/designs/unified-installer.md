# 跨平台统一安装器: 没装运行时也能安全装起全部工具

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者、贡献者与 AI Agent
> 适用范围: macOS、Linux 与 Windows 下的无前置一键安装、共享隔离运行时、启动垫片与卸载回收
> 前置: [双运行时策略 (ADR 0006)](../adrs/0006-dual-runtime-bun-first.md) 与 [npm 分发形态 (ADR 0009)](../adrs/0009-npm-distribution-form.md)

## 目录

- [1. 包管理器之外为什么还要留一条零前置入口](#1-包管理器之外为什么还要留一条零前置入口)
- [2. 怎么让各工具共享核心逻辑又不互相抢配置](#2-怎么让各工具共享核心逻辑又不互相抢配置)
- [3. 机器上没装运行时怎么安全补齐](#3-机器上没装运行时怎么安全补齐)
- [4. 从注册表拉下来的包怎么防篡改和炸弹](#4-从注册表拉下来的包怎么防篡改和炸弹)
- [5. 装进磁盘后怎么抗工作目录劫持](#5-装进磁盘后怎么抗工作目录劫持)
- [6. 装完之后怎么体面地升级和卸载](#6-装完之后怎么体面地升级和卸载)

## 1. 包管理器之外为什么还要留一条零前置入口

仓库里的 CLI 工具都已经按照 [ADR 0009](../adrs/0009-npm-distribution-form.md) 打成单文件 JS 并发布到 npm, 也按照 [ADR 0006](../adrs/0006-dual-runtime-bun-first.md) 承诺了只要装了 Bun 或 Node.js (`>= 22.18.0`) 就能直接跑。可在真实场景里, 这两步前置条件经常一个都没有: 刚租下来的 Linux 容器里只有 `curl`, 干净的 Windows 桌面根本没装前端工具链, 刚重装完的 macOS 里甚至连包管理器都还没配。让人为了跑一个几百 KB 的工作区清理器先去装整套 Node.js 运行时, 这门槛实在太别扭了。

至于把每个工具都用 `bun build --compile` 编成几十 MB 的独立可执行文件, 我在 [ADR 0009](../adrs/0009-npm-distribution-form.md) 里就已经否掉过: 每多一个 CLI 工具就在硬盘上复制一份几十 MB 的运行时体积, 还得为 macOS / Linux / Windows 各维护一套编译矩阵。而 macOS 与 Linux 下的原生包管理通道由 [Homebrew Tap 分发管线](homebrew-tap-pipeline.md) 承接, Windows 根本用不上 Homebrew。

所以我留了这条统一的一键安装通道 (POSIX `sh` 版见 [install.sh](../../install.sh), Windows PowerShell 版见 [install.ps1](../../install.ps1); 整体取舍记录在 [ADR 0029](../adrs/0029-unified-installer-and-homebrew-distribution.md))。它的思路很干脆: 机器上已经有可用的 `bun` 或合格版本的 `node` 时, 脚本直接复用, 一个多余字节都不下; 只有两边都缺席时, 才按需拉一份官方 Bun 放进私有隔离区。这份私有 Bun 不是给系统装全局命令行用的, 也不是每个工具各囤一份副本, 而是像几台小家电共用插线板上的同一个专用变压器: 只负责给脚本装进来的几个工具供电, 绝不伸手去动屋里的总电闸 (`PATH`)。缺了这层隔离, 空白机器根本跑不起单文件 JS; 要是图省事直接写进系统全局 `PATH`, 又会把用户以后自己装的开发环境搅乱。

## 2. 怎么让各工具共享核心逻辑又不互相抢配置

早期最直观的做法是给五个 CLI 各自写一套完整安装脚本, 但很快就会出事: 光是安全的压缩包解包、SHA-256 (一种密码学哈希校验算法, 用来确认下载文件和官方发布一模一样) 摘要比对、Windows `.cmd` 转义和卸载回收加起来就超过一千行, 分成五份十个文件维护, 只要漏改一处安全补丁就是四倍的漏洞窗口。

### 根脚本收口与薄包装分流

我把全部安装、校验、解包和卸载逻辑收死在仓库根目录的 [install.sh](../../install.sh) 与 [install.ps1](../../install.ps1), 各产品包目录只保留由 [scripts/sync-tools.ts](../../scripts/sync-tools.ts) 从 [tools.manifest.json](../../tools.manifest.json) 单源生成的薄包装入口 (详见 [工具清单与启动器单源流水线](tool-registry-and-launcher-pipeline.md)): 跨平台工具的薄包装脚本 (`install.sh` 约 227 行含逐跳防降级逻辑, `install.ps1` 约 137 行) 只负责把自己的工具名钉死、拒绝跨工具参数并把命令行转发给根脚本; 仅支持 macOS 的 `fan` 在 Windows 侧 ([packages/fan-cli/install.ps1](../../packages/fan-cli/install.ps1)) 则直接收成 9 行零外网拒装脚本, 不发起任何下载请求即可明确报错退出。仓库里当前七个带 `bin` 的 CLI 工具覆盖如下 (注: `doze` 当前暂标 `private: true` 待首发, 首发前可通过 `--from-tarball` / `-FromTarball` 本地 `.tgz`/直链或 `--registry` / `-Registry` 私有源安装):

| 工具名        | npm 包名            | 环境变量前缀  | 运行系统 | POSIX / Windows 薄包装                                                                                      |
| ------------- | ------------------- | ------------- | -------- | ----------------------------------------------------------------------------------------------------------- |
| `codd`        | `@iyowei/codd-cli`  | `CODD`        | 全平台   | [install.sh](../../packages/codd-cli/install.sh) / [install.ps1](../../packages/codd-cli/install.ps1)       |
| `create-clis` | `create-clis`       | `CREATE_CLIS` | 全平台   | [install.sh](../../packages/create-clis/install.sh) / [install.ps1](../../packages/create-clis/install.ps1) |
| `sweep`       | `@iyowei/sweep-cli` | `SWEEP`       | 全平台   | [install.sh](../../packages/sweep-cli/install.sh) / [install.ps1](../../packages/sweep-cli/install.ps1)     |
| `fan`         | `@iyowei/fan-cli`   | `FAN`         | 仅 macOS | [install.sh](../../packages/fan-cli/install.sh) / [install.ps1](../../packages/fan-cli/install.ps1)         |
| `wake`        | `@iyowei/wake-cli`  | `WAKE`        | 全平台   | [install.sh](../../packages/wake-cli/install.sh) / [install.ps1](../../packages/wake-cli/install.ps1)       |
| `rim`         | `@iyowei/rim-cli`   | `RIM`         | 全平台   | [install.sh](../../packages/rim-cli/install.sh) / [install.ps1](../../packages/rim-cli/install.ps1)         |
| `doze`        | `@iyowei/doze-cli`  | `DOZE`        | 全平台   | [install.sh](../../packages/doze-cli/install.sh) / [install.ps1](../../packages/doze-cli/install.ps1)       |

别看包装脚本结构轻薄, 里面藏着几道防走偏的细节。包装脚本只认自己专属的 `<TOOL>_INSTALLER_URL` (例如 `FAN_INSTALLER_URL`), 不读取公共的 `CLIS_INSTALLER_URL`, 避免某个工具自定义镜像把整台机器上其他脚本的下载地址也带偏; 如果没有传自定义地址且脚本就在本地仓库检出目录里 (`../../install.sh` 或 `../../install.ps1` 存在), 包装脚本会跳过网络下载直接调用本地根脚本并带上 `CLIS_INVOKED_BY_WRAPPER=1`, 这样本地调试和 E2E (端到端) 测试不用先推上 GitHub 就能跑通真实链路。需要从远端拉取数据时, 根脚本 [install.sh](../../install.sh) 与各包 POSIX 包装脚本对 `https://` 地址都会强锁 `curl --proto '=https' --proto-redir '=https'` (`wget` 回退路径统一关闭自动重定向 `--max-redirect=0` 并逐跳核验 `Location`) 阻断降级跳回明文 `http://` 或跨协议跳转, 显式传入的 `http://` 本地测试源仅允许 `http`/`https` 协议, Windows 侧则提前打开 TLS 1.2 并逐跳拦降级; 下载完成后还会先验第一行是不是 `#!/bin/sh` 或脚本正文含不含 `Invoke-ClisInstall`, 防止网络门户劫持返回一个 HTML 错误页也被当成脚本喂给解释器执行。

另外, 这些安装脚本和各包包装脚本只服务 `iyowei/clis` 自己的已发布包名与仓库坐标, 并没有放进 [模板快照机制](scaffold-template-snapshot.md) 的纯白名单里 (`create-clis` 生成新仓库时不会带出这批特定产品的脚本)。

### 交互分流、参数校验与无 Python 依赖的 `fan`

直接执行根脚本而不指定工具名时, 安装器会先看当前环境: 只要不在 `CI`、没有设 `CLIS_NON_INTERACTIVE` 也没传 `-y` / `--yes` / `-Yes`, 就通过终端或 `/dev/tty` 弹出 `1-7` 数字菜单 (随 `tools.manifest.json` 长度动态生成) 让用户选一个工具; 在管道或非交互环境下如果没给工具名, 脚本直接报错退出, 并给出可直接复制执行的 `--tool` / `CLIS_TOOL` 示例。

平台检查会在下载任何东西之前立刻短路。如果有人在 Windows 的 Git Bash / MSYS / CYGWIN 里误跑了 `install.sh`, 脚本会直接提示改用 PowerShell 的 `install.ps1`, 不在半兼容环境里凑合往下走。如果目标工具是 `fan` (`ONLY_OS="darwin"`) 而当前系统不是 macOS, 无论 POSIX 还是 Windows 安装器都会直接拒绝并说明需要访问 macOS 的 AppleSMC (Mac 硬件传感器与风扇控制内核接口)。

> 按照 [ADR 0026](../../packages/fan/docs/adrs/0026-native-macos-c-helper.md) 的原生 Mach-O 助手方案, `fan` 已经用随包携带的 ~285 KiB (`292,048` 字节) 纯 C11 双架构二进制 `fan-helper` 彻底取代了 `/usr/bin/python3`。因此修正后的 `install.sh` 已移除早期过时的 Python 3 与 Xcode Command Line Tools (CLT) 安装提示: 一台刚拆封的全新 Mac 装完 `fan` 即可读取风扇转速, 不需要额外装几百 MB 的开发工具链。

当命令行参数、工具专属环境变量与集合共享环境变量同时存在时, 安装器严格按「命令行显式旗标 > 工具专属 `<TOOL>_*` > 集合共享 `CLIS_*`」读取 (软件源地址额外兼容标准 `NPM_CONFIG_REGISTRY`), 具体覆盖范围包括:

- **下载地址与软件源**: `--installer-url` / `<TOOL>_INSTALLER_URL`、`--bun-url` / `<TOOL>_BUN_URL`、`<TOOL>_BUN_VERSION`、`--registry` / `<TOOL>_REGISTRY` (默认官方源 `https://registry.npmjs.org`);
- **版本与离线包**: `--version` / `<TOOL>_VERSION` (默认 `latest`, 只允许 `[A-Za-z0-9._+-]+`) 与 `--from-tarball` (支持本地 `.tgz` 或直链, 与 `--version` 互斥; 搭配 `--tarball-sha256 <hex>` / `-TarballSha256 <hex>` 可强制校验外层 `.tgz` 的 64 位小写 SHA-256 摘要, 缺省时发出仅校验包内 `dist/manifest.json` 的警告, 且用非回环明文 `http://` 直链时会额外提示无传输加密);
- **目录与界面语言**: `<TOOL>_INSTALL_HOME` (PowerShell 另支持 `-DataDir`)、`<TOOL>_BIN_DIR` (PowerShell 另支持 `-BinDir`)、`--no-path` / `<TOOL>_NO_MODIFY_PATH`、`-Lang` / `--lang <zh|en>` (缺省读取 `CLIS_LANG`、`LC_ALL` 与 `LANG`)。

仓库里的所有安装脚本都刻意保持镜像中立, 不在代码里写死第三方代理或镜像域名 (`gh-proxy.com`、`get.2sb.org`、`registry.npmmirror.com` 均被 [scripts/install.test.ts](../../scripts/install.test.ts) 的静态用例明确禁止), 需要走内网私服或区域镜像时统一通过 `--registry` / `--bun-url` / `--installer-url` 显式传入。同时 `--registry` 地址禁止携带 `@`、`?` 或 `#`, 防止凭据或查询参数顺着 URL 拼接进日志和子进程。

## 3. 机器上没装运行时怎么安全补齐

查找或补装 JS 运行时这件事, 最怕的就是「找错了地方」或者「下到了被篡改的二进制」。

### 严格的绝对路径探测

按照 [ADR 0007](../../packages/sweep/docs/adrs/0007-platform-portability.md) 定下的规矩, 安装器扫描 `PATH` 时会逐项剔除空串和相对路径 (例如 `.`), 只检查以 `/` (POSIX) 或盘符 / UNC 网络路径 (Windows) 开头的绝对目录。这不是多余的洁癖: Windows 的进程启动规则 (`CreateProcessW`) 默认把当前工作目录排在 `PATH` 前面。如果用户刚好在一个不可信的陌生目录里执行安装, 哪怕 `PATH` 里本来有合法的 `bun.exe`, 相对路径或隐式当前目录搜索也会让目录里藏着的同名恶意程序抢跑。

探测顺序非常固定: 先找系统 `PATH` 里能通过 `--version` 的 `bun`; 没有就找满足 `>= 22.18.0` 的系统 `node` (如果系统里有老版本比如 Node 18, 脚本会明确打印一句跳过提示而不是静默失效); 如果系统里两样都没有, 再去查私有目录 `<DATA_DIR>/runtime/bun` (Windows 为 `bun.exe`) 是否已经装好; 只有三者全落空, 才启动私有 Bun 下载。

### 跨架构与指令集探测的坑

拿不定该下哪份 Bun 压缩包时, 照着 `uname -m` 硬猜很容易翻车。最反直觉的坑出在 Apple Silicon 上: 有些用户在 M 系列 Mac 上开着 `x86_64` 转译终端跑脚本, `uname -m` 会一本正经地汇报 `x86_64`。所以 `install.sh` 在 Darwin `x86_64` 下会先查 `sysctl -n sysctl.proc_translated`: 只要返回 `1`, 就说明机器下面其实是 Apple Silicon, 直接改下原生 `bun-darwin-aarch64.zip`, 不去下转译版白白拖慢启动。

另外两处探测陷阱分别落在老硬件和精简 Linux 容器上: Bun 默认发行包依赖 AVX2 矢量指令集, 跑在没有 AVX2 的老旧处理器上会直接 `Illegal instruction` 崩掉, 所以三个平台分别通过 macOS `sysctl` (`hw.optional.avx2_0` / `AVX2`)、Linux `/proc/cpuinfo` 以及 Windows `kernel32.dll!IsProcessorFeaturePresent(40)` (`PF_AVX2_INSTRUCTIONS_AVAILABLE`) 探测, 不支持时自动切到对应的 `-baseline.zip`; 而在 Alpine 一类使用 musl libc 而非 glibc 的容器里, `install.sh` 会检查 `ldd --version` 与 `/lib/ld-musl-*`, 命中时自动拼上 `-musl` 后缀 (`bun-linux-aarch64-musl.zip` 等)。

下载源默认指向 GitHub Releases (`github.com/oven-sh/bun/releases/`), 如果传入了 `--bun-url`, 脚本会自动识别三种写法: 直接给 `.zip` 完整直链时就近推导同目录下的 `SHASUMS256.txt`; 给 Release 目录前缀时自动拼上探测到的 `<zip>` 文件名与 `SHASUMS256.txt`; 给带 `{file}` 占位符的 URL 模板时则同时替换压缩包名和校验清单名。

### 摘要校验、Zip-Slip 拦截与非侵入落盘

拿到压缩包之前, 脚本先拉回官方 `SHASUMS256.txt` 并精确解析目标压缩包对应的 64 位小写十六进制 SHA-256 摘要, 压缩包落地后先算实测摘要核对一致, 对不上直接中止。

解压环节最容易被忽略的是压缩包路径穿越 (即 `Zip-Slip`: 在归档条目里塞 `../../` 企图写穿目标目录) 和符号链接逃逸。POSIX 端按 `python3` (`zipfile` 模块) -> `unzip` -> `tar` 的优先级挑选工具, 解压前先逐条预检路径不允许 `/`、`..` 或符号链接/硬链接标志 (`0o120000` / `^l` / `^[lh]`), 解压后再用 `find $_dest -type l` 复查一遍有没有漏网软链; Windows 端用 `.NET` `ZipFile` 逐条拦截绝对路径、盘符前缀、`..`、Unix 符号链接扩展属性 (`0xA000`) 与路径前缀逃逸, 解包完还会再扫一遍 `FileAttributes::ReparsePoint` (Windows 下的重解析点与目录联接)。确认安全后才把 `bun` / `bun.exe` 原子移进 `<DATA_DIR>/runtime/`, 验证 `--version` 成功即收工, 自始至终不把 `runtime/` 塞进用户的全局 `PATH`。

## 4. 从注册表拉下来的包怎么防篡改和炸弹

运行时就位之后, 脚本才去拿 CLI 包本身。如果是通过 `--from-tarball` 安装并传入了 `--tarball-sha256` / `-TarballSha256`, 解包脚本会先对整份 `.tgz` 字节流做常量时间 SHA-256 比对 (`crypto.timingSafeEqual`), 失配直接退 `3` 中止; 正常在线安装时, 安装器先向 `<RAW_REGISTRY>/<encodedPkg>/<version>` 发送带 `Accept: application/vnd.npm.install-v1+json, application/json` 头的元数据请求, 拿到精确的 `dist.tarball` (npm 用来分发包内容的 `.tgz` 压缩包) 下载地址、版本与完整性校验信息。核验时优先使用 `dist.integrity` (即 SRI, Subresource Integrity 子资源完整性校验, 支持 `sha512` 与 `sha256` Base64 摘要), 缺少 `integrity` 时向后回退到 40 位十六进制 `dist.shasum` (SHA-1); 如果两条校验字段都被剥离, 直接拒收安装。

比对摘要时, 脚本统一调用已经过校验的 JS 运行时 (`ACTIVE_JS_RUNTIME`) 执行 `crypto.timingSafeEqual` 做常量时间比对。这么做一举两得: 既避免了在 POSIX shell 和 PowerShell 里写两套不统一的 Base64 / 十六进制 / SHA-512 校验逻辑, 也把后续整套 `.tgz` 解包逻辑收口成同一份纯 JS 实现。

我刻意没有直接调用系统的 `tar` 命令去解这个 npm 压缩包。这层内嵌解包器不是为了跳过系统工具炫技, 而是因为 Windows 精简环境与老旧容器里的 `tar` 行为不齐, 且恶意归档里的符号链接和超大解压流经常能把默认解压工具带翻。把它做成一层先检查再落盘的安检门, 靠纯 JS 的 `USTAR` (标准 POSIX tar 头) / `PAX` (支持超长路径的扩展头) / GNU 长文件名解析器卡死四条红线:

- **防解压炸弹**: 压缩包体积上限 `64 MiB` (`MAX_TGZ_BYTES`), `zlib.gunzipSync` 与累计写入总量上限 `256 MiB` (`MAX_TAR_BYTES`), 总条目数上限 `20,000` (`MAX_ENTRIES`), 任一超标立刻断流;
- **拒绝非常规条目**: 检查 512 字节头部的无符号校验和, 只放行普通文件 (`typeFlag === '0'`) 与目录 (`'5'`), 遇到符号链接 (`'2'`) 或硬链接 (`'1'`) 一律报错拒收;
- **阻断路径穿越**: 剥离 npm tarball 默认的顶层 `package/` 目录后, 拒绝 NUL 空字节、`/` 开头、Windows 盘符与任何 `..` 段, 落盘前再核对 `path.resolve` 仍落在临时 `staging` 目录前缀内;
- **包身份与产物自证**: 解包完毕后必须同时核对 `package.json` 里的 `name` 等于目标包名, `bin/<entry>`、`bin/bunfig.toml` 与 `dist/<distFile>` 齐全, 且 `dist/manifest.json` 的 `schemaVersion === 1`、`cliSha256` 与 `dist/<distFile>` 的实测 SHA-256 严丝合缝。

> 这一整套校验与解包流程的设计目标, 就是做到和 `@iyowei/cli-updater` 里的 `standalone` 更新通道 ([供应链校验与子进程隔离](../../packages/cli-updater/docs/designs/supply-chain-and-isolation.md)) 对等: 首次安装和日后自更新走同一套防线。

仓库里大多数业务 CLI 都把 API 主包和私有共享库在构建期打进了单文件产物 (`dist/cli.js`), `dependencies` 为空, 解完包就已经齐全; 少数工具需在运行期携带外部包 (`create-clis` 携带 `prettier` 与 `@trivago/prettier-plugin-sort-imports`, `rim` 携带 `lighthouse` 与 `axe-core`)。解包脚本检测到 `package.json` 存在非空 `dependencies` 时, 会自动用 `--ignore-scripts` 在隔离的 `staging` 目录补装生产依赖 (禁止第三方依赖执行任意 `postinstall` 脚本): 优先用系统 Bun 或私有 Bun 跑 `bun install --production --ignore-scripts --no-save --no-cache`, 其次用系统 `npm install --omit=dev --ignore-scripts --no-audit --no-fund`; 万一机器上刚好只有系统 `node` (>= 22.18.0) 而没有 `npm`, 安装器还会现场补下私有 Bun 来完成这次依赖安装。

## 5. 装进磁盘后怎么抗工作目录劫持

安装目录按各平台的原生习惯落盘, 把共享运行时、各个 CLI 本体与命令入口 (俗称 `shims`, 即一层轻量封装脚本) 分开存放:

- **POSIX (macOS / Linux)**: 数据根目录默认 `${XDG_DATA_HOME:-$HOME/.local/share}/clis` (遵守 Unix 桌面与命令行工具通用的 XDG 基础目录规范), 命令入口默认放 `${XDG_BIN_HOME:-$HOME/.local/bin}/<bin>`, 若该目录尚未加入 `PATH` 且未传 `--no-path`, 会在末尾输出对应 `fish` / `zsh` / `bash` 的配置指引;
- **Windows**: 数据根目录默认 `%LOCALAPPDATA%\clis`, 命令入口放在 `%LOCALAPPDATA%\clis\bin\<bin>.cmd`。Windows 不像 Linux 有通行的 `~/.local/bin` 约定, 所以只要没传 `-NoPath` / `NO_MODIFY_PATH`, 安装器会自动把 `%LOCALAPPDATA%\clis\bin` 插到用户级 `Path` 注册表项和当前进程 `PATH` 的最前面 (大小写无关去重)。

在 Windows 上写 `.cmd` 垫片时我专门踩过一个编码坑: PowerShell 5.1 自带的文本写出默认带 UTF-8 BOM (文件头三个不可见字节 `EF BB BF`), 而 `cmd.exe` 完全不认 BOM, 读到头一行就报 `∩╗┐@echo` 不是内部或外部命令。所以 `install.ps1` 里专门封装了 `Write-Utf8NoBom` 以无 BOM UTF-8 + `CRLF` 换行落盘, 同时在校验目录时显式拒绝包含引号、分号、百分号、`!` 与换行符的 `DataDir` / `BinDir`, 防止路径塞进批处理文件后被 `cmd.exe` 的环境变量展开或延迟展开规则拆断。

不管是在 POSIX 的 `sh` 垫片还是 Windows 的 `.cmd` 垫片里, 启动 CLI 时的运行时挑拣和防劫持逻辑都和统一生成的包内启动器 (如 [bin/fan.mjs](../../packages/fan-cli/bin/fan.mjs), 详见 [工具清单与启动器单源流水线](tool-registry-and-launcher-pipeline.md)) 保持完全一致:

1. 安装期会把当下确认可用的运行时绝对路径与类别 (`system-bun` / `system-node` / `private-bun`) 写进垫片变量 `PINNED_RUNTIME` / `PINNED_KIND` (Windows 为 `CLIS_PINNED_RUNTIME` / `CLIS_PINNED_KIND`)。平时每次敲命令先检查该路径是否存在且可执行, 命中就直接 `exec`, 省掉每轮扫 `PATH` 与起 `--version` 子进程的开销; 如果原先钉死的系统运行时后来被卸载或挪走了, 垫片不会变成死链, 而是自动回退到常规动态探测: 先按绝对 `PATH` 顺序找 `bun`, 找不到再找合格的 `node >= 22.18.0`, 都找不到才回退到 `<DATA_DIR>/runtime/bun[.exe]` (重跑安装脚本也会按最新宿主环境刷新钉死路径)。
2. 只要最终选中的是 Bun (无论系统还是私有), 垫片一定会带上 `--config=<APP_DIR>/bin/bunfig.toml --no-env-file` 并导出 `CLIS_BUN_ISOLATED=1`; POSIX 垫片会覆盖写入 `CLIS_ENTRY_ARGV1="$0"`, Windows `.cmd` 垫片会覆盖写入 `CLIS_ENTRY_ARGV1=%~f0`, 保证自更新引擎与错误提示只看到用户最初敲下的真实入口路径 (不继承外层环境可能污染的 `CLIS_ENTRY_ARGV1`)。这层包内 `bunfig.toml` 并不是让工具按项目目录去读用户配置, 恰恰相反, 它是把外部配置关在门外的挡板: 缺了它, 只要用户在一个塞了 `preload = ["./evil.js"]` 恶意 `bunfig.toml` 或危险 `.env` 的陌生仓库里跑一次清理命令, 启动瞬间就会替陌生仓库执行任意代码。
3. 如果用户给工具传的第一个参数恰好就是 `--` (比如透传分隔符), Bun 默认会吃掉第一个 `--` 把后面的参数传给脚本; POSIX 垫片会提前检测 `"$1" = "--"` 并补成 `-- -- "$@"`, 而 Windows `.cmd` 垫片无条件以 `-- %*` 隔离 (避免对 `%~1` 展开触发引号奇偶反转注入), 把原始的 `--` 完整还给 CLI 自己处理。

## 6. 装完之后怎么体面地升级和卸载

为了避免每次重装或升级半途断网把用户手里正在跑的工具弄坏, 安装器先把压缩包解到同级的 `.staging-*` 临时目录, 验证与补装依赖全部过关后才把旧目录移到 `.backup-*`, 再把临时目录原子重命名成 `<APP_DIR>`; 万一重命名失败立刻把备份目录换回来, 成功后再删备份。

落盘前还会在 `<APP_DIR>` 根目录写一份 `.clis-install.json` 安装标记文件, 记录 `schemaVersion: 1`、`method: "script"`、`tool`、`packageName`、`dataDir`、`appDir`、`runtimeDir`、`binPath`、`version` 与 `updatedAt`。这个标记就是一键安装器与内联在每个 CLI 里的自更新引擎 `@iyowei/cli-updater` 之间的契约接头:

- **后续升级走 `<cli> update`**: `@iyowei/cli-updater` 读取所在目录的 `.clis-install.json` 并核对所有路径都在 `dataDir` 之内且无 `..` 穿越 ([安装源探测与生命周期编排](../../packages/cli-updater/docs/designs/origin-and-lifecycle.md)), 确认自己是 `standalone` 来源后, 在内存里直接从 npm 注册表拉新版本 `.tgz`, 按同样的 SRI 与清单校验解包, 补装新版本依赖, 在 Windows 上遇到目录占用时带 `EBUSY` / `EPERM` 短暂退避重试 (`renameWithRetry`), 原子替换旧目录并刷新 `.clis-install.json`。
- **完整卸载优先委托 `<cli> uninstall --yes`**: 当用户重新执行 `install.sh --uninstall` 或 `install.ps1 -Uninstall` 时, 脚本如果看到命令入口和 `.clis-install.json` 都在, 会优先委托给 CLI 自身的卸载子命令 (POSIX 清空外层 `CLIS_ENTRY_ARGV1=""` 后调 `<BIN_PATH> uninstall --yes`; Windows 则在 `install.ps1` 里直接用解析出的 `$unRt.ActiveRuntime` 执行 `<APP_DIR>/bin/<entry> uninstall --yes`, 并在整个委托块外层清空 `Env:CLIS_ENTRY_ARGV1` 以同步清理命令入口并绕开正在运行的 `.cmd` 批处理在自删后返回错误码 `1` 的系统限制)。原因很现实: 像 `fan` 这种在 macOS 上可能装过 root 权限 `LaunchDaemon` (`com.iyowei.fan`, macOS 系统级后台守护进程) 的工具, 或者各工具在 `~/.config/<tool>` / `%APPDATA%\<tool>` 留下的配置文件, 只有 CLI 自己挂进 `@iyowei/cli-updater` 的声明式清理钩子才认识、也才能先停服务再删本体; 安装脚本只兜底在命令已经损坏或委托没删干净时先删 `APP_DIR`、成功后再删 `BIN_PATH`, 并发出手动检查守护与配置的提示。
- **共享私有运行时的自动回收与 Windows 延迟清理**: 无论是 `@iyowei/cli-updater` 执行自卸载还是安装脚本走回退清理, 只要删完 `<APP_DIR>` 后检查 `apps/` 目录已经空了 (说明这是这台机器上最后一个通过一键脚本安装的 `clis` 工具), 就会顺手把不再使用的 `runtime/` 私有 Bun 与空根目录一并清掉, 做到来去干干净净。在 Windows 上, 若当前自卸载进程本身正跑在即将被删掉的 `runtime/bun.exe` 上, 进程退出前无法就地删除正在执行的可执行文件; `@iyowei/cli-updater` 会通过脱离 Windows Job Object 的后台延迟清理助手在主进程退出后接力回收 `runtime/`、`dataDir` 与 `.cmd` 垫片 (详见 [ADR 0032](../adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md))。

整套逻辑的静态一致性 (按 `tools.manifest.json` 遍历全部 7 套包装脚本前缀、禁硬编码镜像域名、POSIX `sh -n`、PowerShell AST 语法树解析与 Windows 拒绝 `fan`)、真实隔离环境 E2E (模拟只装 Node v18 触发私有 Bun 下载与 SHA-256 拦截、模拟装有系统 Bun / Node 22+ 跳过下载、验证启动垫片 `isolated=1` 透传、包装定制镜像参数覆盖、以及 `--tarball-sha256` 校验与 HTTPS 防降级守卫) 由 [scripts/install.test.ts](../../scripts/install.test.ts)、[scripts/install-flows.test.ts](../../scripts/install-flows.test.ts) 与 [scripts/install-guards.test.ts](../../scripts/install-guards.test.ts) 守门, 并作为 `test` / `test:scripts` 步骤接在 [scripts/ci.ts](../../scripts/ci.ts) 的三平台门禁里。从一台什么都没装的裸机开始, 到装好、隔离运行、原地自更新再到连同私有运行时彻底退场, 整条通道都落在可验证的单一事实源上。

---

## 修订记录

| 日期       | 修订                                                                                                                                                                             |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-03 | 初稿: 统一 POSIX / Windows 安装器架构、包装分流、私有 Bun 安全装配、纯 JS 解包校验、防劫持垫片与卸载回收契约 (同步移除过时 `fan` Python 3 / Xcode CLT 提示)                      |
| 2026-12-03 | 补充 `--tarball-sha256` / `-TarballSha256` 外层归档校验、`https://` 防降级重定向锁定及 `install-flows` / `install-guards` 测试守门索引                                           |
| 2026-12-04 | 同步 `tools.manifest.json` + `sync:tools` 生成、`fan-cli/install.ps1` 9 行零外网拒装、`fan-helper` ~252 KiB、`PINNED_RUNTIME` / `CLIS_ENTRY_ARGV1` 与 Windows 卸载直调和延迟回收 |
| 2026-12-06 | 同步原生助手 `fan-helper` 现行体积 (`~285 KiB` / `292,048` 字节) 与包级薄包装脚本实际行数口径 (`install.sh` 约 227 行、`install.ps1` 约 137 行)                                  |
| 2026-12-06 | 同步工具清单至 7 个 CLI (`rim` 与待首发 `doze`), 更新 `1-7` 菜单与 `rim-cli` 运行期外部依赖口径                                                                                  |

## 相关

- 孪生分发与同步专篇: [Homebrew Tap 分发管线](homebrew-tap-pipeline.md)、[工具清单与启动器单源流水线](tool-registry-and-launcher-pipeline.md)
- 架构决策记录: [ADR 0029](../adrs/0029-unified-installer-and-homebrew-distribution.md)、[ADR 0030](../adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md)、[ADR 0032](../adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md)、[ADR 0006](../adrs/0006-dual-runtime-bun-first.md)、[ADR 0007](../../packages/sweep/docs/adrs/0007-platform-portability.md)、[ADR 0009](../adrs/0009-npm-distribution-form.md)、[ADR 0026](../../packages/fan/docs/adrs/0026-native-macos-c-helper.md)、[ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md)
- 自更新与供应链设计: [安装源探测与生命周期编排](../../packages/cli-updater/docs/designs/origin-and-lifecycle.md)、[供应链校验与子进程隔离](../../packages/cli-updater/docs/designs/supply-chain-and-isolation.md)
- 源码与测试守门: [install.sh](../../install.sh)、[install.ps1](../../install.ps1)、[scripts/install.test.ts](../../scripts/install.test.ts)、[scripts/install-flows.test.ts](../../scripts/install-flows.test.ts)、[scripts/install-guards.test.ts](../../scripts/install-guards.test.ts)、[scripts/ci.ts](../../scripts/ci.ts)
