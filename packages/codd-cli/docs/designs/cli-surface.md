# codd CLI 命令面与交互契约

> **状态**: 已定稿 (Accepted)
> **日期**: 2026-11-19 (2026-12-08 演进同步: 无敏伴生锁 `<stem>.lock.json`、全局无敏 XDG 索引、`--global-only`、服务优先命名、无参智能探测与一次性凭据卡片, 见 [ADR 0041](../../../../docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md))
> **架构范式**: 对称双包 (`@iyowei/codd` 纯 API + 模板资产, `@iyowei/codd-cli` CLI 薄壳, 对齐 ADR 0010 / ADR 0019)
> **关联文档**: [codd 主包文档入口](../../../codd/docs/README.md) · [生成器与科学公式详解](../../../codd/docs/designs/generator-and-formulas.md) · [数据库迁移设计 (codd migrate)](../../../codd/docs/designs/migration.md) · [状态与凭据改造设计](../../../../docs/designs/db-state-and-credential-redesign.md)

## 命令面

```text
codd wizard                    打开 4 步交互式配置向导 (等效于 -i / --wizard, 默认在 cwd 保存 mongodb-<name>.json)
codd migrate [选项]            安全迁移任意形态 MongoDB 至目标实例 (支持 --from/--from-archive、--from-ssh/--to-ssh、--to <manifest|uri>、--from-db/--to-db/--map、--include/--exclude、-i/--wizard、--dry-run、--stream、--oplog、--drop、--strip-deprecated-index-options、--no-index-restore、--keep-archive、--post-backup、--tools、--yes、--json)
codd init                      在当前目录导出 deploy.schema.json、mongodb-2c2g.example.json 与 Git 友好 .gitignore (等效于 --init-schema; 加 --global-only 写全局 XDG 目录)
codd list                      只读盘点全局 XDG 索引中全部实例、伴生锁指纹、缺失文件与跨工具端口冲突 (同 ls; 支持 --local 仅查 cwd 与 --json)
codd lang [system|en|zh]       查看或独立持久化显示语言偏好 (默认 system 自动跟随操作系统语言)
codd update                    自动识别当前安装来源 (Homebrew / 一键脚本独立安装 / bun / npm / pnpm / yarn / volta) 升级到最新版 (支持 --check / --pm / --registry / --force / --verbose / --json)
codd uninstall                 彻底卸载 CLI 与默认配置目录 (支持 --dry-run / --keep-config / -y / --pm / --verbose / --json; 保留全局 XDG 数据目录)
codd [配置文件.json]            按指定清单编译部署包 (无参按 mongodb.json > 唯一 mongodb-*.json 智能探测; 裸名优先查 cwd 再回查全局索引)
codd -c, --config <路径>       显式指定 JSON 清单文件路径或全局索引裸名 (与位置参数互斥)
codd -o, --out <目录>          指定部署包输出目录 (缺省 <清单目录>/dist, --global-only 下为 <全局数据目录>/dist; 相对路径按 cwd 锚定)
codd --local                   限定 codd ls / list 仅扫描当前目录清单与伴生锁 (与 --global-only 互斥)
codd --global-only             零当前目录落盘模式: 锁文件存全局 XDG 状态目录, 清单与 dist/ 存全局 XDG 数据目录 (零 cwd 写入)
codd --rotate                  仅轮换业务库与备份账号密码 (保留指纹、root 与 keyFile, 一次性展示新凭据)
codd --rotate-all              轮换包括 root 与 keyFile 在内的全部凭证 (仅限全新部署前, 一次性展示新凭据)
codd --bootstrap               保留当前指纹并重出首次凭据与 .env.secrets / create-secret.sh (仅限尚未首次部署的实例; 与 --rotate* 互斥)
codd --new-fingerprint         重新生成 12 位十六进制唯一实例指纹 (同机并行部署新实例)
codd --dry-run                 只校验清单并预览公式推导结果, 零磁盘落盘、零凭据输出
codd --json                    以结构化 JSON 格式输出 (覆盖生成/预览/init/list/lang/update/uninstall/-V/-h 及错误载荷, 并禁用交互向导)
codd --lang <语言>             单次覆盖显示语言 (system | en | zh; 优先级高于 CODD_LANG / CLIS_LANG / ~/.config/codd/lang.json)
codd -- <文件路径>             终止旗标解析, 其后 token 按位置清单路径处理
codd -V, -v, --version         输出当前 @iyowei/codd-cli 版本号
codd -h, --help                输出帮助说明
```

### 参数解析规则 (`src/args.ts`)

- `lang` / `update` / `uninstall` / `migrate` 首位透传与帮助兼容: 首位出现子命令 (允许前置 `--lang` 与 `--json`) 时通过 `peelJsonFromSubArgs` 剥离 `--` 之前的 `--json`, 将其余参数原样透传给对应引擎解析; 非首位出现时, 若 `--` 前携带 `-h` / `--help` (如 `codd --help update`) 友好返回 `help: true` 并退出码 `0`, 否则抛出 `CliArgError` 提示正确用法并退出码 `1`。
- `init` (`--init-schema`)、`list` (`ls`)、`--local` 与 `--global-only` 互斥规则:
  - `--local` 与 `--global-only` 全局互斥;
  - `init` 允许与 `--global-only` / `--json` / `--lang` 组合; `list` 允许与 `--local` / `--json` / `--lang` 组合 (禁止与 `--global-only` 组合);
  - `init` 与 `list` 彼此互斥, 且均禁止与 `wizard` (`-i` / `--wizard`)、清单路径、`--dry-run`、`--out`、`--rotate` / `--rotate-all`、`--bootstrap`、`--new-fingerprint` 同时使用 (即便同时携带 `-h` / `--help` 或 `-V` / `--version` 亦以 `INVALID_ARGUMENT` 拒行); `--bootstrap` 与 `--rotate` / `--rotate-all` 互斥。
- `--json` 预嗅探与向导互斥: 入口预先提取 `--` 前是否包含 `--json` 以确保参数解析阶段的 `CliArgError` 也能输出结构化错误 JSON; 进入主流程后, 只要判定触发向导 (`opts.wizard` 或空白目录双流 TTY 无参启动) 且同时携带 `--json`, 立即抛出 `ConfigError` 拒行, 绝不进入交互式问答。
- `-c` / `--config` 与 `-o` / `--out` 必须携带非空且不以 `-` 开头的取值; 缺值、紧跟另一旗标或 `--config=`/`--out=` 空串均报错退 `1`。
- 遇到 `--` 后进入纯位置参数模式; 仅允许指定一份清单文件。
- **本地优先寻址、全局 XDG 状态/数据目录与无参智能探测 (`src/workspace.ts` & `src/cli-detect.ts`)**:
  - **全局无敏状态目录 (`stateDir`)**: 按 `CODD_STATE_HOME` > `CODD_HOME/state` > POSIX `$XDG_STATE_HOME/codd` (`~/.local/state/codd`) / Windows `%LOCALAPPDATA%\codd\state` 解析 (仅接受安全绝对路径, 拒相对路径与 Win32 设备路径), 持久化全局无敏索引 `index.json` 及 `--global-only` 伴生锁 (`instances/<fingerprint>.lock.json`);
  - **全局数据目录 (`dataDir`)**: 按 `CODD_HOME` > POSIX `$XDG_DATA_HOME/codd` (`~/.local/share/codd`) / Windows `%LOCALAPPDATA%\codd` 解析, 供 `codd init --global-only`、向导 `--global-only` 清单落盘与 `--global-only` 默认 `dist/` 输出使用; 二者均与 `~/.config/codd/` 配置目录物理隔离以防 `codd uninstall` 误删生产索引与产物。
  - **显式清单寻址**: 含路径分隔符或显式 `./`/`../` 直接按自身路径定位; 裸名 (如 `mongodb-shared` 或 `mongodb-shared.json`) 优先匹配 `cwd` 中的常规文件, 未命中时再回查全局 `index.json` 中已登记的绝对路径 (含全局数据目录下的清单)。
  - **无参智能探测**: 未传清单路径时, 在扫描目录 (常规为 `cwd`, `--global-only` 为全局数据目录) 经 `lstatSync` 跳过符号链接并严格排除 `*.lock.json`、`*.schema.json`、`*.example.json`:
    1. 精确命中 `mongodb.json` 则直接选用;
    2. 扫描 `mongodb-*.json`: 唯一命中时自动选用并打印提示; 命中多个时, TTY 模式提供方向键选择列表, 非 TTY 或 `--json` 模式返回结构化错误 `AMBIGUOUS_MANIFEST` (退出码 `1`) 并列出候选路径;
    3. 均未命中时, 双流 TTY 且无 `--json` 自动启动向导 (`wizard`), 非 TTY / `--json` 报错提示运行 `codd init` 或显式传入路径。

## 4 步交互式向导 (`src/wizard.ts` & `src/ui/`)

向导分 4 个有序步骤收集最小必要信息, 并实时校验与展示公式卡片:

1. **拓扑与实例标识名**: 选择 `single` / `replica-set` / `k8s-single` / `k8s-rs`, 填写合规 DNS-1123 标签实例标识名 (`<= 32` 字符, 默认中性词 `shared`) 与监听端口 (交互向导动态推荐数根为 `3 / 6 / 9` 的 5 位安全端口, 同时基于全局索引及同机 `redd` 索引做宿主机+端口冲突预警)。
2. **硬件与负载**: 选用预设 (`2c2g` / `4c8g` / `8c16g`) 或自定义 CPU/内存/磁盘与负载特征 (`balanced` / `write-heavy` / `read-heavy`), 立即调用 `computeSizing()` 渲染参数配比卡片。
3. **业务库与最小权限账号**: 明确标注此处仅配置业务应用专用的最小权限 `readWrite` 访问账号 (集群管理员 `root` 与运维备份账号 `backup` 由 `codd` 自动生成高强度随机口令并仅在首次/轮换时一次性输出), 以 `db:user` 逗号分隔格式录入业务库, 禁止系统保留库 (`admin` / `local` / `config`) 与重复库名。
4. **目标位置与落盘 (`src/wizard-manifest-save.ts`)**:
   - Podman 拓扑依次收集节点操作系统 (`linux` / `macos`)、绑定 IP、可选 SSH 目标 (支持离线解析 `~/.ssh/config` 别名或 `user@host` 自动推导目标主机用户名) 与安全绝对备份目录 (禁止 `..` 与 Shell 元字符, 拦截系统核心目录黑名单);
   - K8s 拓扑收集合规 DNS 标签 Namespace 与可选 StorageClass;
   - **服务优先默认命名与 4 级同名冲突推导**: 默认文件名按 `mongodb-<name>.json` 推导 (含 `mongo` / `mongodb` / `mongo-*` / `mongodb-*` 前缀去重); 未传 `--global-only` 时默认保存在当前目录 (传 `--global-only` 时写入全局数据目录)。目标文件已存在时只读解析既有清单并提供双分支:
     - **原地更新已有实例 (保留指纹)**: 覆盖同名清单并复用既有 `<stem>.lock.json` 的指纹与线上凭据;
     - **新建独立实例**: 自动按 4 级语义推导新默认文件名 (`宿主机/Namespace 不同` -> `内存配额不同` -> `负载特征不同` -> `递增编号 -2/-3...`), 经 `.json` 自动补全确认与软链守卫后原子落盘。`--dry-run` 下跳过保存清单且零磁盘写入。

### 终端交互与降级纪律

- **宽字符与零宽字符**: `charWidth` 对 CJK / Emoji 计 2 列, 对 `\p{Mn}` 组合标记、变体选择符与零宽控制符计 0 列; `ui/widgets.ts` 与 `ui/outcome-widgets.ts` (一次性凭据卡片与后续步骤视图, 纯文本回退 `formatEphemeralCredentialsCard` 严格 `<= 80` 列) 统一按 `\r?\n` 拆行并按可见列宽折行, 同时对口令、`keyFile`、URI 与 Shell 命令保留独立无右框行确保终端安全复制。
- **色彩主题与双流降级**: 支持 `CODD_THEME=light|dark` (回退 `COLORFGBG`, 默认深色); `Apple_Terminal` 降级 256 色; `stdout` 与 `stderr` 独立判定 `isTTY`, `NO_COLOR` 或 `TERM=dumb` 严格零 ANSI 纯文本。
- **信号与异常清理**: Raw mode 全程监听 `stdin` 的 `end`/`close` 与 `stdout` 的 `resize`, 任一退出/取消 (`Ctrl+C`) 路径恢复终端并抛 `PromptCancelledError` 收口为退出码 `130`。

## 结构化 JSON 输出规格 (`--json`)

携带 `--json` 时禁止交互提问与终端彩色排版, 成功载荷输出至 `stdout` (2 空格缩进), 错误与取消载荷输出至 `stderr` (`cli.ts` & `cli-views.ts`):

- **部署包生成与预览 (`generateBundle` JSON 输出)**:
  `{ ok: true, dryRun, tool, mode, name, deployId, fingerprint, lockFile, globalIndexFile, sizing, bundleDirs, backupDirs, ephemeralCredentials?, warnings, nextSteps }`
  其中 `ephemeralCredentials` 仅在首次建库、增量新增业务库、`--rotate` 或 `--rotate-all` 真正生成新口令且非 `--dry-run` 时出现 (`{ tool, reason, generatedAt, system, apps, keyFile? }`), 二次无敏更新与 `--dry-run` 严格省略该字段; `warnings` 与 `nextSteps` 均由引擎按当前 `locale` 原生输出双语, 退出码 `0`。
- **`codd init --json`**: 向 `stdout` 输出 `{ ok: true, scope, workDir, schemaFile, sampleFile, sampleCreated, gitignoreFile, gitignoreCreated }`, 退 `0`。
- **`codd list --json` / `codd ls --json`**: 只读扫描全局索引 (或 `--local` 扫描 `cwd`) 后向 `stdout` 输出 `{ ok: true, scope, stateDir, indexFile, workDir, instances, conflicts }` (`instances` 含 `status` / `tool` / `storage` / `deployId?` / `manifestFile?` / `manifestPath` / `lockPath?` / `mode?` / `name?` / `fingerprint?` / `endpoints` / `updatedAt?` / `error?`, 零口令字段), 退 `0`。
- **`codd migrate --json`**: 进度日志写入 `stderr`, 成功载荷写入 `stdout`: `{ ok: true, dryRun, preflight, transfers, crossVersionWarnings, reconciled, postBackup?, preservedArchives, warnings, durationMs }` (全部 URI 凭据强制打码 `[**REDACTED**]`), 退 `0`; `codd migrate --help --json` 返回 `{ ok: true, help }`; 失败与取消向 `stderr` 输出 `{ ok: false, error: { code, message } }` (`CANCELLED` 退 `130`, 其余退 `1`)。
- **`--version --json` / `--help --json` / `lang` / `update` / `uninstall`**: 对齐跨 CLI 统一信封契约 ([ADR 0028](../../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md))。
- **错误与取消载荷**: `{ ok: false, error: { code, message } }` 输出至 `stderr` (`CliArgError` -> `INVALID_ARGUMENT`, 多候选无参探测 -> `AMBIGUOUS_MANIFEST`, `ConfigError` -> `CONFIG_ERROR`, 取消 -> `CANCELLED` 退 `130`, 其余 -> `CODD_ERROR` 退 `1`)。

## 退出码

| 退出码 | 含义                                                                                                                                    |
| ------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| `0`    | 成功完成 (`--help`、`--version`、`init`、`list`、`--dry-run`、`lang`、`update`、`uninstall`、正常生成部署包)                            |
| `1`    | 任一错误 (参数解析错误、清单校验/注入拦截、`AMBIGUOUS_MANIFEST`、`wizard --json` 拒行、`update`/`uninstall` 失败、伴生锁损坏、I/O 失败) |
| `130`  | 交互向导被用户取消 (`Ctrl+C` 或 stdin 提前关闭; `--json` 下对应输出 `CANCELLED` 错误载荷)                                               |

## 环境变量

- `CODD_STATE_HOME`: 覆盖全局 XDG 非敏感状态目录 (保存全局无敏 `index.json` 与 `--global-only` 伴生锁 `instances/<fingerprint>.lock.json`; 仅接受安全绝对路径; 默认依次回退 `CODD_HOME/state` > POSIX `$XDG_STATE_HOME/codd` 或 `~/.local/state/codd` / Windows `%LOCALAPPDATA%\codd\state`)。
- `CODD_HOME`: 覆盖全局 XDG 数据目录 (`init --global-only`、`--global-only` 默认 `dist/` 与向导落盘目录; 仅接受安全绝对路径; POSIX 默认 `$XDG_DATA_HOME/codd` 或 `~/.local/share/codd`, Windows 默认 `%LOCALAPPDATA%\codd`; 未设 `CODD_STATE_HOME` 时状态目录同步派生为 `$CODD_HOME/state`)。
- `CODD_FROM_PASSWORD` / `CODD_TO_PASSWORD`: `codd migrate` 源端与目标端密码环境变量 (严禁经命令行参数或 URI 内联明文传密)。
- `CODD_LANG` / `CLIS_LANG`: 覆盖显示语言偏好 (`system` / `en` / `zh`, 优先级次于显式 `--lang`, 高于 `~/.config/codd/lang.json`)。
- `CODD_THEME`: 显式指定 `light` 或 `dark` 切换浅色/深色终端配色主题 (未设置时自动参考 `COLORFGBG`, 默认深色)。
- `NO_COLOR` / `TERM=dumb`: 禁用终端 ANSI 颜色转义 (`stdout` 与 `stderr` 同时各自独立判定 `isTTY`)。
- `CODD_TEMPLATE_DIR`: 覆盖内置 `assets/template/` 模板根目录的自定义路径。
- `CODD_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: `codd update` 在未传 `--registry` 时按优先级采用的 npm 注册表地址。

## 无敏伴生锁 (`<stem>.lock.json`) 与全局索引契约

- **本地伴生无敏锁 (`<manifestDir>/<stem>.lock.json`, `0644`)**: 与清单文件 1:1 绑定 (可安全提交 Git), 仅记录 `schemaVersion: 2`、`tool: "codd"`、`fingerprint`、`mode`、`name`、`targets`、系统账号名 (`rootUsername`/`backupUsername`) 与 `provisionedApps` 列表; 写入前强制经过 `@iyowei/db-state` `assertNoSensitiveKeys()` 红线检查, 损坏 JSON 或夹带敏感键一律抛 `ConfigError` 拒载。
- **全局无敏 XDG 索引 (`$CODD_STATE_HOME/index.json` / `~/.local/state/codd/index.json`)**: 每次正式编译在排他文件锁内自动登记实例路径、伴生锁路径、指纹与目标宿主机/端口, 支撑跨目录 `codd ls`、裸名重跑与跨 `codd`/`redd` 宿主机+端口冲突预警; 同样受 `assertNoSensitiveKeys()` 保护。传 `--global-only` 时锁文件落盘于 `$CODD_STATE_HOME/instances/<fingerprint>.lock.json`, `dist/` 落盘于全局数据目录, `cwd` 零写入。
- **运行期凭据物理拆分**: 本地彻底移除 `.codd-state/` 与 `*.credentials.txt`。Podman `.env` 纯无敏可随时覆写, `0600` `.env.secrets` 仅在首次建库、`--bootstrap` (仅限尚未首次部署的实例, 保留指纹) 或 `--new-fingerprint` 产出并由服务器长期持有; 纯非敏感二次更新若检测到旧 `dist/` 仍含常规 `.env.secrets` / `create-secret.sh`, 会原样保留并提示首次上传 / 线上清理 (防部署前改配置作废已存口令), 增量新增业务库或 `--rotate`/`--rotate-all` 则移除已过期的旧凭据文件并告警指引 `--bootstrap`, 仅按需在终端一次性展示 `ephemeralCredentials` 并提供 `make add-extra-app` / `make apply-secrets` (stdin) 或 K8s `patch-secret-apps.sh` 安全引导。
- **`codd init` / `--init-schema`**: 默认在 `cwd` (传 `--global-only` 在全局数据目录) 经符号链接预检后写入 `deploy.schema.json`、`mongodb-2c2g.example.json` (已存在不覆盖) 与仅含 `dist/` + `.env.secrets` 的 `.gitignore`。

## 双运行时与产物自证规则

1. **五文件单源生成与入口分工**:
   - `bin/codd.mjs`: npm / bun / pnpm / yarn 唯一分发目标 (`package.json` `bin.codd`), shebang 固定 `#!/usr/bin/env node`;
   - `bin/codd`、`bin/codd.cmd` (源码直连辅助启动器, 不进 npm `files` 白名单)、`bin/codd.d.mts` 与 `bin/bunfig.toml`: 全套启动器均由仓库根 `scripts/generate-launchers.ts` 按单源模板生成并受 `lint:cli` 漂移校验, 且在 `package.json` 通过 `"clisLauncher": { "sourceFallback": false }` 声明仅认构建产物。
2. **工作目录隔离 (`bin/bunfig.toml`)**:
   - 独立极简配置仅含 `env = false` 与 `preload = []`, 彻底解耦模板资产目录, 防止调用方目录中损坏的 `bunfig.toml` 或 `.env` 干扰启动; 缺失该文件时 `bin/codd.mjs` 直接拒绝执行。
3. **运行时解析与防劫持**:
   - 按 PATH 绝对目录解析运行时 (跳过空与相对条目, 杜绝 Windows/POSIX 当前目录同名可执行文件劫持);
   - Bun 优先, Node 回退且硬性要求 Node `>= 22.18.0`; Windows `bin/codd.cmd` 仅在成功命中 Bun 后同时置位 `IS_BUN=1` 与 `CLIS_BUN_ISOLATED=1`, 不污染 Node 回退;
   - 若当前进程已是最终运行时, `bin/codd.mjs` 在完成自证后直接同进程 `import()` 加载 `dist/cli.js`, 消除双重子进程派生。
4. **构建与发布自证闸门**:
   - 产物 `dist/cli.js` 在执行前必须与 `dist/manifest.json` (`schemaVersion: 1`, `cliSha256`) SHA-256 校验一致, 不符即拒收;
   - `bun run build` 先经 `scripts/sync-assets.ts` 从 `@iyowei/codd` 同步 `assets/template/` 与 `assets/manifest.json`, 再打包 `dist/cli.js` 并落盘 `dist/manifest.json`, 保证发包后 100% 自包含、零外部运行时依赖;
   - `bun run verify:release` 校验干净检出、commit 对账、产物 SHA-256、资产清单完整且零不可发隐藏名, 以及 `npm pack` 实际文件清单与动态白名单集合完全相等。
