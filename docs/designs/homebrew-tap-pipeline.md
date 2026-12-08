# Homebrew Tap 分发管线: 复用发行产物实现无漂移自动同步

> 文档类型: 仓库级设计
> 适用对象: 本仓维护者、贡献者与 AI Agent
> 适用范围: macOS 与 Linux 下的 `iyowei/homebrew-tap` 配方发现、公式渲染、npm 传播同步与自更新接入
> 前置: [npm 分发形态 (ADR 0009)](../adrs/0009-npm-distribution-form.md) 与 [包分类与发布协议](package-classification.md)

## 目录

- [1. 为什么复用 npm 压缩包而不是再编一套单二进制](#1-为什么复用-npm-压缩包而不是再编一套单二进制)
- [2. 仓里那么多包到底谁能进配方清单](#2-仓里那么多包到底谁能进配方清单)
- [3. 配方里怎么打包才能既离线又防工作目录污染](#3-配方里怎么打包才能既离线又防工作目录污染)
- [4. 发完 npm 立刻同步为什么会撞上旧缓存](#4-发完-npm-立刻同步为什么会撞上旧缓存)
- [5. 怎么把公式安全写进仓库并且不踩并发](#5-怎么把公式安全写进仓库并且不踩并发)
- [6. 终端用户敲下升级或卸载时两边怎么对上号](#6-终端用户敲下升级或卸载时两边怎么对上号)

## 1. 为什么复用 npm 压缩包而不是再编一套单二进制

macOS 和 Linux 开发者平时装命令行工具, 最顺手的指令往往不是 `npm install -g`, 而是 `brew install`。用户也希望日后只要一句 `brew upgrade`, 就顺带把这批工具和手头其他开源工具一起升到最新版。至于没有 Homebrew 可用的 Windows 以及完全没装包管理器的空白机器, 则交给孪生专篇 [跨平台统一安装器](unified-installer.md) 去兜底, 两边各管一摊。

真动手给这批 CLI 接 Homebrew 时, 最先要拍板的是 `Formula` (Homebrew 用来描述某个软件包下载地址、校验摘要、依赖与安装步骤的 Ruby 脚本) 里到底装什么东西。如果用 `bun build --compile` 给每个 CLI 分别编译 macOS `arm64`/`x86_64` 与 Linux `arm64`/`x86_64` 单二进制, 每次发版不仅要往 GitHub Releases 多传十几份几十 MB 的文件, 还要在每份 Ruby 公式里维护好几套平台 `url` 与 `sha256` 分支; 更别扭的是, 用户装了三个工具就会在硬盘上囤三份重复的 Bun 运行时。

反过来, 如果学传统 Node 工具在 `def install` 里调 `npm install`, 一放到 Homebrew 的真实安装流程里立刻会撞墙: Homebrew 在 macOS 构建沙箱里执行 `def install` 时默认断网, 任何联网拉取依赖树的操作都会直接被系统拦截失败。

所以我按 [ADR 0029](../adrs/0029-unified-installer-and-homebrew-distribution.md) 选了最轻的一条路: 「复用已发布的 npm tarball + 声明 `depends_on "bun"`」。这里说的 `tarball` 就是 `npm publish` 已经推到官方源的 `.tgz` 压缩包, 里面装着按 [ADR 0009](../adrs/0009-npm-distribution-form.md) 内联好产品主包与私有共享库的单文件 `dist/cli.js`、清单 `dist/manifest.json`、入口 `bin/<name>.mjs` 和隔离配置 `bin/bunfig.toml`, 通常只有几百 KB。这种做法既不是把源码塞进公式现场编译或联网装依赖, 也不是把几十 MB 运行时硬捆进每个公式, 更像借厨房里那台公用的灶台 (`bun` 公式): 每道菜 (`CLI` 公式) 只带洗切好的半成品食材进自己的 `libexec` 抽屉, 不用每道菜自带一套灶具。少掉这层设计, 公式要么在无网沙箱里死活装不上, 要么体积膨胀几十倍。

## 2. 仓里那么多包到底谁能进配方清单

最怕的事情是每次仓里新加一个工具或者发一版新版本号, 还得人工去别的地方改一份硬编码名单或版本号表, 改漏一处两边立刻脱节。因此 [scripts/lib/homebrew-formula-core.ts](../../scripts/lib/homebrew-formula-core.ts) 里的 `discoverHomebrewClis` 不读任何静态配置表, 而是直接复用工作区唯一事实源 `listWorkspacePackages` 扫描磁盘上的全部 `package.json`, 用两道硬门槛自动筛出符合条件的带 `bin` CLI 包:

1. **必须已公开发布 (`private !== true`)**: 还在孵化或者准备首发阶段的包都会按 [包分类与发布协议](package-classification.md) 在 `package.json` 标上 `"private": true`, 扫描器自动跳过它们并记下跳过原因 (`包标记为 private: true`)。等这个包按 [npm 发布与新包首发操作指南](../releasing.md) 移除 `private` 完成首发后, 下一次同步自动纳管, 不用回来改公式生成代码。
2. **默认零运行期外部依赖 (`npm-tarball`), 或显式登记纯 JS 离线捆绑模式 (`offline-bundle`)**: 扫描器把 `dependencies`、`peerDependencies` 与 `optionalDependencies` 并到一起检查 (构建期已经打进单文件产物的 `devDependencies` 不算在内)。
   - **默认 `npm-tarball` 模式**: 零运行期依赖的包直接复用官方 npm `.tgz` (几百 KB), 在 Homebrew 无网沙箱里拆包即用;
   - **显式 `offline-bundle` 模式**: 若某个公开发布 CLI 仅依赖纯 JS 运行期包 (例如 `rim` 依赖的 `lighthouse` 与 `axe-core`, 全依赖树 0 原生二进制、0 安装期生命周期脚本), 可在 [tools.manifest.json](../../tools.manifest.json) 的 `homebrew` 段显式声明 `"bundleMode": "offline-bundle"`。同步流水线在发版后自动基于验真后的 npm `.tgz`, 通过隔离 `bun install --production --ignore-scripts --linker=hoisted --backend=copyfile` 装配出三端逐字节一致的纯 JS 离线压缩包 (`<formula>-homebrew-<version>.tar.gz`, 经 [scripts/lib/homebrew-bundle-audit.ts](../../scripts/lib/homebrew-bundle-audit.ts) 强制核验 0 原生二进制 / ELF / Mach-O / PE 魔数、0 `binding.gyp` / `gypfile`、0 `preinstall`/`install`/`postinstall` 脚本、0 符号链接且 `dist/manifest.json` 摘要完好, 经 [scripts/lib/homebrew-tar.ts](../../scripts/lib/homebrew-tar.ts) 确定性打包), 并由 [scripts/lib/homebrew-github-release.ts](../../scripts/lib/homebrew-github-release.ts) 幂等挂载到本仓对应 GitHub Release (`<packageName>@<version>`)。npm 压缩包本身保持轻盈不变, Homebrew 用户同样在断网沙箱内零联网一键安装。
   - **`offline-bundle` + `nativeScopes` (按平台独立分包, 带原生预编译依赖)**: 若依赖里有原生预编译二进制 (例如 `watermark` 依赖的 `sharp`, libvips 随平台可选依赖 `@img/*` 分发), 在 `homebrew` 段追加 `"nativeScopes": ["@img"]`。装配时按 Homebrew 4 个目标平台 (`darwin-arm64` / `darwin-x64` / `linux-x64` / `linux-arm64`, Linux 为 glibc) 分别执行隔离 `bun install --os --cpu [--libc]` ([scripts/lib/homebrew-native-bundle.ts](../../scripts/lib/homebrew-native-bundle.ts)), 各自打成独立平台包 (`<formula>-homebrew-<version>-<platform>.tar.gz`, 经 [scripts/lib/homebrew-release-names.ts](../../scripts/lib/homebrew-release-names.ts) 与 [scripts/lib/homebrew-platform-spec.ts](../../scripts/lib/homebrew-platform-spec.ts) 编排、挂载至同一 GitHub Release), 审计时例外**只**放行 `node_modules/@img/` 下的原生文件并剔除 `binding.gyp` 源码回退脚本。生成的 `.rb` 公式显式声明 `version` 并通过 Homebrew 原生 `on_macos` / `on_linux` + `on_arm` / `on_intel` 块 ([scripts/lib/homebrew-platform-assets.ts](../../scripts/lib/homebrew-platform-assets.ts)) 按当前系统架构仅下载对应单平台资产 (~8.5–9.1 MiB, 较四平台合一方案节省约 3/4 下载流量), 仍 `depends_on "bun"`、全程零联网、零编译工具链; 安装后仅含本机平台原生依赖 (本地 Tap 实测 macOS arm64 约 1 秒安装完毕, Cellar 占用 20.2 MB / 137 个文件, `brew test` 与端到端水印输出正常)。

当前仓库里 `fan` (仅限 macOS)、`sweep`、`codd`、`wake` (以上四者为 `npm-tarball` 模式) 以及 `rim` (`offline-bundle` 模式, 离线捆绑 `lighthouse` 与 `axe-core`) 全部符合资格 (`eligible: true`); `watermark` (`offline-bundle` + 原生 scope) 与 `doze` 一样当前标有 `"private": true`, 待首发后自动纳管; 其余 CLI 会被自动跳过 (`eligible: false`): `create-clis` 声明了运行期外部依赖 (`prettier` / `@trivago/prettier-plugin-sort-imports`) 且未登记 `offline-bundle`, 继续走 `bun create` / `npm create` 与 [跨平台统一安装器](unified-installer.md), 而 `doze` (`@iyowei/doze-cli`) 当前标有 `"private": true` 尚未在 npm 公开发布, 待首发后自动纳管。

### 顺手过一遍 `brew audit --strict` 的元数据清洗

Homebrew 官方规范 (`brew audit --strict`) 对公式里的 `desc` 挑剔得很: 必须是纯 ASCII 英文, 长度不能超过 80 个字符, 不能以冠词 (`a` / `an` / `the`) 开头, 不能重复工具名本身, 末尾还不能带句号。偏偏仓库里好几个包的 `package.json` `description` 后面都附了一句中文简介。`HOMEBREW_TOOL_CATALOG` 经由 `buildHomebrewCatalog()` 从仓内单一元数据清单 [tools.manifest.json](../../tools.manifest.json) 的 `homebrew` 段自动派生 (详见 [工具清单与启动器单源流水线](tool-registry-and-launcher-pipeline.md) 与 [ADR 0030](../adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md)), 统一读取润色好的英文简介 (`homebrew.desc`)、平台限定 (`homebrew.macosOnly`, 缺省按 `platforms` 自动推导)、安装后提示 (`homebrew.caveats`) 与测试匹配串 (`homebrew.testHelpMatch`), 不再另养第二套手工元数据表; 哪怕以后新加了还没来得及登记进清单的 CLI, `sanitizeFormulaDesc` 也会自动剥离非 ASCII 字符、剔除首冠词与同名/标点前缀、在词边界截断到 80 字符以内并去掉句末标点, 保证自动生成的 `.rb` 公式天生合规。

## 3. 配方里怎么打包才能既离线又防工作目录污染

决定复用 npm 压缩包之后, `renderHomebrewFormula` 生成出来的每份 `Formula/<name>.rb` 看似只有四十来行, 其实把安装隔离和运行期防劫持的几道口子都卡死了:

```ruby
  def install
    libexec.install Dir["*"]
    (bin/"fan").write <<~SH
      #!/bin/sh
      export CLIS_ENTRY_ARGV1="$0"
      unset BUN_OPTIONS BUN_INSPECT_PRELOAD
      export CLIS_BUN_ISOLATED=1
      if [ "${1:-}" = "--" ]; then
        set -- -- "$@"
      fi
      exec "#{Formula["bun"].opt_bin}/bun" --config="#{libexec}/bin/bunfig.toml" --no-env-file "#{libexec}/bin/fan.mjs" "$@"
    SH
    chmod 0755, bin/"fan"
  end
```

这段 `def install` 模板里藏着四个真实踩坑换来的动作:

- **整包进 `libexec`, 不进 Homebrew 全局树**: `libexec.install Dir["*"]` 把拆开的 `package.json`、`bin/`、`dist/` 与 `assets/` (例如 `fan` 随带的原生 C 助手) 安静放进 Homebrew 为该配方划出的私有 `libexec` 目录, 只把一层轻量 `/bin/sh` 垫片放进外部可见的 `bin/`, 不污染其他公式的库路径。
- **把 `CLIS_ENTRY_ARGV1` 和 `CLIS_BUN_ISOLATED=1` 传下去**: 垫片用 `Formula["bun"].opt_bin/bun` 直接拉起 `#{libexec}/bin/<name>.mjs` 并传入 `CLIS_BUN_ISOLATED=1`, 因为这一步自己就已经完成了隔离参数注入, 入口 `.mjs` 读到这个标记就会在当前 Bun 进程内直接执行, 省掉一次多余的子进程 `spawn`; 同时显式写入 `CLIS_ENTRY_ARGV1="$0"` (不继承外层环境脏值), 确保内联自更新模块看得到用户是从 `/opt/homebrew/bin/<name>` 启动的, 不被二次路径解析抹掉入口线索。
- **锁定 `bunfig.toml` 兼顾 `--` 透传**: `exec` 时强制附加 `--config="#{libexec}/bin/bunfig.toml" --no-env-file`, 这样即使用户在一个塞了恶意 `bunfig.toml` (`preload` 自动加载陌生脚本) 或问题 `.env` 的陌生工作目录里敲命令, Bun 也只认包内那份空白隔离配置。开头的 `set -- -- "$@"` 则专门防住 Bun 吞掉第一个 `--` 参数分隔符。
- **按平台守门与自检用例**: 像 `fan` 需要访问 macOS 硬件接口, 公式里会自动带上 `depends_on :macos`, 并在 `def caveats` 里提醒两件事: 一是按 [ADR 0026](../../packages/fan/docs/adrs/0026-native-macos-c-helper.md) 已零 Python / Xcode CLT 依赖且只读免 `sudo`, 二是首次持久化写入 (`fan set` / `max` / `min` / `auto` / `boost <start> [full]`) 会经 `sudo` 安装后台 `LaunchDaemon` 负责积极散热 (默认 `45°C..63°C` 偏积极, 可随时用 `fan boost` 如 `fan boost 55 80` 调整) 与重启/唤醒恢复, 卸载前可先执行 `fan auto --once && fan persist uninstall` 释放风扇并移除守护。文末 `test do` 块则每次 `brew test` 时实际执行 `--version` 与 `--help --lang en` 验证双语输出与版本吻合。

## 4. 发完 npm 立刻同步为什么会撞上旧缓存

刚做完自动化触发时最容易掉进一个隐蔽竞态: `CI & Release` 这边刚宣布 `multi-semantic-release` 发布成功, 紧接着触发的 `Sync Homebrew Tap` 跑去查 `https://registry.npmjs.org/<pkg>/latest`, 结果 CDN (内容分发网络) 的边缘节点缓存还没刷新, 照旧吐回来昨天的旧版本号 `1.9.0`。如果生成脚本傻傻信了 `/latest`, 就会拿旧包算一遍 SHA-256 (一种用来校验文件一致性的 256 位哈希算法), 发现和 `homebrew-tap` 仓库里现有的公式一模一样, 然后高高兴兴地打印一句「已是最新, 无需提交」, 这次发版在 Homebrew 这边就悄无声息地漏掉了。

更麻烦的是, npm OIDC 签发 provenance 后存在 2~3 分钟的异步落库延迟; 哪怕新元数据刚进主库, 边缘节点的 `.tgz` 文件复制往往还要再滞后 2~3 秒, 此时若立刻请求裸 `.tgz` 地址撞上 `404`, 还可能被 Cloudflare 边缘缓存数分钟 (客户端 `Cache-Control: no-cache` 请求头默认会被忽略)。所以 [scripts/lib/homebrew-npm-fetch.ts](../../scripts/lib/homebrew-npm-fetch.ts) 在真正算摘要之前摆了一道「版本可见性屏障」。这层屏障不是普通的失败重试, 也不是去刷新远端 CDN 缓存, 而是像发货验收时对照手里的出库单号 (`workspaceVersion`): 只要仓库刚吐出来的 `/latest` 还是旧单号, 就绕开公共大厅直接去查新单号专用窗口 (`/<pkg>/<workspaceVersion>`), 对不上单号宁可超时报错也不拿昨天的货顶替:

1. **拿 `main` 分支工作区版本当硬下限**: `multi-semantic-release` 发版成功后会把各包递增完的新 `package.json` 版本号提交回 `main`。脚本先把这个 `workspaceVersion` 当成必须达到的门槛 (`isVersionAtLeast`)。
2. **绕开 `/latest` 旧缓存直查精确版本并锁定元数据**: 探测时所有 HTTP 请求都带上 `Cache-Control: no-cache` 与 `Pragma: no-cache` (单次请求超时 `DEFAULT_FETCH_TIMEOUT_MS = 20_000` ms)。先查 `/latest`, 如果返回的版本满足 `>= workspaceVersion` 就直接使用; 只要发现 `/latest` 还停在旧版本或短暂报错, 立刻改查精确版本号 URL `/<pkg>/<workspaceVersion>`, 这个全新 URL 路径天生没有旧边缘缓存。新版元数据一旦拿到即在内存锁定, 后续 `.tgz` 重试不再重复轮询元数据。
3. **元数据刚可见时短暂缓冲, 先验官方完整性再本地重算 SHA-256**: 若元数据是从缺失/旧版等待后刚刚变为可见, 首次拉取 `.tgz` 前会先缓冲 `5` 秒 (`DEFAULT_TARBALL_SETTLE_MS = 5_000` ms), 避开元数据与 tarball 复制的数秒竞态窗口、减少过早命中裸链 404 的概率。拿到新版元数据里的 `dist.tarball` 下载 `.tgz` 后, 先拿注册表声明的 `dist.integrity` (即 SRI 子资源完整性校验, 支持 `sha512`/`sha256`) 或回退 `dist.shasum` (SHA-1) 验真通过, 再在本地用 `computeSha256Hex` 算出要写进 Ruby 公式的 64 位 `sha256` 摘要。
4. **遇传播延迟与边缘 404 负缓存退避穿透重试, 超时直接报错不凑合**: 如果精确版本元数据或 `.tgz` 下载碰到 `404`、`408`、`429` 或 `5xx` 这类瞬态传播延迟, 默认每隔 `10` 秒 (`DEFAULT_RETRY_INTERVAL_MS = 10_000` ms) 重试一次, 直到最长 `420` 秒 (`DEFAULT_WAIT_TIMEOUT_MS = 420_000` ms) 上限 (工作流作业超时同步放宽至 `20` 分钟)。`.tgz` 第 2 次及以后重试时会自动附加 `_cb` 缓存穿透查询参数 (`appendCacheBuster`) 绕过边缘 404 负缓存 (若自定义镜像源以 `400`/`403`/`405` 拒绝未知查询参数则自动回退到裸链, 写入 Ruby 公式的 `url` 始终保持干净原始地址)。超时还看不到新版就显式抛错让工作流亮红灯提醒重试, 绝不静默拿旧版本敷衍过去 (除非人工显式传入 `--allow-stale` 放行旧版)。

## 5. 怎么把公式安全写进仓库并且不踩并发

同步逻辑统一收口在 [scripts/homebrew-formula.ts](../../scripts/homebrew-formula.ts), 提供四个子命令给本地维护者和 GitHub Actions 共用:

- `list`: 离线扫描工作区全部带 `bin` 的包, 列出符合条件 (`[eligible]`, 标注 `offline-bundle` 模式) 与被跳过 (`[skipped]`) 的包及原因;
- `generate`: 支持把单个或全部合格包的公式写到 `--out-dir <dir>/Formula/<name>.rb` (加 `--with-readme` 顺带生成 `Tap` 根目录的 `README.md`, `Tap` 即 Homebrew 的第三方配方仓库), 加上 `--from-local` 时可以不联网用全零占位 SHA-256 做离线预览 (`offline-bundle` 包指向对应 GitHub Release 资产 URL), 加上 `--verify-ruby` 会逐个调用 `ruby -c` 核验语法;
- `bundle`: 针对 `offline-bundle` 包 (`rim`) 在本地装配、审计并写出 `<formula>-homebrew-<version>.tar.gz` 与 `.sha256` (支持 `--from-local` + `--offline-workspace-deps` 零外网端到端自检);
- `sync`: 对 `npm-tarball` 包拉取验真 npm `.tgz`, 对 `offline-bundle` 包先查对应 GitHub Release 是否已挂载完整离线资产 (已有则直接下载验真 SHA-256 幂等复用, 避免无关包发版重复打包或覆盖不可变资产; 缺失时现场装配、纯 JS 审计并在非 `--dry-run` 时经 `GITHUB_TOKEN` 上传至 `uploads.github.com` 取得权威 `browser_download_url`, `Authorization` 凭据严格限定 GitHub API/Upload 域且永不外泄至下载重定向); 随后浅克隆目标 `Tap` 仓库 (`iyowei/homebrew-tap`, `--depth 1`), 更新受管公式, 只在 `git status --porcelain` 确实有变更时才以 `github-actions[bot]` 身份提交并推送, 无变化直接零提交退出。如果将来 `iyowei/homebrew-tap` 里还手工放了别的非本仓公式 (`hasForeignFormula`), 在同步全量工具时不会贸然覆盖根目录 `README.md` (除非显式传 `--with-readme`), 也支持 `--dry-run` 预览完整 `git diff` 而不上传资产也不推送, 所有异常日志都会把 `HOMEBREW_TAP_TOKEN` 与 `GITHUB_TOKEN` 脱敏成 `***`。

自动化触发入口是 [.github/workflows/homebrew-tap.yml](../../.github/workflows/homebrew-tap.yml), 守在 `CI & Release` 成功结束之后运行 (声明 `permissions: contents: write` 并注入内置 `GITHUB_TOKEN` 以向本仓 GitHub Release 挂载 `offline-bundle` 离线资产; 也支持手动 `workflow_dispatch` 指定 `dry_run` 或单个 `tool` 输入参数, 由工作流转换为 `--dry-run` / `--tool`), 具体操作步骤见 [npm 发布与新包首发操作指南](../releasing.md) §6。这条工作流里有三道特意加上的护栏:

- **显式检出 `main` 分支**: `workflow_run` 事件默认检出上下文未必对齐刚被发版流程推进的 `main` 最新提交, 必须显式指定 `actions/checkout` 的 `ref: main`, 才能拿到递增后的最新 `workspaceVersion`。
- **串行并发组防推送冲突**: 配置 `concurrency: { group: homebrew-tap-sync, cancel-in-progress: false }`, 连发两次版时第二个同步任务排队等前一个推完再开始, 不跟目标 `Tap` 仓库抢推送导致 non-fast-forward 拒收。
- **未配凭据优雅跳过**: 克隆/推送目标仓库需要在本仓 Secrets 里配好仅对 `iyowei/homebrew-tap` 有 `Contents: Read and write` 权限的 Fine-grained PAT (`HOMEBREW_TAP_TOKEN`, 细粒度个人访问令牌)。在刚建仓或 fork 仓库里还没配这个秘密变量时, 自动 `workflow_run` 会安全跳过 (`skip=true`) 不让正常 CI 变红; 只有人工手动点非 `dry_run` 同步时才强校验并报错提示。

## 6. 终端用户敲下升级或卸载时两边怎么对上号

公式推上 `iyowei/homebrew-tap` 只是完成了一半, 真正让人省心的是用户装好工具之后敲下 `<cli> update` 或 `<cli> uninstall` 也能无缝对接 Homebrew, 而不是误拿 `npm` 或 `bun` 去再装一份副本把 `PATH` 搞乱。

这套认主逻辑由内联在每个 CLI 里的共享引擎 `@iyowei/cli-updater` ([ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md)) 负责, 具体实现见 [packages/cli-updater/src/homebrew-origin.ts](../../packages/cli-updater/src/homebrew-origin.ts) 与 [packages/cli-updater/src/homebrew-flow.ts](../../packages/cli-updater/src/homebrew-flow.ts):

1. **按磁盘位置认 Cellar 与 `INSTALL_RECEIPT.json`, 不靠猜**: 检测器不看当前进程是用 Bun 还是 Node 跑的, 而是看真实包路径是否落在 Homebrew 的 `Cellar` (单个配方按版本存放安装的根目录) 之下, 涵盖 Apple Silicon `/opt/homebrew/Cellar`、Intel `/usr/local/Cellar`、Linuxbrew `/home/linuxbrew/.linuxbrew/Cellar`、`~/.linuxbrew/Cellar` 以及自定义 `HOMEBREW_CELLAR` / `HOMEBREW_PREFIX`。这里有一道专门防误判的闸门: 很多人是拿 `brew install node` 装完 Node 再跑 `npm install -g` 的, 此时包路径也会经过 `Cellar/node/<ver>/.../node_modules/`; 所以只要 `<formula>` 命中 `node`、`bun`、`nvm`、`fnm`、`volta`、`pnpm`、`yarn` (含带 `@<ver>` 后缀) 这类运行时 `keg` (某个 Homebrew 配方装出来的具体版本目录), 检测器即无条件放行给全局 npm/bun 分支 (对非运行时公式则另有 `libexec/lib/node_modules/` 路径守卫), 绝不张冠李戴。
2. **读取回执里的 `source.tap` 并做白名单防注入**: 确认为配方安装后, 会读该版本 keg 根目录下的官方回执 `INSTALL_RECEIPT.json` 取出 `source.tap` (例如 `iyowei/tap`), 拼出规范引用 `iyowei/tap/<formula>` (如果是官方核心源 `homebrew/core` 则简写为 `<formula>`)。传入 `brew upgrade`、`brew reinstall` 与 `brew uninstall` 之前, `formula` 和 `tap` 都必须通过严格的字符白名单正则校验, 彻底堵死旗标注入或 `..` 路径穿越, 并优先调用 `<prefix>/bin/brew` 且关进隔离空工作目录执行。
3. **升级后核验 `opt/<formula>` 真实生效版本**: Homebrew 这边有时候 `brew upgrade` 跑完返回退出码 `0`, 实际却因为本地 `Tap` 缓存还没拉到刚刚发出的新配方、或者用户环境变量设了 `HOMEBREW_NO_AUTO_UPDATE`, 导致装完还停在旧版本。`@iyowei/cli-updater` 不会盲信退出码, 而是去读 `<prefix>/opt/<formula>/libexec/package.json` 的真实 `version`: 如果发现远端有新版而本地版本根本没动, 会明确提醒 `Tap` 可能尚未刷新, 并给出 `brew update && brew upgrade <tap>/<formula>` 命令。收尾还会再扫一遍 `PATH`, 如果在 Homebrew 目录前面还遮着以前通过 `npm` 或一键脚本装的同名命令 (`warnIfHomebrewBinShadowed`), 当场提醒以免升级完敲命令跑的还是旧副本。
4. **卸载时先停守护、再卸公式、最后清配置**: 跑 `<cli> uninstall` 命中 Homebrew 来源时, `@iyowei/cli-updater` 照样严格遵循声明式钩子顺序: 先调工具专属钩子清理系统级资源 (比如 `fan` 先卸载 `LaunchDaemon`), 再执行 `brew uninstall <tap>/<formula>` 卸掉公式本体, 接着清理 `~/.config/<tool>` 标准配置 (除非传了 `--keep-config`), 最后复查 `PATH` 残影。

配方发现、Ruby 语法离线自证 (`ruby -c`)、纯 JS 离线捆绑包确定性 USTAR/PAX 打包、ELF/Mach-O/PE 原生二进制与安装脚本审计、GitHub Release 幂等资产复用与安全上传, 以及模拟 `/latest` 命中旧缓存、元数据锁定与 `tarballSettleMs` 缓冲、瞬态 404/503 重试、`_cb` 缓存穿透及严格镜像回退、超时失败与 `--allow-stale` 放行的全套契约均已在 [scripts/homebrew-formula.test.ts](../../scripts/homebrew-formula.test.ts)、[scripts/homebrew-offline-bundle.test.ts](../../scripts/homebrew-offline-bundle.test.ts) 与 [scripts/homebrew-github-release.test.ts](../../scripts/homebrew-github-release.test.ts) 纳入自动化测试。整条链跑通后, 仓里平时发一次普通的 `feat` 或 `fix` 提交, `npm` 发布与 `iyowei/homebrew-tap` 公式更新就能一次顺着发版流水线自动对齐, 从发包、同步配方到用户在终端敲下自更新, 彻底告别人工搬运版本号和 SHA-256。

---

## 修订记录

| 日期       | 修订                                                                                                                                                                                                                              |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-03 | 初稿: 轻量 npm tarball + `depends_on "bun"` 方案、自动准入发现、隔离 `libexec` 垫片、npm CDN 缓存绕过屏障、Tap 同步工作流与 `@iyowei/cli-updater` 对接设计                                                                        |
| 2026-12-03 | 加固 npm 传播屏障: 锁定已就绪元数据、元数据刚可见后缓冲 `5s` 防撞 `.tgz` 复制竞态、`.tgz` 重试附加 `_cb` 穿透边缘 404 负缓存并将默认超时放宽至 `420s`                                                                             |
| 2026-12-04 | 同步 `HOMEBREW_TOOL_CATALOG` 由 `tools.manifest.json` 经 `buildHomebrewCatalog()` 单源派生                                                                                                                                        |
| 2026-12-07 | 新增 `offline-bundle` 纯 JS 离线捆绑模式 (纳管 `rim` / `brew install iyowei/tap/rim`): 确定性 USTAR/PAX 打包、零原生二进制审计与 GitHub Release 幂等挂载                                                                          |
| 2026-12-07 | `offline-bundle` 支持 `nativeScopes` 分平台打包: 4 个目标平台各自产出独立捆绑包 (~8.5–9.1 MiB), 公式通过 `on_macos` / `on_linux` + `on_arm` / `on_intel` 仅下载本机资产并显式固定 `version` (覆盖 `watermark`), 本地 Tap 实测通过 |

## 相关

- 孪生分发与同步专篇: [跨平台统一安装器](unified-installer.md)、[工具清单与启动器单源流水线](tool-registry-and-launcher-pipeline.md)
- 架构决策记录: [ADR 0029](../adrs/0029-unified-installer-and-homebrew-distribution.md)、[ADR 0030](../adrs/0030-cli-updater-single-bundle-and-explicit-boundaries.md)、[ADR 0009](../adrs/0009-npm-distribution-form.md)、[ADR 0026](../../packages/fan/docs/adrs/0026-native-macos-c-helper.md)、[ADR 0027](../../packages/cli-updater/docs/adrs/0027-cli-updater-inline-isolated-engine.md)
- 治理与发布操作: [npm 发布与新包首发操作指南](../releasing.md)、[包分类与发布协议](package-classification.md)
- 源码与测试守门: [scripts/homebrew-formula.ts](../../scripts/homebrew-formula.ts)、[scripts/lib/homebrew-formula-core.ts](../../scripts/lib/homebrew-formula-core.ts)、[scripts/lib/homebrew-npm-fetch.ts](../../scripts/lib/homebrew-npm-fetch.ts)、[scripts/lib/homebrew-offline-bundle.ts](../../scripts/lib/homebrew-offline-bundle.ts)、[scripts/lib/homebrew-native-bundle.ts](../../scripts/lib/homebrew-native-bundle.ts)、[scripts/lib/homebrew-platform-assets.ts](../../scripts/lib/homebrew-platform-assets.ts)、[scripts/lib/homebrew-platform-spec.ts](../../scripts/lib/homebrew-platform-spec.ts)、[scripts/lib/homebrew-release-names.ts](../../scripts/lib/homebrew-release-names.ts)、[scripts/lib/homebrew-bundle-audit.ts](../../scripts/lib/homebrew-bundle-audit.ts)、[scripts/lib/homebrew-tar.ts](../../scripts/lib/homebrew-tar.ts)、[scripts/lib/homebrew-github-api.ts](../../scripts/lib/homebrew-github-api.ts)、[scripts/lib/homebrew-github-release.ts](../../scripts/lib/homebrew-github-release.ts)、[.github/workflows/homebrew-tap.yml](../../.github/workflows/homebrew-tap.yml)、[scripts/homebrew-formula.test.ts](../../scripts/homebrew-formula.test.ts)、[scripts/homebrew-offline-bundle.test.ts](../../scripts/homebrew-offline-bundle.test.ts)、[scripts/homebrew-native-bundle.test.ts](../../scripts/homebrew-native-bundle.test.ts)、[scripts/homebrew-github-release.test.ts](../../scripts/homebrew-github-release.test.ts)
