# redd CLI 契约与交付规格

> **状态**: 已定稿 (Accepted)
> **日期**: 2026-12-07 (2026-12-08 演进同步: 无敏伴生锁 `<stem>.lock.json`、全局无敏 XDG 索引、`--global-only`、服务优先命名、无参智能探测与一次性凭据卡片, 见 [ADR 0041](../../../../docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md))
> **架构范式**: 对称双包 (`@iyowei/redd` 纯 API + 模板资产, `@iyowei/redd-cli` CLI 薄壳, 对齐 ADR 0010 / ADR 0019 / ADR 0028 / ADR 0031)
> **关联文档**: [redd 主包文档入口](../../../redd/docs/README.md) · [生成器与科学公式详解](../../../redd/docs/designs/generator-and-formulas.md) · [状态与凭据改造设计](../../../../docs/designs/db-state-and-credential-redesign.md)

## 命令面与输入配置

### 命令与旗标总览

```text
redd wizard [配置文件.json]    打开 4 步交互式配置向导 (等效于 -i / --wizard, 默认在 cwd 保存 redis-<name>.json)
redd init                      在当前目录导出 deploy.schema.json、redis-1c2g.example.json 与 Git 友好 .gitignore (等效于 --init-schema; 加 --global-only 写全局 XDG 目录)
redd list                      只读盘点全局 XDG 索引中全部实例、伴生锁指纹、缺失文件与跨工具端口冲突 (同 ls; 支持 --local 仅查 cwd 与 --json)
redd lang [system|en|zh]       查看或独立持久化显示语言偏好 (默认 system 自动跟随操作系统语言)
redd update                    自动识别当前安装来源 (Homebrew / 一键脚本独立安装 / bun / npm / pnpm / yarn / volta) 升级到最新版 (支持 --check / --pm / --registry / --force / --verbose / --json)
redd uninstall                 彻底卸载 CLI 与默认配置目录 (支持 --dry-run / --keep-config / -y / --pm / --verbose / --json; 保留全局 XDG 数据目录)
redd [配置文件.json]           按指定清单编译部署包 (无参按 redis.json > 唯一 redis-*.json 智能探测; 裸名优先查 cwd 再回查全局索引)
redd -c, --config <路径>       显式指定 JSON 清单文件路径或全局索引裸名 (与位置参数互斥)
redd -o, --out <目录>          指定部署包输出目录 (缺省 <清单目录>/dist, --global-only 下为 <全局数据目录>/dist; 相对路径按 cwd 锚定)
redd --local                   限定 redd ls / list 仅扫描当前目录清单与伴生锁 (与 --global-only 互斥)
redd --global-only             零当前目录落盘模式: 锁文件存全局 XDG 状态目录, 清单与 dist/ 存全局 XDG 数据目录 (零 cwd 写入)
redd --rotate                  轮换业务、备份与探活 ACL 密码 (保留指纹与 admin/repl/sentinel 密码, 一次性展示新凭据)
redd --rotate-all              轮换含 admin/repl/sentinel 在内的全部凭证 (仅限全新部署前, 一次性展示新凭据)
redd --bootstrap               保留当前指纹并重出首次凭据与 .env.secrets / create-secret.sh (仅限尚未首次部署的实例; 与 --rotate* 互斥)
redd --new-fingerprint         重新生成 12 位十六进制唯一实例指纹 (同机并行部署新实例)
redd --dry-run                 只校验清单并预览公式推导结果, 零磁盘落盘、零凭据输出
redd --json                    以结构化 JSON 格式输出 (覆盖生成/预览/init/list/lang/update/uninstall/-V/-h 及错误载荷, 并禁用交互向导)
redd --lang <语言>             单次覆盖显示语言 (system | en | zh; 优先级高于 REDD_LANG / CLIS_LANG / 工具独立 lang.json)
redd -- <文件路径>             终止旗标解析, 后续参数按位置清单路径处理
redd -V, -v, --version         输出当前 @iyowei/redd-cli 版本号
redd -h, --help                输出帮助说明
```

### 参数解析规则

命令行参数解析与模式互斥校验由 `src/args.ts` 实现:

- **`lang` / `update` / `uninstall` 首位透传与非首位处理**: `extractLeadingLang` 仅允许在首位子命令前出现 `--lang` 与 `--json`。首个非前置参数命中 `lang`、`update` 或 `uninstall` 时, 解析器通过 `peelJsonFromSubArgs` 剥离 `--` 之前的 `--json`, 将剩余参数原样透传给 `@iyowei/cli-i18n` 或 `@iyowei/cli-updater` 独立解析。非首位出现时, 仅当 `--` 前带有 `-h` / `--help` 且无领域旗标时返回 `help: true` 退 `0`, 否则抛 `CliArgError` 退 `1`。
- **`init`、`list`、`--local` 与 `--global-only` 互斥规则**:
  - `--local` 与 `--global-only` 全局互斥;
  - `init` 允许与 `--global-only` / `--json` / `--lang` 组合; `list` (`ls`) 允许与 `--local` / `--json` / `--lang` 组合 (禁止与 `--global-only` 组合);
  - `init` 与 `list` 彼此互斥, 且均禁止与 `wizard` (`-i` / `--wizard`)、清单路径、`--dry-run`、`-o` / `--out`、`--rotate` / `--rotate-all`、`--bootstrap`、`--new-fingerprint` 共存 (优先级高于 `-h` / `-V`, 直接以 `INVALID_ARGUMENT` 拒行); `--bootstrap` 与 `--rotate` / `--rotate-all` 互斥。
- **优先级、取值旗标与 `--` 终止符**: `--version` 优先于 `--help`; `--rotate-all` 优先于 `--rotate`; 空格分隔的 `-c`/`-o`/`--lang` 拒绝缺值、纯空白或 `-` 开头; 仅允许指定一份清单; 入口先经 `detectRawJson` 预嗅探 `--` 前的 `--json`。
- **本地优先寻址、全局 XDG 状态/数据目录与无参智能探测 (`src/workspace.ts` & `src/cli-detect.ts`)**:
  - **全局无敏状态目录 (`stateDir`)**: 按 `REDD_STATE_HOME` > `REDD_HOME/state` > POSIX `$XDG_STATE_HOME/redd` (`~/.local/state/redd`) / Windows `%LOCALAPPDATA%\redd\state` 解析 (仅接受安全绝对路径), 持久化全局无敏索引 `index.json` 及 `--global-only` 伴生锁 (`instances/<fingerprint>.lock.json`);
  - **全局数据目录 (`dataDir`)**: 按 `REDD_HOME` > POSIX `$XDG_DATA_HOME/redd` (`~/.local/share/redd`) / Windows `%LOCALAPPDATA%\redd` 解析, 供 `redd init --global-only`、向导 `--global-only` 清单落盘与 `--global-only` 默认 `dist/` 输出使用; 二者均与 `~/.config/redd/` 配置目录物理隔离以防 `redd uninstall` 误删索引与产物。
  - **显式清单寻址**: 绝对路径或 `./` / `../` 直接定位; 裸名 (如 `redis-shared` / `redis-shared.json`) 优先匹配 `cwd` 常规文件, 未命中时自动回查全局 `index.json` 已登记的绝对路径。
  - **无参智能探测**: 未传清单路径时, 在扫描目录 (常规为 `cwd`, `--global-only` 为全局数据目录) 跳过符号链接与 `*.lock.json`/`*.schema.json`/`*.example.json`:
    1. 精确命中 `redis.json` 直接选用;
    2. 扫描 `redis-*.json`: 唯一命中自动选用; 多个候选在 TTY 下交互选择, 非 TTY 或 `--json` 返回 `AMBIGUOUS_MANIFEST` (退出码 `1`) 并列出全部候选路径;
    3. 均未命中时, 双流 TTY 且无 `--json` 自动启动向导 (`wizard`), 非 TTY / `--json` 报 `CONFIG_ERROR` 退 `1`。

### 环境变量

- `REDD_STATE_HOME`: 覆盖全局 XDG 非敏感状态目录 (保存全局无敏 `index.json` 与 `--global-only` 伴生锁 `instances/<fingerprint>.lock.json`; 仅接受安全绝对路径; 默认依次回退 `REDD_HOME/state` > POSIX `$XDG_STATE_HOME/redd` 或 `~/.local/state/redd` / Windows `%LOCALAPPDATA%\redd\state`)。
- `REDD_HOME`: 覆盖全局 XDG 数据目录 (`init --global-only`、`--global-only` 默认 `dist/` 与向导落盘目录; 仅接受安全绝对路径; POSIX 默认 `$XDG_DATA_HOME/redd` 或 `~/.local/share/redd`, Windows 默认 `%LOCALAPPDATA%\redd`; 未设 `REDD_STATE_HOME` 时状态目录同步派生为 `$REDD_HOME/state`)。
- `REDD_LANG` / `CLIS_LANG`: 覆盖显示语言偏好 (`system` / `en` / `zh`, 优先级 `--lang` > `REDD_LANG` > `CLIS_LANG` > 持久化 `lang.json` > 系统语言)。
- `REDD_THEME` / `COLORFGBG`: 切换终端浅色/深色主题, 默认 `dark`。
- `NO_COLOR` / `TERM=dumb`: `NO_COLOR` 禁用 ANSI 色彩; `TERM=dumb` 同时关闭色彩并降级向导为非交互行队列问答; `stdout` 与 `stderr` 各自独立判定 `isTTY`。
- `REDD_TEMPLATE_DIR`: 覆盖内置 `assets/template/` 模板根目录。
- `REDD_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`: `redd update` 未传 `--registry` 时的注册表地址优先级。
- `REDD_INSTALLER_URL`: 一键安装封装脚本 `install.sh` / `install.ps1` 覆盖主安装脚本地址。

## 交互与终端契约

### 全局终端纪律与降级约束

终端渲染、色彩降级与按键会话原语集中实现于 `src/ui/`:

- **宽字符、零宽字符与折行防撑裂**: `charWidth` (`@iyowei/cli-tty`) 对宽字符计 2 列、组合标记与控制符计 0 列; `ui/widgets.ts` 与 `ui/outcome-widgets.ts` (一次性凭据卡片与后续执行步骤视图, 底层纯文本回退 `formatEphemeralCredentialsCard` 严格 `<= 80` 列) 剥除 ANSI、双向符与控制符后按可见列宽折行, 同时对口令、URI 与 Shell 命令保持独立无右框行以便终端干净复制。
- **双流独立 `isTTY`、`NO_COLOR` 与 `TERM=dumb` 降级**: `stdout` 与 `stderr` 各自独立判定 `isTTY`; `TERM=dumb` 或非 TTY 管道自动降级为 `createLineQueueReader` 行队列问答, 遇 EOF 或 `SIGINT` 抛 `PromptCancelledError` 退 `130`。
- **Raw-Mode 键盘操作与信号收口**: `withRawModeSession` 托管单选、确认、文本输入与 `resize` 防抖; `Ctrl+C` / `Ctrl+D` / `SIGINT` 恢复光标并退 `130`; `SIGTERM` / `SIGHUP` 恢复终端后向自身重发原信号 (重发失败分别回退 `143` / `129`)。

### 清单配置 4 步向导

交互式向导由 `src/wizard.ts`、`src/wizard-steps.ts` 与 `src/wizard-manifest-save.ts` 编排:

1. **拓扑、实例标识名与安全端口**:
   - 选择 `single` / `sentinel` / `k8s-single` / `k8s-sentinel`;
   - 填写合规 DNS-1123 标签实例标识名 (`<= 32` 字符, 默认中性词 `shared`);
   - 填写 `1024-65535` 监听端口 (`recommendSafePort()` 动态推荐数根 `{3, 6, 9}` 5 位安全端口, 哨兵模式拦截默认 Sentinel 端口 `26479`, 同时基于全局索引及同机 `codd` 索引提示宿主机+端口与 `sentinelPort` 冲突预警)。
2. **硬件规格、负载与持久化**:
   - 选择预设 (`1c2g` / `2c4g` / `4c8g`) 或自定义硬件 (`HARDWARE_BOUNDS`), 选择负载 (`cache` / `balanced` / `write-heavy` / `read-heavy`) 与持久化模式 (`memory-only` / `aof` / `rdb` / `hybrid`), 立即调用 `computeSizing()` 渲染公式卡片。
3. **业务最小权限 ACL 账号**:
   - 配置业务应用最小权限 ACL 账号 (`role:user[:keyPrefix]`, 默认 `app:appuser:app:`), 拦截系统保留账号与重复角色/用户名; 系统账号口令由 `redd` 自动生成并仅在首次/轮换时一次性输出。
4. **目标位置、兜底校验与服务优先落盘 (`src/wizard-manifest-save.ts`)**:
   - Podman / Docker 依次收集节点 OS (`linux` / `macos` / `windows`)、绑定 IPv4、可选 SSH 目标 (支持离线解析 `~/.ssh/config` 别名或 `user@host` 推导目标主机用户名) 与安全绝对备份目录; K8s 收集 Namespace 与按需 `StorageClass`;
   - **服务优先默认命名与 4 级同名冲突推导**: 默认文件名按 `redis-<name>.json` 推导 (含 `redis` / `redis-*` 前缀去重); 未传 `--global-only` 默认保存到当前目录 (传 `--global-only` 保存到全局数据目录)。目标文件已存在时只读解析既有清单并提供双分支:
     - **原地更新已有实例 (保留指纹)**: 覆盖同名清单并复用既有 `<stem>.lock.json` 指纹与线上凭据;
     - **新建独立实例**: 按 4 级语义推导新默认文件名 (`宿主机/Namespace 不同` -> `内存配额不同` -> `负载特征不同` -> `递增编号 -2/-3...`), 经 `.json` 自动补全、软链守卫 `assertSafeManifestSavePath` 与原子落盘 `writeManifestAtomic` 写出。`--dry-run` 下跳过保存清单且零写盘。

## 输出与退出码

### 结构化 JSON 输出规格

携带 `--json` 时禁止交互问答与彩色排版: 成功载荷以 2 空格缩进输出至 `stdout`, 错误与取消载荷输出至 `stderr` (`src/cli.ts` & `src/cli-views.ts`):

- **部署包生成与预览**:
  `{ ok: true, dryRun, tool, mode, name, deployId, persistence, fingerprint, lockFile, globalIndexFile, sizing, bundleDirs, backupDirs, ephemeralCredentials?, warnings, nextSteps }`
  其中 `ephemeralCredentials` 仅在首次建库、增量新增业务账号、`--rotate` 或 `--rotate-all` 真正生成新口令且非 `--dry-run` 时出现 (`single`/`k8s-single` 仅含 `admin`/`backup`/`probe` 三组系统账号; `sentinel`/`k8s-sentinel` 含全 5 组系统账号), 二次无敏更新与 `--dry-run` 严格省略该字段; `warnings` 与 `nextSteps` 均由引擎按当前 `locale` 原生输出双语, 退出码 `0`。
- **`redd init --json`**: 输出 `{ ok: true, scope, workDir, schemaFile, sampleFile, sampleCreated, gitignoreFile, gitignoreCreated }`, 退 `0`。
- **`redd list --json` / `redd ls --json`**: 输出 `{ ok: true, scope, stateDir, indexFile, workDir, instances, conflicts }` (`instances` 含 `status` / `tool` / `storage` / `deployId?` / `manifestFile?` / `manifestPath` / `lockPath?` / `mode?` / `name?` / `fingerprint?` / `endpoints` / `updatedAt?` / `error?`, 零口令字段), 退 `0`。
- **`--version --json` / `--help --json` / `lang` / `update` / `uninstall`**: 对齐跨 CLI 统一信封契约 ([ADR 0028](../../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md))。
- **统一错误与取消载荷 (`stderr` `{ ok: false, error: { code, message } }`)**:
  - `CliArgError` -> `INVALID_ARGUMENT` (退 `1`);
  - 无参多候选探测 -> `AMBIGUOUS_MANIFEST` (退 `1`);
  - `ConfigError` 与 `wizard --json` 拒行 -> `CONFIG_ERROR` (退 `1`);
  - 其余异常 (`SizingError`、`TemplateRenderError`、I/O 错误) -> `REDD_ERROR` (退 `1`);
  - `PromptCancelledError` -> `CANCELLED` (退 `130`)。

### 进程退出码

| 退出码        | 含义                                                                                                                                                              |
| ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `0`           | 成功完成 (`--help`、`--version`、`init`、`list`、`--dry-run`、`lang`、`update`、`uninstall`、正常生成部署包)                                                      |
| `1`           | 任一错误 (参数错、清单校验/注入拦截、`AMBIGUOUS_MANIFEST`、`SizingError`、`wizard --json` 拒行、`update` / `uninstall` 失败、伴生锁损坏、模板缺失、软链或 I/O 错) |
| `130`         | 交互向导被用户取消 (`Ctrl+C`、`Ctrl+D`、`SIGINT` 或 `stdin` EOF; `--json` 对应输出 `CANCELLED`)                                                                   |
| `143` / `129` | 信号回退退出码: Raw-Mode 会话收到 `SIGTERM` / `SIGHUP` 重发原信号失败时的回退退出码                                                                               |

## 文件落盘与无敏状态契约

### 初始化文件落盘守卫

执行 `redd init` (`--init-schema`) 向目标目录 (默认 `cwd`, 传 `--global-only` 时为全局 XDG 数据目录) 导出脚手架文件时, 由 `src/cli-init.ts` 实施软链预检与安全落盘:

- 落盘前先对 `deploy.schema.json`、`redis-1c2g.example.json` 与 `.gitignore` 执行 `lstatSync` 符号链接与非普通文件拒写预检;
- `deploy.schema.json` 每次原子覆盖更新; `redis-1c2g.example.json` 已存在则跳过覆盖 (`sampleCreated: false`);
- `.gitignore` 已存在则跳过并提醒核对 `dist/` 与 `.env.secrets` 忽略规则; 不存在则排他创建仅含 `dist/` 与 `.env.secrets` (清单一律可安全入库)。

### 无敏伴生锁 (`<stem>.lock.json`) 与全局 XDG 索引

- **本地伴生无敏锁 (`<manifestDir>/<stem>.lock.json`, `0644`)**: 与清单 1:1 绑定, 仅记录 `schemaVersion: 2`、`tool: "redd"`、`fingerprint`、`mode`、`name`、`targets`、系统 ACL 用户名与 `provisionedApps` 列表; 经 `@iyowei/db-state` `assertSafeStateFile`、`withStateLock` 与 `assertNoSensitiveKeys()` 守卫原子落盘, 损坏或夹带敏感键直接抛 `ConfigError` 拒载; `--dry-run` 不加锁且零写盘。
- **全局无敏 XDG 索引 (`$REDD_STATE_HOME/index.json` / `~/.local/state/redd/index.json`)**: 每次正式编译自动登记无敏实例元数据, 支撑 `redd ls` 全局盘点、裸名查找与跨 `redd`/`codd` 宿主机+端口/`sentinelPort` 冲突预警。传 `--global-only` 时锁落于 `$REDD_STATE_HOME/instances/<fingerprint>.lock.json`, `dist/` 落盘于全局数据目录, `cwd` 零写入。
- **运行期凭据物理拆分**: 彻底移除 `.redd-state/` 与 `*.credentials.txt`。Podman/Docker 输出纯无敏 `.env`、零明文 `users.acl.tmpl`/`redis.conf`/`sentinel.conf.init`, 仅在首次建库、`--bootstrap` (仅限尚未首次部署的实例, 保留指纹) 或 `--new-fingerprint` 产出 `0600` `.env.secrets`; 纯非敏感二次更新若检测到旧 `dist/` 仍含常规 `.env.secrets` / `create-secret.sh`, 会原样保留并给出首次上传 / 线上清理提示 (防部署前微调配置作废已存口令), 增量加账号与 `--rotate`/`--rotate-all` 则移除已过期的旧凭据文件并告警指引 `--bootstrap`; 宿主机侧 `make acl-reload` / `.\redd.cmd acl-reload` 经 stdin 渲染 `/run/redd/users.acl` 与 `/run/redd/probe.pass` 实现热重载 (`--rotate-all` 需经 `apply-secrets` + `restart` 生效)。Windows 下写出 `.env.secrets` 或 `create-secret.sh` 时自动提示经 `icacls` 收紧 NTFS ACL。

## 双运行时与交付自证规格

### 启动器与双运行时隔离

1. **五文件单源启动器与分发白名单**:
   - 全套 5 份启动器文件 (`bin/redd.mjs`、`bin/bunfig.toml`、`bin/redd`、`bin/redd.cmd`、`bin/redd.d.mts`) 均由仓库根 `scripts/generate-launchers.ts` 按单源模板生成并受 `lint:cli` 漂移校验, 且在 `package.json` 声明 `"clisLauncher": { "sourceFallback": false }`, 仅认构建产物、无源码回退;
   - npm 发行 `files` 白名单仅包含 `bin/redd.mjs` (`package.json` `bin.redd`, shebang 固定 `#!/usr/bin/env node`)、`bin/bunfig.toml`、`dist` 与 `assets`; `bin/redd`、`bin/redd.cmd` 与 `bin/redd.d.mts` 不进入 npm 分发包。
2. **工作目录隔离 (`bin/bunfig.toml`)**:
   - `bin/bunfig.toml` 固定仅含 `env = false` 与 `preload = []`; 命中 Bun 时强制附加 `--config=<pkg>/bin/bunfig.toml` 与 `--no-env-file`, 清除 `BUN_OPTIONS` / `BUN_INSPECT_PRELOAD` 并透传 `CLIS_BUN_ISOLATED=1` (兼透传 `CLIS_ENTRY_ARGV1` 供自更新器识别安装态), 缺失时拒绝执行。
3. **PATH 绝对目录解析防劫持与运行时分流**:
   - `bin/redd.mjs`、`bin/redd` 与 `bin/redd.cmd` 均仅扫描 PATH 中的绝对目录解析可执行文件, 彻底杜绝当前目录同名 `bun` / `node` 劫持; Bun 优先、Node 回退 (`>= 22.18.0`); 同进程复用最终运行时减少派生开销。

### 产物构建与交付自证闸门

- `dist/cli.js` 执行前必须与 `dist/manifest.json` (`schemaVersion: 1`, `cliSha256`) 通过 SHA-256 摘要自证;
- `bun run build` 经 `scripts/sync-assets.ts` 从 `@iyowei/redd` 同步 33 个模板资产与 `assets/manifest.json` (含 `.env.tmpl` / `.env.secrets.tmpl` / `.helmignore` 无点载体映射), 再打包 `dist/cli.js` 并落盘 `dist/manifest.json`;
- `bun run verify:release` 校验干净 Git 检出、commit 对账、SHA-256、资产白名单与 `npm pack` 实际归档清单完全一致。
