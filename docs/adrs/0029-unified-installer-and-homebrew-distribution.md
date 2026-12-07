# ADR 0029: 零前置一键安装与轻量 Homebrew 分发策略

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-03
> **决策者**: 沈委
> **标签**: [工程, 分发, 安全]
> **影响范围**: [install.sh, install.ps1, packages/*/install.{sh,ps1}, scripts/homebrew-formula.ts, .github/workflows/homebrew-tap.yml, packages/cli-updater]

## 上下文与问题

[ADR 0006](0006-dual-runtime-bun-first.md) 与 [ADR 0009](0009-npm-distribution-form.md) 把本仓 CLI 工具的分发底座定在了「单文件 JS 产物 + Bun / Node (`>= 22.18.0`) 双运行时」上。这套方案服务已经装好 JS 工具链的研发机器很顺手, 但仓里收拢起五个日常 CLI (`codd`、`sweep`、`fan`、`wake`、`create-clis`) 后, 拿给空白机器和日常 macOS/Linux 桌面环境用时立刻露出两块缺口:

1. **空白机器进不来**: 新开的 Linux 容器、刚重装好的 Mac、甚至绝大多数纯桌面 Windows 电脑里既没有 `bun` 也没有 Node 22+, 光是「为了跑一个几百 KB 的命令行工具先装全套 Node」就把不少场景劝退了。
2. **缺少 Homebrew 通道**: macOS 和 Linux 用户习惯用 `brew install` / `brew upgrade` 统一管理手头的命令行工具, 不想为了几个小工具另外记着 `npm install -g` 或单独的 shell 脚本。

同时, 仓内几条核心纪律又把解法框得很死: 产品 CLI 必须维持零第三方运行时依赖且不能退回几十 MB 一个的单二进制模式, 启动必须经 `bin/bunfig.toml` 隔绝任意工作目录的 `preload` / `.env` / `PATH` 劫持 ([ADR 0007](../../packages/sweep/docs/adrs/0007-platform-portability.md)), 业务产物不能塞进 `create-clis` 的纯白名单脚手架模板 ([模板快照机制](../designs/scaffold-template-snapshot.md)), 而且不管用户当初通过哪种渠道装进系统的, 后续敲 `<cli> update` 和 `<cli> uninstall` 都必须统一由 `@iyowei/cli-updater` ([ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md)) 认出真实安装来源并安全收口。

## 放弃掉的替代方案

**[为所有工具编译分发 `bun build --compile` 独立二进制]**
放弃理由: 5 个工具乘以 macOS / Linux / Windows 多套 CPU 架构就是二三十份四五十 MB 级别的大文件, 每次发版都得往 GitHub Releases 另上传一轮资产并维护冗长的多平台哈希矩阵, 还会把 Bun 运行时在硬盘上复制好多份, 与 [ADR 0009](0009-npm-distribution-form.md) 保持单一轻量分发产物的判断直接相悖。

**[在一键脚本与 Homebrew 公式 `def install` 里直接调 `npm install -g`]**
放弃理由: 一键脚本本来就是给没装 Node/npm 的空白机器准备的, 靠 `npm` 等于鸡生蛋无解; 而 Homebrew 在 macOS 构建沙箱里执行 `def install` 时强制断网, `npm install` 连不上注册表会当场失败, 且把装机与包管理混在一起会导致后续自更新时难以区分真实来源。

**[各 CLI 包各自维护独立安装脚本, 以及在 Homebrew 中拉取 npm `/latest` 或自带 Node]**
放弃理由: 复制 5 份千行级的运行时探测、SHA-256 校验、防 Zip-Slip 纯 JS 解包与 Windows `.cmd` 垫片必然产生安全补丁漂移; Homebrew 同步若直接抓 `/latest` 而不设版本下限屏障, 发版后极易命中 npm 边缘 CDN 的旧缓存而悄然漏更; 选择 `depends_on "bun"` 则刚好承接 [ADR 0006](0006-dual-runtime-bun-first.md) 的 Bun 主路径性能, 免去多引一套运行时公式的开销。

## 决策与理由

1. **统一一键安装器 (`install.sh` + `install.ps1` + 各包薄包装)**:
   - 核心逻辑全部收口在根目录 [install.sh](../../install.sh) (macOS / Linux) 与 [install.ps1](../../install.ps1) (Windows PowerShell), 各 CLI 包下的 `packages/*/install.{sh,ps1}` 仅做约 100 行的参数钉死、`<TOOL>_INSTALLER_URL` 定制与转发包装, 镜像中立且禁止硬编码第三方代理域名。
   - 探测系统 `PATH` (剔除空路径与 `.` 防工作目录劫持) 优先复用已有 `bun` 或 `node >= 22.18.0`; 全部缺失时才按系统、CPU 架构与 AVX2 / musl / Rosetta 特征下载官方 Bun 至共享私有目录 `<DATA_DIR>/runtime/`, 经 `SHASUMS256.txt` SHA-256 校验与 Zip-Slip / 符号链接 / `ReparsePoint` 拦截后原子落盘, 且绝不修改全局 `PATH`。
   - 从 npm 拉包或读取 `--from-tarball` 时强制校验 `dist.integrity` (SRI) / `dist.shasum` (SHA-1) 并支持通过 `--tarball-sha256` / `-TarballSha256` 校验外层归档摘要 (`install.sh` 对 `https://` 强制锁定 `--proto '=https' --proto-redir '=https'` 防降级重定向), 通过内嵌纯 JS `USTAR` / `PAX` 解包器执行体积与条目限额防护并核验 `dist/manifest.json` 摘要 (`create-clis` 的运行时外部依赖在隔离暂存区以 `--ignore-scripts` 补装); 安装后写出防 CWD 劫持的启动垫片 (Windows `.cmd` 统一无 BOM UTF-8) 与 `.clis-install.json` 标记。
   - `install.sh` 移除过时的 `fan` Python 3 / Xcode Command Line Tools 提示, 全面对齐 [ADR 0026](../../packages/fan/docs/adrs/0026-native-macos-c-helper.md) 的纯 C Universal Mach-O 助手方案。
2. **轻量 Homebrew Tap 分发管线 (`npm tarball` + `depends_on "bun"`)**:
   - 通过 [scripts/homebrew-formula.ts](../../scripts/homebrew-formula.ts) 与 [scripts/lib/homebrew-formula-core.ts](../../scripts/lib/homebrew-formula-core.ts) 直接从工作区 `package.json` 自动发现具备资格的 CLI (`private !== true` 且运行期外部依赖为空), 无需人工维护工具名单或版本号表; 尚未首发的 `private` 包与带运行期外部依赖的 `create-clis` 自动跳过并给出明确原因。
   - 同步期通过 [scripts/lib/homebrew-npm-fetch.ts](../../scripts/lib/homebrew-npm-fetch.ts) 设置以 `main` 上 `workspaceVersion` 为下限的 CDN 缓存穿透屏障: `/latest` 返回旧版时立即直查精确版本 URL 并锁定已就绪元数据, 元数据刚可见时短暂缓冲 `5` 秒避开 tarball 复制竞态, 遇 404/5xx 复制延迟或边缘 404 负缓存按固定间隔退避重试至超时上限 (默认 420 秒, `.tgz` 重试附加 `_cb` 查询参数绕过边缘缓存并保持写盘 URL 干净), 校验注册表 SRI/SHA-1 后再重算本地 `sha256` 写入 `Formula/<name>.rb` 并跑 `ruby -c` 语法闸门。
   - 公式 `def install` 将 npm 包内容放入 `libexec`, 生成写入 `CLIS_ENTRY_ARGV1`、`CLIS_BUN_ISOLATED=1`、`--config=#{libexec}/bin/bunfig.toml --no-env-file` 与 `--` 透传保护的封装脚本, 由 [.github/workflows/homebrew-tap.yml](../../.github/workflows/homebrew-tap.yml) 在 `CI & Release` 成功后串行同步至 `iyowei/homebrew-tap` (未配置 `HOMEBREW_TAP_TOKEN` 时安全跳过)。
3. **统一生命周期衔接 (`@iyowei/cli-updater` 双向对接)**:
   - 一键脚本写出的 `.clis-install.json` 与 Homebrew 生成的 `Cellar` + `INSTALL_RECEIPT.json` (`source.tap`) 共同作为磁盘真实安装源凭据, 接入 [ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md) 引擎承接 `<cli> update` 与 `<cli> uninstall` (其中 `install.sh --uninstall` / `install.ps1 -Uninstall` 优先委托 `<cli> uninstall --yes`, 确保 `LaunchDaemon` 等工具专属钩子与标准配置先退场、最后项工具卸除时同步回收闲置私有 Bun)。
4. **模板白名单边界保持隔离**:
   - 根安装脚本与 Homebrew 同步基建绑定 `iyowei/clis` 及 `iyowei/homebrew-tap` 发布体系, 继续留在仓库级工程基建中, 不纳入 `create-clis` 的新建项目骨架白名单。

理由: 两条通道共同复用 npm 单一构建产物, 零额外编译体积膨胀; 共享隔离私有 Bun 让裸机开箱成本降到最低; 自动资格发现、CDN 缓存穿透与 `cli-updater` 来源互认把发版同步与日后升级卸载的维护成本压缩到接近于零。

## 后果与权衡取舍

**正面收益**:

- **覆盖全部真实装机场景**: 既有 JS 运行时的机器走 `npm` / `bun` 或原生复用系统引擎, macOS / Linux 桌面用户走 `brew install iyowei/tap/<tool>`, 空白环境与 Windows 桌面走一键安装器, 全部共享同一份单文件 JS 构建产物;
- **安全边界全仓同源**: 下载摘要校验、纯 JS 防 Zip-Slip 解包、绝对 `PATH` 查找与 `bin/bunfig.toml` 隔离在首次安装、Homebrew 包装与 `cli-updater` 自更新三处完全拉齐;
- **日常发版零手工搬运**: `CI & Release` 发完 npm 后自动穿透 CDN 缓存同步 `iyowei/homebrew-tap` (详细操作见 [npm 发布与新包首发操作指南](../releasing.md)), 新包移除 `"private": true` 首发后自动入列。

**代价与边界**:

- **带运行期外部依赖的工具不进 Homebrew**: 像 `create-clis` 这类依赖 `prettier` 生态插件的工具仍需通过 `npm create clis`、`bun create clis` 或跨平台一键安装器获取, 除非未来愿意在公式里额外维护离线 `resource` 依赖树;
- **根安装脚本体积偏大**: 为了让 `curl | sh` 与 `irm | iex` 保持单文件直接可跑、零外部依赖, [install.sh](../../install.sh) 与 [install.ps1](../../install.ps1) 内联了架构探测与纯 JS tar 解包器 (各约千余行), 依靠 [scripts/install.test.ts](../../scripts/install.test.ts) 的静态合同与本地模拟服务 E2E 测试防止脚本改坏。

---

## 验证方式

1. 跨平台统一安装器的完整架构、目录布局与校验契约见设计专篇 [跨平台统一安装器](../designs/unified-installer.md), 自动化回归位于 [scripts/install.test.ts](../../scripts/install.test.ts)、[scripts/install-flows.test.ts](../../scripts/install-flows.test.ts) 与 [scripts/install-guards.test.ts](../../scripts/install-guards.test.ts) (包装一致性、POSIX `sh -n`、PowerShell AST 与 `fan` 平台拒止、模拟旧 Node 18 / 篡改 SHA-256 / 系统运行时跳过 E2E、以及 `--tarball-sha256` 与 HTTPS 防降级守卫);
2. Homebrew 配方发现、离线 `ruby -c` 校验、CDN 缓存穿透退避重试与 Tap 同步机制见设计专篇 [Homebrew Tap 分发管线](../designs/homebrew-tap-pipeline.md), 自动化单测位于 [scripts/homebrew-formula.test.ts](../../scripts/homebrew-formula.test.ts)。

## 相关

- 仓库级设计专篇: [跨平台统一安装器](../designs/unified-installer.md)、[Homebrew Tap 分发管线](../designs/homebrew-tap-pipeline.md)、[模板快照机制](../designs/scaffold-template-snapshot.md)
- 前置与协同 ADR: [ADR 0006](0006-dual-runtime-bun-first.md)、[ADR 0007](../../packages/sweep/docs/adrs/0007-platform-portability.md)、[ADR 0009](0009-npm-distribution-form.md)、[ADR 0026](../../packages/fan/docs/adrs/0026-native-macos-c-helper.md)、[ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md)
- 发布实操手册: [npm 发布与新包首发操作指南](../releasing.md)

## 演进注记 (2026-12-04)

- 随 [ADR 0030](0030-cli-updater-single-bundle-and-explicit-boundaries.md) 与 [工具清单与启动器单源流水线](../designs/tool-registry-and-launcher-pipeline.md) 落地, 全部工具的元数据统一收归 [tools.manifest.json](../../tools.manifest.json), 由 `scripts/sync-tools.ts` (`lint:tools`) 单源同步根安装器 19 处受管区块与 10 份包级包装脚本 (其中 `packages/fan-cli/install.ps1` 收敛为 9 行零外网拒装脚本), 同时为 Homebrew `HOMEBREW_TOOL_CATALOG` 与 `scripts/install.test.ts` 供数; 一键安装器生成的 POSIX/Windows 独立版垫片另在安装期钉死可用运行时绝对路径 (`PINNED_RUNTIME` / `CLIS_PINNED_RUNTIME`), 热路径免子进程探测直接 `exec`, 缺失时透明回退动态探测。
- 随 [ADR 0032](0032-os-restricted-publishing-and-win32-delayed-uninstall.md) 落地, 仅限 macOS 的 `@iyowei/fan` 与 `@iyowei/fan-cli` 在 `package.json` 声明 `"os": ["darwin"]` 并由 `smoke:install` 反向验真 `EBADPLATFORM` 拒装; Windows 独立安装版自卸载接入脱离 Job Object 的隐藏 PowerShell 延迟清理机制 (`scheduledRemovalPaths` / `CLIS_CLEANUP_*` / `ReparsePoint` 守卫), 且 `install.ps1 -Uninstall` 改为由 `$unRt.ActiveRuntime` 直调 CLI 卸载逻辑绕开 `.cmd` 自删报错。
- **2026-12-07 扩展 (`offline-bundle` 模式)**: 为纯 JS 运行期依赖 CLI (`rim`, 依赖 `lighthouse` 与 `axe-core`) 新增显式声明的 `homebrew.bundleMode: "offline-bundle"` 分发模式: 零依赖 CLI (`codd`/`sweep`/`fan`/`wake`/`doze`) 与未显式登记的脚手架 (`create-clis`) 保持原策略不变; `rim` 的 npm 压缩包继续保持轻盈, Homebrew 同步管线在验真 npm `.tgz` 后于隔离环境以 `--production --ignore-scripts --linker=hoisted --backend=copyfile` 装配纯 JS 离线压缩包, 经零原生二进制 (扩展名 + ELF/Mach-O/PE 魔数)、零安装脚本与零符号链接审计后确定性打包并幂等挂载至对应 GitHub Release (`<packageName>@<version>`), 使 `brew install iyowei/tap/rim` 在断网沙箱下零联网开箱即用。
