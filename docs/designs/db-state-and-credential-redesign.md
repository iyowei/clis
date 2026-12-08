# `codd` 与 `redd` 状态与凭据体系减负改造设计

> 文档类型: 仓库级跨产品架构设计 (状态: 已落地, 架构决策见 [ADR 0041](../adrs/0041-non-sensitive-db-state-and-split-credentials.md))
> 适用对象: 本仓维护者与 AI Agent
> 前置: [包分类与发布协议](package-classification.md)、[依赖方向纪律](dependency-direction.md)、[文档分层协议](docs-layering.md)
> 影响范围: `packages/db-state/` (新增仓内私有共享库)、`packages/codd/`、`packages/codd-cli/`、`packages/redd/`、`packages/redd-cli/`

## 修订记录

| 日期       | 修订                                                                                                                                                                      |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-08 | 初稿: 基于当前仓库代码完整盘点现状, 设计无敏伴生锁、全局 XDG 索引、`.env` / `.env.secrets` 拆分、服务优先命名与共享底座                                                   |
| 2026-12-08 | 对抗复审加固: 修正 `codd` `.env` 键数、`.d.ts` 裸包泄漏守卫、去 Top-Level Make `-include`、host 侧渲染 `acl-reload` + `/run/redd/probe.pass`、多节点 HA 与 K8s 零明文补全 |
| 2026-12-08 | 裁减定稿: 明确不做旧版状态与远端单 `.env` 兼容迁移 (仅作者自用), 移除 `state migrate` / `make migrate-env` / `.env.v2` 等历史兼容包袱, 直接切入纯净无敏双轨架构           |
| 2026-12-08 | 全量落地: 完成 Phase 1-4 实施与全仓门禁验收, 沉淀正式 [ADR 0041](../adrs/0041-non-sensitive-db-state-and-split-credentials.md) 并同步双语 README 与包内设计文档           |

---

## 1. 背景与当前代码现状盘点

动手改造前对仓库内 `codd` (`packages/codd` + `packages/codd-cli`) 与 `redd` (`packages/redd` + `packages/redd-cli`) 最新源码与模板逐文件实读, 确认当前真实状态。

### 1.1 现有路径与落盘布局

| 维度             | `codd` (MongoDB 9.0)                                                                                         | `redd` (Redis 8)                                                                                             |
| ---------------- | ------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------ |
| 配置目录 (语言)  | `$XDG_CONFIG_HOME/codd/lang.json` (`~/.config/codd/lang.json` / `%APPDATA%\codd\lang.json`)                  | `$XDG_CONFIG_HOME/redd/lang.json` (`~/.config/redd/lang.json` / `%APPDATA%\redd\lang.json`)                  |
| 现行全局工作区   | `CODD_HOME` > `$XDG_DATA_HOME/codd` (`~/.local/share/codd`) / Windows `%LOCALAPPDATA%\codd` (`workspace.ts`) | `REDD_HOME` > `$XDG_DATA_HOME/redd` (`~/.local/share/redd`) / Windows `%LOCALAPPDATA%\redd` (`workspace.ts`) |
| 现行局部状态路径 | `<cwd>/deploy*.json` + `<cwd>/.codd-state/<mode>-<name>.{state.json,credentials.txt}` + `<cwd>/dist/`        | `<cwd>/deploy*.json` + `<cwd>/.redd-state/<mode>-<name>.{state.json,credentials.txt}` + `<cwd>/dist/`        |
| 状态索引键       | `deployId = <mode>-<name>` (强绑定工作区目录内单一 `.codd-state/`)                                           | `deployId = <mode>-<name>` (强绑定工作区目录内单一 `.redd-state/`)                                           |
| 默认清单命名     | `deploy.json` (默认 `name="app"`) / `deploy-<name>.json`                                                     | `deploy.json` (默认 `name="cache"`) / `deploy-<name>.json`                                                   |
| 支持拓扑与目标端 | `single` / `replica-set` (Podman Linux/macOS) + `k8s-single` / `k8s-rs` (Helm)                               | `single` / `sentinel` (Podman/Docker Linux/macOS/Windows) + `k8s-single` / `k8s-sentinel` (Helm)             |

### 1.2 现有明文凭据面与模板耦合点

1. **本地长期明文落盘**:
   - `codd` (`packages/codd/src/state.ts`、`types.ts`): `.codd-state/<deployId>.state.json` (`0600`) 持久化保存 `rootPassword`、`backupPassword`、`keyFile` (756 字节 base64) 与 `appPasswords: Record<db, password>`, 并额外写出明文 `.codd-state/<deployId>.credentials.txt` (`0600`)。
   - `redd` (`packages/redd/src/state.ts`、`types.ts`): `.redd-state/<deployId>.state.json` (`0600`) 持久化保存 `adminPassword`、`backupPassword`、`probePassword`、`replPassword`、`sentinelPassword` 与 `appPasswords: Record<appName, password>`, 并额外写出明文 `.redd-state/<deployId>.credentials.txt` (`0600`)。
2. **Podman 部署包中的明文与非敏感配置混排**:
   - **`codd` Podman** (`packages/codd/template/podman/.env.tmpl`、`podman-compose.yml.tmpl`、`Makefile.tmpl`、`tune-linux-host.sh`):
     - 单一 `.env` 同时包含 32 个非敏感配置键与 5 个高敏凭据键 (`MONGO_INITDB_ROOT_PASSWORD`、`MONGO_APP_PASSWORD`、`MONGO_EXTRA_APPS`、`MONGO_BACKUP_PASSWORD`、`MONGO_KEYFILE`);
     - `podman-compose.yml` 通过 compose 级 `${VAR}` 插值将这些凭据传入 `mongo`、`mongo-init`、`mongo-tools` 的 `environment:`;
     - `Makefile` 仅加载单文件 `ENV ?= .env`, `check-env` 报错行还会原样打印非法 `MONGO_EXTRA_APPS` 条目, `shell` 与 `tune-linux-host.sh` (目前仅接收 3 个位置参数 `MODE`/`CONTAINER`/`ENV_FILE`) 均直接 source `.env`。
   - **`redd` Podman** (`packages/redd/template/podman/.env.tmpl`、`podman-compose.yml.tmpl`、`redis.conf.tmpl`、`sentinel.conf.tmpl`、`Makefile.tmpl`、`backup.sh.tmpl`、`restore.sh.tmpl`、`bench.sh.tmpl`、`redd.ps1.tmpl` 与 `packages/redd/src/acl.ts`、`emit-podman-config.ts`):
     - 明文凭据分散在 **4 个生成文件** 中:
       1. `.env`: 5 个系统账号密码 (`REDIS_ADMIN_PASSWORD`、`REDIS_PROBE_PASSWORD`、`REDIS_BACKUP_PASSWORD`、`REDIS_REPL_PASSWORD`、`REDIS_SENTINEL_PASSWORD`);
       2. `users.acl`: 全部系统角色与业务应用账号的 `><password>` 明文;
       3. `redis.conf` (`sentinel` 模式): 硬编码 `masterauth <replPassword>`;
       4. `sentinel.conf.init` (`sentinel` 模式): 硬编码 `requirepass <sentinelPassword>` 与 `sentinel auth-pass <master> <sentinelPassword>`。
     - 运维脚本 (`Makefile` 带顶层 `-include .env` + `export`、`backup.sh`、`restore.sh`、`bench.sh` 及 Windows `redd.ps1`) 全部直接读取单一 `.env`。
3. **Kubernetes Helm 现状**:
   - `codd` 与 `redd` 的 `values.generated.yaml` 均已零明文密码, `chart/templates/secret.yaml` 已具备 `lookup` 复用逻辑, 且 `redd` 的 Helm `initContainer` (`statefulset.yaml` / `sentinel-statefulset.yaml`) 已采用运行时注入 `masterauth` / `sentinel.conf` 密码的模式;
   - 但当清单未显式填写 `existingSecret` 时, `emit-k8s.ts` 每次生成仍会产出带明文口令的 `create-secret.sh`, 且 `deploy.sh` 每次执行都会调用 `create-secret.sh` (`kubectl apply`), 在去除本地明文密码后会导致二次更新无法产出旧口令或误覆写线上 Secret。
4. **`codd migrate --to <manifest.json>` 对旧明文状态的直接耦合** (`packages/codd/src/migrate-codd-target.ts`):
   - `codd migrate` (MongoDB 数据库迁移子命令, 本身继续保留) 目前在 `--to <deploy.json>` 路径下只读加载 `dirname(manifestPath)/.codd-state/<mode>-<name>.state.json`, 并直接从中读取 `rootPassword` 与 `appPasswords`;
   - 去除本地明文密码后, 需同步改造 `loadCoddMigrationTarget` 改为基于 `<stem>.lock.json` 与运行期按需鉴权, 保持数据迁移能力完好。
5. **向导、无参启动与 `init` 现状** (`packages/codd-cli/src/wizard*.ts`、`cli-init.ts`、`cli.ts` 及 `redd-cli` 对称实现):
   - 向导第 1 步将 `name` 称为「项目名」/「实例名」, 默认值分别为 `app` (`codd`) 与 `cache` (`redd`), 默认保存为 `deploy.json` / `deploy-<name>.json`;
   - 清单同名冲突时仅提供「覆盖 / 保留原文件」二选一, 缺少原地更新 (保留指纹) 与语义化新建独立实例分流;
   - 无参运行仅检查单一 `<workDir>/deploy.json`, 不识别同目录多份清单;
   - `init` 生成的 `.gitignore` 默认将 `deploy*.json` 整类忽略 (仅反选示例与 schema), 阻碍用户将无敏声明清单提交到 Git `infra` 仓库。
6. **跨工具重复代码**:
   - `codd` 与 `redd` 的 `state-lock.ts`、`state-guard.ts`、`codd-cli/src/workspace.ts` 与 `redd-cli/src/workspace.ts`、`cli-list-scan.ts` 高度重复, 极适合下沉为统一私有共享库。

---

## 2. 改造目标与核心设计原则

1. **本地零明文凭据**: 状态锁、全局索引、默认清单、二次更新 `dist/` 均不包含任何密码、`keyFile` 或 ACL 密钥; 彻底移除 `.codd-state/`、`.redd-state/` 与 `*.credentials.txt`; 新凭据仅在真正生成时于终端一次性输出 (及 `--json` 显式 `ephemeralCredentials`)。
2. **本地可移植 + 全局可检索**: 清单 `<dir>/<stem>.json` 一一绑定同目录无敏伴生锁 `<dir>/<stem>.lock.json` (可安全提交 Git, 脱离 `cwd`, 同目录同名不撞车); 同时自动同步到全局非敏感 XDG 索引 `index.json`, 支撑 `ls` 全局总览与跨配置宿主机+端口冲突提前预警, 并保留 `--global-only` 零本地落盘模式。
3. **二次更新零心智负担**: 拆分 `.env` (纯无敏, 随时覆写) 与 `.env.secrets` (`0600`, 服务器长期持有), `redd` 同时将 `users.acl` / `redis.conf` / `sentinel.conf.init` 去明文化; 日后改硬件配额/镜像/保留策略或增量加库, 既不要求重输旧密码, 也绝不覆盖线上已有密码。
4. **服务优先命名与克制向导**: 淘汰泛化 `deploy.json`, 统一 `mongodb-<name>.json` / `redis-<name>.json` (含前缀去重)、中性默认名 `shared`、同名冲突 4 级语义推导与无参智能探测。
5. **直接切入新范式、不背历史兼容包袱**: 当前仅作者自用, **不做旧版 `.codd-state/` / `.redd-state/` 迁移器, 不做远端旧单 `.env` 拆分脚本 (`make migrate-env` / `.env.v2`)**, 保持代码库与模板极致精简。

---

## 3. 公共共享库抽离设计 (`@iyowei/db-state`)

依据 [包分类与发布协议](package-classification.md) 与 [依赖方向纪律](dependency-direction.md), 新增仓内私有共享库 `packages/db-state/` (`@iyowei/db-state`), 与 `@iyowei/cli-i18n`、`@iyowei/cli-tty`、`@iyowei/cli-updater` 并列。

### 3.1 包定位、依赖方向与 `.d.ts` 零泄漏约束

- **`package.json` 关键字段**: `"name": "@iyowei/db-state"`, `"private": true`, `"clisRole": "shared-lib"`, `"sideEffects": false`, 零第三方运行时依赖。
- **依赖方向**: `@iyowei/codd`、`@iyowei/redd`、`@iyowei/codd-cli`、`@iyowei/redd-cli` 仅在 **`devDependencies`** 中依赖 `@iyowei/db-state`, 满足 `scripts/lint-dependency-direction.ts` Rule 5 (公开库与 CLI 运行期禁依仓内私有库)。
- **单文件内联与类型隔离**:
  - 构建期 `bun build` 自动将 `@iyowei/db-state` 实现内联进 `@iyowei/codd` / `@iyowei/redd` 的 `dist/index.js` 及 CLI 的 `dist/cli.js`;
  - 公开库 `@iyowei/codd` 与 `@iyowei/redd` 的公开 `.d.ts` 不得向外部 re-export 来自 `@iyowei/db-state` 的模块路径: 注意当前 `packages/{codd,redd}/scripts/build.ts` 的 `pruneInternalDts` **仅校验相对路径 `./<stem>.(js|ts)`**, 不会拦截裸包名 `'@iyowei/db-state'`。因此 Phase 1 落地时必须同步扩展 `build.ts` 与 `verify-release.ts`, 对产出 `dist/**/*.d.ts` 增加私有工作区包名 (`@iyowei/db-state` 等) 零引用断言, 并在各自 `types.ts` 独立声明结构兼容的公开接口, 确保 npm 下游消费者零 `TS2307`。

### 3.2 模块职责划分

```text
packages/db-state/src/
  index.ts                # 统一导出面
  fs-guard.ts             # 祖先链软链守卫、跨平台路径拼接、硬链排他锁与死锁 .reclaim、原子写 (0644 / 0600)
  sensitive-guard.ts      # 无敏落盘物理红线断言 (assertNoSensitiveKeys) 与清单明文风险扫描 (detectManifestPlaintextSecrets)
  lock-file.ts            # 本地伴生无敏锁 (<stem>.lock.json) 与 --global-only 锁读写、Schema v2 校验、diff 计算
  global-index.ts         # 全局 XDG 状态目录解析、index.json 排他读写、ls 聚合查询、宿主机+端口冲突检测
  naming.ts               # 服务优先命名、前缀去重、无参清单智能探测、向导冲突 4 级语义推导
  ephemeral-creds.ts      # 一次性终端凭据卡片模型、URI 聚合与 --json ephemeralCredentials 载荷构造
```

---

## 4. 核心架构改造方案

### 4.1 去明文落盘与一次性终端凭据输出

#### 4.1.1 彻底取消 `*.credentials.txt` 与明文状态文件

- 不再创建 `.codd-state/`、`.redd-state/` 或任何 `*.credentials.txt` 文件;
- `GenerateResult` 中移除 `credentialsFile` 与旧 `stateFile`, 升级为 `lockFile` + `globalIndexFile` (+ 仅新生成凭据时填充的 `ephemeralCredentials?`)。
- **版本策略**: `@iyowei/codd` 当前已发 npm `1.6.1`, 改造后直接通过 `BREAKING CHANGE` 升至 `2.0.0` (干净切口, 不保留过时别名); `@iyowei/redd` 当前为仓内 `0.1.0` (`private: true`), 直接采用最终契约。

#### 4.1.2 一次性凭据触发矩阵与输出契约

| 场景                                           | 是否生成新凭据 | 终端凭据卡片 | `--json` 的 `ephemeralCredentials` |
| ---------------------------------------------- | -------------- | ------------ | ---------------------------------- |
| 首次创建 (无锁文件) 或 `--new-fingerprint`     | 是 (全套)      | 展示全套凭据 | 返回 (`reason: "initial"`)         |
| 增量新增业务库/账号 (锁已存在, 清单新增 app)   | 是 (仅新增项)  | 仅展示新增项 | 返回 (`reason: "incremental"`)     |
| 显式 `--rotate`                                | 是 (受控范围)  | 仅展示轮换项 | 返回 (`reason: "rotate"`)          |
| 显式 `--rotate-all`                            | 是 (全套)      | 展示全套凭据 | 返回 (`reason: "rotate-all"`)      |
| 二次无敏更新 (改配额/镜像/备份策略/拓扑参数等) | **否**         | **不展示**   | **省略该字段** (绝不输出空对象)    |
| `--dry-run` (无论是否首次/新增/轮换)           | **否**         | **不展示**   | **省略该字段**                     |

- **一次性终端凭据卡片内容**:
  - 顶部与底部以醒目告警块提示: 「以下凭据仅此一次展示, 请立刻存入密码管理器 (如 1Password / Bitwarden), 本工具不会将密码写入任何本地状态文件」;
  - 列出本次新生成的系统账号密码 (+ `codd` 副本集 `keyFile` 值)、业务账号密码及可直接复制的即用连接 URI (`mongodb://...` / `redis://...` / `redis+sentinel://...`);
  - 首次创建同时提醒: 「部署包上传服务器并确认服务正常启动后, 请及时清理本地临时 `dist/` 目录 (其中包含首次生成的 `.env.secrets`)」。
- **`--json` 结构 (`ephemeralCredentials`, 仅新生成时出现)**:

```json
{
  "ok": true,
  "dryRun": false,
  "tool": "codd",
  "mode": "single",
  "name": "shared",
  "fingerprint": "a1b2c3d4e5f6",
  "lockFile": "/path/to/infra/mongodb-shared.lock.json",
  "globalIndexFile": "/home/ops/.local/state/codd/index.json",
  "bundleDirs": ["/path/to/infra/dist/mongo-shared-a1b2c3d4e5f6"],
  "backupDirs": ["/home/ops/srv/backups/mongo-shared-a1b2c3d4e5f6"],
  "ephemeralCredentials": {
    "notice": "Displayed once only. Save into your password manager immediately; never written to lock files.",
    "reason": "initial",
    "system": {
      "root": { "user": "root", "password": "<24-hex>" },
      "backup": { "user": "backup", "password": "<24-hex>" }
    },
    "apps": [
      {
        "id": "orders",
        "user": "ordersu",
        "password": "<24-hex>",
        "uris": [
          "mongodb://ordersu:<24-hex>@127.0.0.1:27117/orders?authSource=orders&directConnection=true"
        ]
      }
    ]
  },
  "warnings": [],
  "nextSteps": []
}
```

#### 4.1.3 清单防误填明文提醒

- 为兼容 CI/自动化或极少数显式指定场景, 校验器暂不直接删除 `apps[].password`、`auth.*Password` 与 `auth.keyFile` 字段, 但在 `validateManifest` 中增加 `detectManifestPlaintextSecrets(manifest)`:
  - 检出任一显式明文密码或 `keyFile` 时, 立即在 `warnings[]` (同时覆盖正式生成与 `--dry-run`) 输出安全告警, 列出命中的字段路径, 明确提醒切勿将含明文凭据的清单提交进 Git 版本库, 建议删除这些字段交由工具一次性生成并仅留存于服务器 `.env.secrets` / K8s Secret。

#### 4.1.4 `codd migrate --to <manifest.json>` 协同适配

针对 `packages/codd/src/migrate-codd-target.ts` 与 `migrate-reconcile.ts` (阶段 4 需以目标业务库 `apps[toDb].user` 账号登录验真), `loadCoddMigrationTarget` 改为纯无敏锁 + 运行期按需鉴权:

1. **只读锁定元信息**:
   - 解析目标清单同目录 `<stem>.lock.json` 获取 `fingerprint`、`rootUsername` 与 `provisionedApps` (并继续执行防孤儿库守卫 `assertNoOrphanCoddDatabases`); 伴生锁缺失时报错提示先运行 `codd <manifest>` 生成目标部署包。
2. **运行期 root 鉴权凭据 (仅驻内存、绝不落盘, 按优先级获取)**:
   - **优先级 1**: 环境变量 `CODD_TO_PASSWORD` (已有标准契约, 适用 CI / 非交互与 K8s 端口转发);
   - **优先级 2 (Podman 目标)**: 配置 `sshTarget` 时经 SSH 只读远端 `<stackDir>/.env.secrets`, 未配置 `sshTarget` 时直接只读本地 `<stackDir>/.env.secrets`, 同时解析 `MONGO_INITDB_ROOT_PASSWORD`、`MONGO_APP_PASSWORD` 与 `MONGO_EXTRA_APPS`;
   - **优先级 3 (Kubernetes 目标, 可选)**: 未传 `CODD_TO_PASSWORD` 且本机 `kubectl` 可达目标集群时, 尝试只读 `kubectl -n <ns> get secret <secretName> -o json` 解码 `root-password`、`app-password` 与 `extra-apps`;
   - **优先级 4**: 交互式 TTY 遮罩输入目标 root 密码; 非交互缺失时报错提示传入 `CODD_TO_PASSWORD`。
3. **阶段 4 目标业务账号后置对账 (`migrate-reconcile.ts`) 密码来源**:
   - 若优先级 2/3 已从 `.env.secrets` 或 K8s Secret 读到对应业务库口令, 直接以该业务账号执行原有最小权限登录验真;
   - 若仅提供了 `CODD_TO_PASSWORD` (如受限 K8s 端口转发且无 `kubectl get secret` 权限): 支持可选 `CODD_TO_APP_PASSWORD` 或 TTY 交互询问业务密码; 若仍未提供, 阶段 4 明确降级为使用 `root` 账号核对集合/文档数/索引并输出醒目告警 (说明已跳过目标业务账号独立登录验证), 绝不因缺少本地明文密码导致迁移中断。

---

### 4.2 「本地伴生锁 + 全局 XDG 索引」双轨非敏感状态

#### 4.2.1 目录与路径解析体系 (对齐 XDG 并兼容现有环境变量)

| 存储项               | POSIX 默认路径                                                     | Windows 默认路径                                       | 环境变量覆盖                                         | 性质   |
| -------------------- | ------------------------------------------------------------------ | ------------------------------------------------------ | ---------------------------------------------------- | ------ |
| 语言偏好 (不变)      | `$XDG_CONFIG_HOME/<tool>/lang.json` (`~/.config/<tool>/lang.json`) | `%APPDATA%\<tool>\lang.json`                           | 沿用 `@iyowei/cli-i18n`                              | 配置   |
| 本地伴生锁 (主轨)    | `<manifestDir>/<manifestStem>.lock.json`                           | `<manifestDir>\<manifestStem>.lock.json`               | 严格锚定清单目录, 脱离 `cwd`                         | 无敏   |
| 全局非敏感索引       | `$XDG_STATE_HOME/<tool>/index.json` (`~/.local/state/<tool>/...`)  | `%LOCALAPPDATA%\<tool>\state\index.json`               | `<TOOL>_STATE_HOME` > `<TOOL>_HOME/state` > XDG 默认 | 无敏   |
| `--global-only` 锁   | `$XDG_STATE_HOME/<tool>/instances/<fingerprint>.lock.json`         | `%LOCALAPPDATA%\<tool>\state\instances\<fp>.lock.json` | 同上                                                 | 无敏   |
| `--global-only` 产物 | `$XDG_DATA_HOME/<tool>/dist/` (`~/.local/share/<tool>/dist/`)      | `%LOCALAPPDATA%\<tool>\dist\`                          | `CODD_HOME` / `REDD_HOME`                            | 临时包 |

> **关键隔离细节**: 当显式设置 `CODD_HOME` 或 `REDD_HOME` (如多环境隔离或自动化测试) 且未显式设置 `<TOOL>_STATE_HOME` 时, 全局状态目录自动锚定于 `<TOOL>_HOME/state/`, 避免测试或自定义工作区串扰宿主默认 `~/.local/state/`。
>
> **命令行路径解析契约**:
>
> - **显式路径** (`./...`、`../...`、绝对路径或含路径分隔符): 相对当前 `cwd` 解析, 伴生锁严格锚定 `<manifestDir>/<stem>.lock.json`;
> - **裸名参数** (如 `codd mongodb-shared`): 优先匹配当前 `cwd` (`<name>` / `<name>.json`), 未命中再按 `index.json` 已登记的 `manifestPath` (按文件名或实例名) 回退查找 (多条命中则报错列候选);
> - **无参执行**: 在当前 `cwd` 执行 §4.4.3 智能探测 (空白目录且 TTY 进入向导, 并展示全局索引已有实例的 1 行非阻塞提示);
> - **`--global-only`**: 显式 opt-in, 不在当前目录写任何清单或 `.lock.json`, 锁落 `<stateDir>/instances/<fp>.lock.json`, 部署包默认落 `<globalDataDir>/dist/` (或 `-o`)。

#### 4.2.2 本地伴生无敏锁 Schema (`<stem>.lock.json`, `schemaVersion: 2`)

- **强绑定清单文件而非 `cwd`**:
  - `infra/woz/mongodb-shared.json` <-> `infra/woz/mongodb-shared.lock.json`
  - `infra/woz/mongodb-analytics.json` <-> `infra/woz/mongodb-analytics.lock.json`
  - `infra/woz/redis-shared.json` <-> `infra/woz/redis-shared.lock.json`
- 无论从任何 `cwd` 执行命令, 均先将清单路径 `resolve` 为绝对路径再推导同目录 `<stem>.lock.json`; 同目录两份清单即使内部 `name` 相同, 伴生锁文件名不同, 各自持有独立 `fingerprint`, 永不撞车。
- 权限 `0644`, UTF-8 LF, 固定键序格式化 (Git diff 干净稳定), 写盘前经过 `assertNoSensitiveKeys` 物理红线断言。

```ts
/** 公共基础锁结构 (codd / redd 共享, 零敏感字段) */
interface BaseInstanceLockV2 {
  schemaVersion: 2;
  tool: 'codd' | 'redd';
  mode: string;
  name: string;
  stackPrefix: string;
  fingerprint: string;
  /** 仅记录远端非敏感拓扑摘要, 用于冲突检测、ls 展示与既有实例目录/Release 名称稳定锚定 */
  targets: Array<PodmanTargetSummary | K8sTargetSummary>;
  updatedAt: string;
}

interface PodmanTargetSummary {
  kind: 'podman';
  nodeName: string;
  os: 'linux' | 'macos' | 'windows';
  sshTarget?: string;
  host: string;
  bindIp: string;
  networkMode: 'bridge' | 'host';
  port: number;
  hostPort: number;
  sentinelPort?: number;
  bundleDirName: string;
  stackDir: string;
  backupDir: string;
}

interface K8sTargetSummary {
  kind: 'k8s';
  namespace: string;
  releaseName: string;
  secretName: string;
  usesExternalSecret: boolean;
  port: number;
  hostPort?: number;
  nodePort?: number;
  sentinelPort?: number;
  sentinelNodePort?: number;
}

/** codd 伴生锁 (零密码, 零 keyFile) */
interface CoddInstanceLockV2 extends BaseInstanceLockV2 {
  tool: 'codd';
  rootUsername: string;
  backupUsername: string;
  /** 锚定首次初始化的主业务库名 (对应远端 .env.secrets 的 MONGO_APP_PASSWORD), 防止重排 apps[] 错配 */
  primaryAppDb: string;
  provisionedApps: Array<{ db: string; user: string }>;
}

/** redd 伴生锁 (零密码, 零 ACL 密钥) */
interface ReddInstanceLockV2 extends BaseInstanceLockV2 {
  tool: 'redd';
  persistence: 'memory-only' | 'rdb' | 'aof' | 'hybrid';
  adminUsername: string;
  backupUsername: string;
  probeUsername: string;
  replUsername: string;
  sentinelUsername: string;
  provisionedApps: Array<{
    name: string;
    user: string;
    keyPrefix?: string;
    readOnly?: boolean;
  }>;
}
```

#### 4.2.3 全局非敏感索引 (`index.json`)、`--global-only` 与 `ls` / 冲突检测

1. **全局索引 Schema (`GlobalIndexV1`)**:

```ts
interface GlobalIndexV1 {
  schemaVersion: 1;
  tool: 'codd' | 'redd';
  updatedAt: string;
  entries: Record<string, GlobalIndexEntry>; // key = fingerprint
}

interface GlobalIndexEntry {
  fingerprint: string;
  tool: 'codd' | 'redd';
  name: string;
  mode: string;
  storage: 'local-lock' | 'global-only';
  /** 规范绝对路径; --global-only 且未保存清单时为 null */
  manifestPath: string | null;
  /** 指向伴生 <stem>.lock.json 或 <stateDir>/instances/<fp>.lock.json */
  lockPath: string;
  /** 供跨配置端口冲突检测与 ls 展示的纯无敏端点摘要 */
  endpoints: Array<{
    hostKey: string;
    sshTarget?: string;
    host: string;
    bindIp?: string;
    networkMode?: 'bridge' | 'host';
    port: number;
    kind: 'data' | 'sentinel' | 'k8s-nodeport';
  }>;
  updatedAt: string;
}
```

2. **自动登记与 `--global-only`**:
   - 每次非 `--dry-run` 生成或更新完成后, 在 `index.json.lock` 排他锁内原子 upsert 对应 `fingerprint` 条目;
   - 传入 `--global-only` 时: 不在 `cwd` 写任何清单或 `.lock.json`, 锁文件落盘于 `<stateDir>/instances/<fp>.lock.json` (纯无敏), 部署包默认输出至 `<globalDataDir>/dist/` (或 `-o`), 同样完整登记进 `index.json`。
3. **`codd ls` / `redd ls` (兼容别名 `list`)**:
   - 默认读取全局 `index.json`, 逐条实时核对 `manifestPath` 与 `lockPath` 是否仍在磁盘上存在, 标注状态:
     - `active` (清单与锁均在位)
     - `manifest-missing` (锁在位但关联清单已移动/删除)
     - `lock-missing` (索引有记录但锁已删除)
     - `global-only` (纯全局托管实例)
   - 输出支持终端卡片视图与 `--json` (包含 `stateDir`、`indexFile`、`instances[]` 与跨实例 `conflicts[]`), 全程只读且绝不包含任何凭据;
   - 支持 `--local` 仅过滤扫描当前目录清单与伴生锁。
4. **跨全局索引「同宿主机 + 同端口」冲突检测**:
   - 在 `generateBundle` (含 `--dry-run`) 与交互向导确认端口阶段, 对比本次目标端点与全局索引中其余 `fingerprint !== currentFingerprint` 的活跃实例:
   - `hostKey` 归一化规则 (统一命名空间, 避免 `ssh:` 与 `host:` 漏报同机碰撞):
     - Podman 且填有 `sshTarget`: 提取规范主机名 (剥离 `user@` 及 `-p`/`-i`, 转小写), 统一记为 `host:<lowerHost>` (如 `ops@10.0.0.10` -> `host:10.0.0.10`, `~/.ssh/config` 别名 `woz` -> `host:woz`), 与同机未填 `sshTarget` 但 `host`/`bindIp` 为 `10.0.0.10` 的实例落入同一键;
     - Podman 无 `sshTarget`: 若 `host` 为 `127.0.0.1` / `localhost`, 归为 `local`; 否则取 `host:<lowerHost>`;
     - K8s `NodePort`: 归为 `k8s-nodeport` (集群级端口空间, 跨命名空间 NodePort 也会碰撞); `ClusterIP` 仅在同 `namespace` + 同 `releaseName` 时告警。
   - 端口与绑定网卡碰撞判定:
     - `codd`: Podman 比对 `hostPort` (`networkMode=host` 时即 `port`), K8s `NodePort` 比对 `nodePort`;
     - `redd`: Podman 比对 `hostPort` 及 `sentinel` 模式的 `sentinelPort`, K8s `NodePort` 比对 `nodePort` 及 `sentinelNodePort`;
     - 同 `hostKey` 且同端口时: 若两者 `bindIp` 相同、任一方为 `0.0.0.0`、任一方为 `networkMode: 'host'` 或任一方未记录 `bindIp`, 即判定碰撞 (同一多网卡主机上分别绑定两个不同专属私网 IP 如 `10.0.0.11` 与 `10.0.0.12` 时不误报)。
   - 跨工具联检: 在扫描本工具 `index.json` 的同时, 额外只读探测同级状态目录下的另一数据库工具索引 (如 `codd` 只读探测 `redd/index.json`, 文件不存在则静默忽略), 若两套工具在同一宿主机分配了相同端口同样提前告警。
   - 命中碰撞时向 `warnings[]` 写入可操作告警 (含冲突实例 `name`、`fingerprint`、`manifestPath` 与碰撞 `host:port`), 提前避免线上端口抢占失败。

---

### 4.3 拆分 `.env` (非敏感) 与 `.env.secrets` (`0600` 凭据)

#### 4.3.1 精确变量拆分白名单

**`codd` (Podman)**:

| 文件           | 权限   | 包含变量白名单                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| -------------- | ------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `.env`         | `0644` | `STACK_PREFIX`, `FINGERPRINT`, `CODD_LOCALE`, `TZ`, `MONGO_IMAGE_NAME`, `MONGO_IMAGE_TAG`, `BUN_IMAGE`, `TOOLS_IMAGE_NAME`, `MONGO_BIND_IP`, `MONGO_PORT`, `MONGO_HOST_PORT`, `MONGO_INITDB_ROOT_USERNAME`, `MONGO_APP_DATABASE`, `MONGO_APP_USER`, `MONGO_BACKUP_USER`, `RS_NAME`, `RS_MEMBER_HOST`, `RS_ROLE`, `RS_SELF_HOST`, `RS_MEMBERS`, `RS_PEER_1`, `RS_PEER_2`, `CPU_LIMIT`, `MEMORY_LIMIT`, `MEMORY_RESERVATION`, `WT_CACHE_GB`, `BACKUP_DIR`, `BACKUP_CONCURRENCY`, `BACKUP_MIN_FREE_MB`, `BACKUP_MAX_TOTAL_MB`, `KEEP_DAILY`, `KEEP_WEEKLY` |
| `.env.secrets` | `0600` | `MONGO_INITDB_ROOT_PASSWORD`, `MONGO_APP_PASSWORD`, `MONGO_EXTRA_APPS`, `MONGO_BACKUP_PASSWORD`, `MONGO_KEYFILE`                                                                                                                                                                                                                                                                                                                                                                                                                                        |

**`redd` (Podman / Docker, 含 `users.acl` / `redis.conf` / `sentinel.conf.init` 全链路去明文化)**:

| 文件                 | 权限   | 包含内容 / 变量白名单                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| -------------------- | ------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `.env`               | `0644` | `STACK_PREFIX`, `FINGERPRINT`, `REDD_LOCALE`, `TZ`, `REDIS_IMAGE_NAME`, `REDIS_IMAGE_TAG`, `REDIS_BIND_IP`, `REDIS_PORT`, `REDIS_HOST_PORT`, `REDIS_SENTINEL_PORT`, `SENTINEL_MASTER_NAME`, `PERSISTENCE_MODE`, `CPU_LIMIT`, `MEMORY_LIMIT`, `MEMORY_RESERVATION`, `REDIS_ADMIN_USER`, `REDIS_PROBE_USER`, `REDIS_BACKUP_USER`, `REDIS_REPL_USER`, `REDIS_SENTINEL_USER`, `BACKUP_DIR`, `BACKUP_MIN_FREE_MB`, `BACKUP_MAX_TOTAL_MB`, `KEEP_DAILY`, `KEEP_WEEKLY`, `PODMAN_BIN` |
| `.env.secrets`       | `0600` | `REDIS_ADMIN_PASSWORD`, `REDIS_PROBE_PASSWORD`, `REDIS_BACKUP_PASSWORD`, `REDIS_REPL_PASSWORD`, `REDIS_SENTINEL_PASSWORD`, `REDIS_APP_PASSWORDS` (格式 `role1:pwd1,role2:pwd2`, **不加引号**, 兼容含 `-` 的角色名且杜绝 shell 变量名非法字符与跨 Compose 引擎引号解析分歧)                                                                                                                                                                                                     |
| `users.acl.tmpl`     | `0644` | **纯无敏 ACL 规则骨架**: 首部含 `# @app-map role1=user1,role2=user2` 元数据注释, 口令位使用占位符 (`__REDD_SECRET_ADMIN__` / `__REDD_SECRET_APP_<role>__`), 可随时随更新包安全同步以生效 `keyPrefix` / `readOnly` 变更                                                                                                                                                                                                                                                         |
| `redis.conf`         | `0644` | **纯无敏静态配置**: `sentinel` 模式移除硬编码 `masterauth`, 改为 `include /run/redd/repl-auth.conf` (由容器启动引导从 `$REDIS_REPL_PASSWORD` 渲染为 `0600` 文件, 不经命令行参数防 `ps` 泄露)                                                                                                                                                                                                                                                                                   |
| `sentinel.conf.init` | `0644` | **纯无敏初始模板**: 移除硬编码 `requirepass` 与 `sentinel auth-pass`, 首次启动容器时由启动脚本从 `$REDIS_SENTINEL_PASSWORD` 追加写入 `/data/sentinel.conf` (`0600`), 与现有 Helm `sentinel-statefulset.yaml` 机制完全一致                                                                                                                                                                                                                                                      |

> **关键设计收益 (`redd`)**: 将 `users.acl.tmpl`、`redis.conf` 与 `sentinel.conf.init` 全部去明文化后, `redd` 在二次更新 `dist/` 中可做到 **100% 零明文凭据**, 并且即便用户修改了业务账号的 `keyPrefix` / `readOnly` 或 `user` 映射, 也无需在本地持有旧密码, 远端执行 `make acl-reload` (或 Windows `.\redd.cmd acl-reload`) 即可零重启在线生效。

#### 4.3.2 Compose、`Makefile`、Shell 与 Windows 脚本加载机制

1. **Compose 加载方案 (规避老版 `podman-compose` 多 `--env-file` 坑与引号分歧)**:
   - 所有 `.env` 与 `.env.secrets` 键值对一律采用**无引号单行 `KEY=VALUE`** 格式 (所有密码/用户名/库名/角色名/base64 `keyFile` 均已由白名单校验无空白与元字符, 保证 POSIX `sh`、Python `podman-compose` 1.x、`podman compose`、`docker compose` v2 与 PowerShell `Import-ReddEnv` 解析 100% 一致);
   - `podman-compose` 仅使用 `--env-file $(ENV)` 解析 compose 文件顶层的非敏感插值变量 (`name:`、`image:`、`ports:`、`volumes:`、`mem_limit:`、`cpus:` 等 100% 来自无敏 `.env`, 零敏感键参与 compose 级 `${VAR}` 替换);
   - 所有服务通过字面量 `env_file: [./.env.secrets]` 将 `.env.secrets` 直接注入容器进程环境 (不依赖 `env_file:` 路径变量展开以兼容所有 Compose 引擎):
     - `codd`: `mongo`、`mongo-init`、`mongo-tools` 挂载 `env_file: [./.env.secrets]`, 并将 `environment:` 中原 `${MONGO_INITDB_ROOT_PASSWORD}` 等 5 个敏感键的插值行移除 (改由 `env_file` 注入; 原 compose 级 `${VAR:?...}` 非空断言迁移至 `Makefile` `check-env` 显式执行);
     - `redd`: `redis` 与 `sentinel` 服务挂载 `env_file: [./.env.secrets]`, 移除 `environment:` 中的 `${REDIS_PROBE_PASSWORD}` / `${REDIS_SENTINEL_PASSWORD}` 插值行; `redis` 容器启动引导同时将 `$REDIS_PROBE_PASSWORD` 写入容器内 `/run/redd/probe.pass` (`0600`, 属主 UID `999`), 容器 `healthcheck` 改为读取 `/run/redd/probe.pass`, 避免在线 `--rotate` 轮换 `probe` 密码后旧容器环境导致健康检查 `WRONGPASS` 变 `unhealthy`。
2. **`Makefile` 与运维脚本加载 (严禁 GNU Make 顶层 `-include .env.secrets`)**:
   - **安全铁律**: 实读 `codd` 与 `redd` 的 `Makefile.tmpl` 确认, 顶层 Make 变量 (`STACK_PREFIX`、`CONTAINER`、`MONGO_PORT`、`PODMAN` 等) **无一需要敏感键**。因此两个 `Makefile` 仅保留对无敏 `.env` 的顶层 `-include $(ENV_SRC)`, **绝不在 GNU Make 顶层 `-include $(SECRETS_SRC)`** (彻底杜绝 `redd` 顶层 `export` 把全部密码泄露给 `help`/`logs`/`tune-host` 等无关子进程, 也规避 Make 对 `$`/`#` 的语法转义风险);
   - 需要凭据的配方与脚本一律在各自 POSIX 子 shell 内按 `set -a; . "$(ENV_SRC)"; . "$(SECRETS_SRC)"; set +a` 读取:
     - `codd`:
       - `check-env`: 校验 `.env` 零敏感键、`.env.secrets` 存在且 `0600` (或收紧)、必填敏感键非空且无 `CHANGE_ME`, 且校验 `MONGO_EXTRA_APPS` 失败时**严禁回显密码段** (仅打印序号或 `db:user`, 顺手修复现存模板 `Makefile.tmpl:82` 的口令回显缺陷);
       - `shell` 与 `tune-linux-host.sh`: `Makefile` 将 `$(SECRETS_SRC)` 作为第 4 位置参数传入 `tune-linux-host.sh` (同时覆盖 `--check` 与 `--apply` 尾部巡检), 脚本在需要连库查 `startupWarnings` 时额外加载 `$4`;
       - 新增安全配方: `make add-extra-app` (从 stdin 读 `db:user:pwd` 原子追加至 `.env.secrets` 并校验无重库, 不经命令行参数防 shell 历史与 `ps` 泄露) 与 `make apply-secrets` (从 stdin 按允许键白名单原地原子更新指定敏感键, 供 `--rotate` / `--rotate-all` 使用)。
     - `redd` (POSIX):
       - `check-env`、`status`、`cli`、`info`、`slowlog` 及 `backup.sh`、`restore.sh`、`bench.sh` 在读取 `.env` 后紧接加载 `.env.secrets`;
       - **`make acl-reload` 必须宿主机侧渲染 + stdin 管道注入 (规避双陈旧陷阱)**:
         > 若在已运行的 `redis` 容器内渲染 `users.acl.tmpl`, 会同时踩中两个致命坑: (1) 容器环境里的 `REDIS_APP_PASSWORDS` / `REDIS_PROBE_PASSWORD` 是容器创建时的旧快照, 不会感知宿主机 `.env.secrets` 的增量或轮换修改; (2) `rsync` 替换 `./users.acl.tmpl` 会换 inode, 单文件 bind mount 在容器重启前仍指向旧 inode!
         >
         > 因此 `make acl-reload` 在**宿主机子 shell** 中读取最新 `./users.acl.tmpl` 与 `./.env.secrets`, 在内存完成占位符替换后经 `podman exec -i` 标准输入原子写入容器内 `/run/redd/users.acl` (`0600`, UID `999`) 并同步刷新 `/run/redd/probe.pass` (`0600`, UID `999`), 随后执行 `redis-cli ... ACL LOAD`, 实现 100% 零停机、零旧环境变量、零单文件挂载 inode 钉死与零 `ps` 泄密。
       - 新增安全配方: `make add-app` (stdin 原子追加/校验 `REDIS_APP_PASSWORDS`) 与 `make apply-secrets` (stdin 白名单原地原子更新)。
     - `redd` Windows (`redd.ps1` / `redd.cmd`):
       - `Import-ReddEnv` 合并加载 `.env` 与 `.env.secrets` (校验 `.env` 零敏感键、`.env.secrets` 存在);
       - `Protect-SecretPath` 仅对 `.env.secrets` 收紧当前用户 SID NTFS ACL;
       - 对称新增 `.\redd.cmd acl-reload` (PowerShell 内存渲染 `users.acl.tmpl` + `.env.secrets` 后经 `exec -i` stdin 注入 `/run/redd/users.acl` 与 `/run/redd/probe.pass` 再 `ACL LOAD`)、`.\redd.cmd add-app` 与 `.\redd.cmd apply-secrets`。
3. **Kubernetes (Helm) 隔离与兼容**:
   - 保持 `values.generated.yaml` 零明文与 `existingSecret` 语义不变;
   - **首次创建 (无锁且未配置外部 `existingSecret`)**: 生成首次 `create-secret.sh` (`0700`), `deploy.sh` 先用 `kubectl -n "$NS" get secret "$SECRET_NAME"` 判定 (仅当明确 `NotFound` 时调用 `create-secret.sh`, 遇集群不可达/无 RBAC 直接报错退出), 永不意外覆写集群内已存在的 Secret;
   - **二次无敏更新 (锁已存在)**: **不生成 `create-secret.sh`**, `deploy.sh` 仅校验既有 Secret 存在后执行 `helm upgrade --install`;
   - **增量新增业务库/账号 (K8s 零明文 `dist/`)**: 提供**纯无敏** `patch-secret-apps.sh` (`0700`, 模板本身零密码, 从 stdin 或 TTY 遮罩输入读取本次新生成的凭据):
     - `codd`: 读取集群既有 Secret 的 `extra-apps` 键, 校验无重库后原子追加 `db:user:pwd` 并 `kubectl patch/apply` 更新, 随后执行 `deploy.sh` 触发 Helm `post-upgrade` `init-job` 建号;
     - `redd`: 读取集群既有 Secret 的 `users.acl` 键, 追加新业务账号 ACL 行并更新 Secret, 并在指引中附带等 kubelet 同步后对各 Redis Pod 执行 `kubectl -n <ns> exec <release>-<i> -- ... redis-cli ... ACL LOAD` (因 Redis 不会自动热监听 `aclfile` 文件变化), 或对仅修改 `keyPrefix`/`readOnly` 的现有账号提供零改密 `sync-secret-acl.sh` 指引。

#### 4.3.3 四场景完整行为矩阵

> **物理铁律**: 只要本地伴生锁已存在且未传 `--new-fingerprint` (涵盖场景 2、3、4), 无论 Podman 还是 Kubernetes, `dist/` 目录树 **100% 严禁产出 `.env.secrets` 或含明文的 `create-secret.sh`**!

| 场景                                        | 判定条件 (对比清单与伴生锁)                            | `dist/` 产物是否含敏感文件                                        | 同步命令与远端执行指引 (含 3 节点 HA 与 K8s 扇出)                                                                                                                                                                                                                                                                                         | 锁文件变更                                                        |
| ------------------------------------------- | ------------------------------------------------------ | ----------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| **1. 首次创建**                             | 伴生锁不存在, 或显式传 `--new-fingerprint`             | 含首次 `.env.secrets` (`0600`) / K8s 首次 `create-secret.sh`      | 全量 `rsync` / Windows `Copy-Item` 上传 -> `make up && make status` (`.\redd.cmd up`) -> 提醒上线后清理本地 `dist/`                                                                                                                                                                                                                       | 写入新 `<stem>.lock.json` + 登记全局索引                          |
| **2. 二次无敏更新** (改配额/镜像/备份策略)  | 锁存在, 无新增 app, 无用户名变更, 无 `--rotate*`       | **否** (`dist/` 100% 无敏)                                        | `rsync -av --exclude='.env.secrets'` -> `make up` (`redd` 改 `keyPrefix`/`readOnly` 或 `user` 另在**全部节点**执行 `make acl-reload`)                                                                                                                                                                                                     | 更新 `targets` / `provisionedApps` 元数据与 `updatedAt`, 指纹不变 |
| **3. 增量新增业务库/账号**                  | 锁存在, `manifest.apps` 含锁中未登记项, 无 `--rotate*` | **否** (`dist/` 100% 无敏, K8s `patch-secret-apps.sh` 亦从 stdin) | `rsync -av --exclude='.env.secrets'` -> 仅给新增项打印一次性凭据 + stdin 管道命令: `codd` 在**全部节点**执行 `make add-extra-app` (保证从节点备份一致), 再在主节点执行 1 次 `make init`; `redd` 在**全部节点**执行 `make add-app && make acl-reload` (Redis 不复制 ACL)                                                                   | 将新增 app (无密码) 合并进 `provisionedApps` 并更新 `updatedAt`   |
| **4. 显式轮换 (`--rotate`/`--rotate-all`)** | 锁存在且显式传参 (无锁则按场景 1 处理)                 | **否** (`dist/` 100% 无敏, 不覆盖线上 `.env.secrets`)             | `--rotate`: 终端一次性输出受控新密码 (**绝不动 `root`/`keyFile` 或 `admin`/`repl`/`sentinel`**), 指引在**全部节点**通过 stdin 执行 `make apply-secrets` + `make init` (`codd` 主节点 1 次) / `make acl-reload` (`redd` 全节点, 同步刷新 `probe.pass`); `--rotate-all`: 强警告 + 仅打印一次性全量凭据与受控切换指引, 严禁直接 `rsync` 覆盖 | 保留原 `fingerprint`, 仅刷新 `updatedAt`                          |

> **业务账号变更与删除边界处理**:
>
> - **`codd` 主业务库锚定**: `codd` 的 `.env` 区分主库 (`MONGO_APP_DATABASE` / `MONGO_APP_PASSWORD`) 与附加库 (`MONGO_EXTRA_APPS`)。锁文件记录 `primaryAppDb` 锚定首次主库名: 二次更新若调整了 `manifest.apps` 顺序但原主库仍在, 渲染器自动将 `primaryAppDb` 排在首位避免与远端 `MONGO_APP_PASSWORD` 错位; 若删除了原主库, 校验阶段直接报错并给出安全处理步骤。
> - **删除附加业务库/账号**: 若清单移除了锁中已有的非主库 app: `codd` 发出明确告警 (提示远端 `.env.secrets` 中 `MONGO_EXTRA_APPS` 仍含该条目且 `backup.ts` 会继续备份, 如需彻底下线需手动清理远端 `.env.secrets` 与 `mongosh` 删号); `redd` 的 `users.acl.tmpl` 会移除该账号, `make acl-reload` 随即在线撤销其 Redis 登录权限 (同时提示 `.env.secrets` 的 `REDIS_APP_PASSWORDS` 遗留项无害可按需清理)。
> - **修改既有账号 `user` 名**: `redd` 因 `REDIS_APP_PASSWORDS` 以逻辑角色名 `app.name` 为键, 修改 `app.user` 无需改密, `make acl-reload` 即可平滑切换新用户名; `codd` 修改既有 `db` 的 `user` 名会触发告警并引导显式 `--rotate` 或使用 `make apply-secrets` + `make init` 同步新账号凭据。

---

### 4.4 服务优先的命名策略、`name` 规范、无参探测与向导补齐

#### 4.4.1 服务优先默认命名与前缀去重

- **默认命名规范**:
  - `codd`: `mongodb-<name>.json` (单默认实例支持 `mongodb.json`), 伴生锁严格一对一为 `<stem>.lock.json` (`mongodb-<name>.lock.json` / `mongodb.lock.json`);
  - `redd`: `redis-<name>.json` (单默认实例支持 `redis.json`), 伴生锁严格一对一为 `<stem>.lock.json` (`redis-<name>.lock.json` / `redis.lock.json`);
  - 同一个宿主机/运维目录下 MongoDB 与 Redis 清单天然并存 (`mongodb-shared.json` + `redis-shared.json`), 服务本身为主角且互不冲突。
- **前缀去重规则** (由 `@iyowei/db-state` `naming.ts` 统一实现):
  - `codd`: 当 `name` 等于 `mongo` 或 `mongodb` 时, 默认文件名为 `mongodb.json`; 当 `name` 以 `mongodb-` 或 `mongo-` 开头时 (如 `mongodb-shared`、`mongo-prod`), 剥离重复前缀后再拼 `mongodb-` -> `mongodb-shared.json`、`mongodb-prod.json`, 绝不拼出 `mongodb-mongodb-shared.json` 或 `mongodb-mongo-prod.json`。
  - `redd`: 当 `name` 等于 `redis` 时, 默认文件名为 `redis.json`; 当 `name` 以 `redis-` 开头时 (如 `redis-cache`), 剥离重复前缀 -> `redis-cache.json`, 绝不拼出 `redis-redis-cache.json`。
  - **目录名与 Helm Release 同步去重**: 全新实例的服务器栈目录、备份目录与默认 K8s `releaseName` 对 `name` 与 `stackPrefix` 重复前缀执行同等去重 (例如 `stackPrefix="mongo"` 且 `name="mongo"` 生成 `mongo-<fp>`, `name="mongodb-shared"` 生成 `mongo-shared-<fp>`; `stackPrefix="redis"` 且 `name="redis-cache"` 生成 `redis-cache-<fp>`); 对已存在伴生锁的实例, 优先沿用锁中记录的既有 `targets[].bundleDirName` / `stackDir` / `backupDir` / `releaseName`, 防止已部署实例目录或 Helm Release 漂移。

#### 4.4.2 `name` 填写引导与同名冲突 4 级智能推导

1. **向导第 1 步文案与默认值改造**:
   - 标签改为「实例标识名」(`Instance identifier`), 默认值统一改为中性词 `shared` (替换原 `codd` 的 `app` 与 `redd` 的 `cache`);
   - 合规校验保持 DNS-1123 标签 (`^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$`, `<= 32` 字符);
   - 提示写明: 该名称将决定默认清单文件名 (`mongodb-<name>.json` / `redis-<name>.json`) 与服务器栈目录前缀, 同一目录可安全并存多份清单; 多应用共用建议按角色/环境/规格命名 (如 `shared`、`prod`、`analytics`、`4g`), 单应用专用填应用名; **常规不硬拼硬件参数**, 避免日后原地升配内存造成文件名漂移。
2. **保存清单遇同名冲突分支**:
   - 检测到目标文件名已存在时, 只读解析既有清单并提供清晰双分支:
     - **选项 1: 原地更新已有实例 (保留指纹)** -> 覆盖同名清单并复用其 `<stem>.lock.json` 的既有 `fingerprint` 与线上凭据;
     - **选项 2: 新建独立实例** -> 自动比对新清单与既有同名清单的差异, 按以下 4 级优先级推导有语义的新默认文件名 (供用户直接确认或 `Tab` 修改):
       1. **宿主机不同** (比对 `nodes[0].sshTarget` 规范主机名 / `nodes[0].host` / `k8s.namespace`, 清洗为合法 DNS 片段) -> `<service>-<name>-<host>.json` (如 `mongodb-shared-woz.json`);
       2. **内存配额不同** (比对 `hardware.memoryGb`) -> `<service>-<name>-<memoryGb>g.json` (如 `mongodb-shared-4g.json`; 小于 1G 如 `0.5` 规范为 `512m`);
       3. **负载特征不同** (比对 `hardware.workload`) -> `<service>-<name>-<workload>.json` (如 `mongodb-shared-write-heavy.json`);
       4. **兜底递增编号** -> `<service>-<name>-2.json` (若仍冲突则递增 `-3`、`-4`... 至目录内唯一)。
   - 上述 1-3 级若推导出的候选名在目录内也已存在, 自动顺延至下一级或追加递增编号确保最终建议名立即可用。

#### 4.4.3 无参执行智能探测

无参运行 `codd` (或 `redd`) 且未指定 `-c/--config` 时, 在当前目录执行确定性探测 (按大小写不敏感严格排除 `*.lock.json`、`*.schema.json` 与 `*.example.json`, 且经 `lstatSync` 跳过符号链接与非普通文件):

1. **精确默认名优先**: 检测 `./mongodb.json` (`redd`: `./redis.json`), 存在则直接选用;
2. **服务前缀通配**: 扫描 `./mongodb-*.json` (`redd`: `./redis-*.json`):
   - 恰好命中 **1 个**: 自动选用并打印 1 行提示已匹配该清单;
   - 命中 **多个**:
     - TTY 交互模式: 展示候选列表 (含 `mode`、目标摘要、伴生锁指纹), 由用户方向键选择;
     - 非 TTY 或 `--json` 模式: 报错 (`AMBIGUOUS_MANIFEST`, 退出码 `1`), 列出全部候选文件路径并提示显式传入路径;
3. **空白目录兜底**: 若以上均无, TTY 交互模式下启动向导 (`wizard`), 非 TTY / `--json` 报错提示运行 `init` 或显式传入清单路径。

#### 4.4.4 `init` 模板与 `.gitignore` 更新

- `codd init` / `redd init` 默认在当前目录 (`cwd`) 导出 (契合 `infra` Git 仓库工作流; 传 `--global-only` 时导出到全局数据目录):
  - 导出 `deploy.schema.json` (保持现有 `$schema` 引用路径向后兼容) 与服务优先参考起步清单 (`codd`: `mongodb-2c2g.example.json`, `redd`: `redis-1c2g.example.json`, 使用 `.example.json` 后缀避免干扰无参 `./mongodb-*.json` / `./redis-*.json` 自动探测, 已存在则跳过覆盖);
  - 更新生成的 `.gitignore` 模板:
    ```text
    dist/
    .env.secrets
    ```
    **不再默认忽略**无敏的 `mongodb*.json`、`redis*.json` 与 `*.lock.json`, 鼓励用户将声明式清单与无敏伴生锁直接纳入 Git 版本控制。

---

## 5. 验收标准与测试矩阵

实施完成后须满足以下全部自动化测试与仓库工程闸门:

### 5.1 安全红线断言测试

1. 递归扫描新生成的 `<stem>.lock.json`、全局 `index.json`、`--global-only` 锁、默认向导清单与二次无敏更新产出的整个 `dist/` 目录树, 断言**零密码字面量、零 `keyFile`、零敏感键名**;
2. 断言任何场景下均不再创建 `.codd-state/`、`.redd-state/` 或 `*.credentials.txt`;
3. 断言一次性凭据卡片与 `--json` `ephemeralCredentials` 严格遵循 4 场景矩阵: 首次/增量新增/`--rotate`/`--rotate-all` 准确输出, 二次无敏更新与 `--dry-run` 严格不输出;
4. 断言清单手写明文密码或 `keyFile` 时, 正式生成与 `--dry-run` 均产出明确安全告警;
5. 断言 `--rotate` 绝不改动 `codd` 的 `root`/`keyFile` 与 `redd` 的 `admin`/`repl`/`sentinel`。

### 5.2 多实例、命名与全局索引测试

1. 不同 `cwd` 执行同一清单绝对/相对路径, 始终锚定清单同目录 `<stem>.lock.json` 并复用同一 `fingerprint`;
2. 同目录两份内部 `name` 相同的清单各自持有独立 `<stem>.lock.json` 与 `fingerprint`, 互不撞车;
3. 前缀去重单测 (`mongo-foo` / `mongodb-foo` / `mongodb` / `redis-cache` / `redis`) 与向导冲突 4 级语义推导单测 (宿主机 -> 内存 -> 负载 -> 递增编号);
4. 无参探测全路径测试 (`mongodb.json` > 唯一 `mongodb-*.json` > 多文件交互选择 / 非交互与 `--json` 报 `AMBIGUOUS_MANIFEST` > 空白目录向导/报错);
5. `codd ls` / `redd ls` (`--json` / `--local`) 正确列出全局实例、标注缺失清单状态, 并在生成与 `--dry-run` 时精准捕获同宿主机 + 同端口 (含 `sentinelPort`、K8s `NodePort` 与跨 `codd`/`redd` 工具联检) 冲突告警;
6. `--global-only` 零当前目录写入验证与 `init` 新 `.gitignore` 验证。

### 5.3 运行时拆分、热重载、K8s 与 `codd migrate --to` 测试

1. **Podman `.env` + `.env.secrets` 加载与防泄密测试**: 验证 `codd` / `redd` `Makefile` 不在顶层 `-include .env.secrets`、`check-env` 拦截 `.env` 混入敏感键且 `MONGO_EXTRA_APPS` 校验失败不回显密码、stdin 驱动的 `make add-extra-app` / `make add-app` / `make apply-secrets` 原子更新并保持 `0600` 权限;
2. **`redd` 在线热重载与轮换测试**: 验证宿主机侧 `make acl-reload` / `.\redd.cmd acl-reload` (经 `exec -i` stdin 注入, 无陈旧容器 env 与 inode 钉死) 以及 `--rotate` 同步刷新 `/run/redd/probe.pass` 后健康检查保持 `healthy`;
3. **K8s 二次更新零明文与增量测试**: 验证锁存在时 K8s `dist/` 不含 `create-secret.sh`, `deploy.sh` 不覆写既有 Secret, 且增量 `patch-secret-apps.sh` 零明文内嵌;
4. **`codd migrate --to <manifest.json>` 适配测试**: 验证无本地明文密码时按 `CODD_TO_PASSWORD` / 本地或 SSH 读取 `.env.secrets` / K8s Secret / 阶段 4 业务账号验真或降级告警路径正常工作。

### 5.4 仓库全量工程闸门

- 运行 `bun scripts/ci.ts` 全链路全绿: `build`、`typecheck`、`test` (Bun 与 Node.js 双运行时冒烟)、`smoke:install`、`lint`、`format-check`、`lint:refs`、`lint:examples`、`lint:deps`、`lint:cli`、`lint:tools`、`lint:platform`、`lint:lockfile`。

---

## 6. 分阶段实施路线图 (已全量落地)

1. **Phase 1: 公共共享底座 (`@iyowei/db-state`) [已完成]**: 搭建 `packages/db-state/` (`fs-guard`、`sensitive-guard`、`lock-file`、`lock-validate`、`global-index`、`naming`、`ephemeral-creds`), 扩展 `packages/{codd,redd}/scripts/build.ts` 与 `verify-release.ts` 阻断私有裸包名进入公开 `.d.ts`, 补齐跨平台单测并通过 `lint:deps` 与 `typecheck`。
2. **Phase 2: `codd` 与 `codd-cli` 改造 [已完成]**: 接入 `@iyowei/db-state`, 彻底移除 `.codd-state/` 与 `*.credentials.txt`, 拆分 Podman `.env` / `.env.secrets` 与 `Makefile` (`add-extra-app` / `apply-secrets`), 改造 K8s 二次更新零明文, 实现一次性终端凭据卡片、服务优先命名、无参探测、向导冲突 4 级推导、`codd ls` 冲突检测与 `codd migrate --to` 4 级运行期凭据适配。
3. **Phase 3: `redd` 与 `redd-cli` 改造 [已完成]**: 对称接入 `@iyowei/db-state`, 彻底移除 `.redd-state/` 与 `*.credentials.txt`, 改造 Podman/Docker 模板去明文化 (`users.acl.tmpl`、`redis.conf`、`sentinel.conf.init`、`.env.secrets`、`Makefile`、`backup.sh`/`restore.sh`/`bench.sh`、`redd.ps1`/`redd.cmd`), 实现 host 侧 `acl-reload` + `/run/redd/probe.pass`、`add-app` / `apply-secrets`、`redd ls` 冲突检测、K8s 二次零明文与 `patch-secret-apps.sh` (`kubectl` 读取 `admin-password` 经 stdin 执行 `AUTH` + `ACL LOAD`), 且 `single`/`k8s-single` 模式仅生成 `admin`/`backup`/`probe` 三组系统口令。
4. **Phase 4: 全链路验收与文档同步 [已完成]**: 补齐安全红线、双运行时与模板回归测试; 同步更新 `codd` / `codd-cli` / `redd` / `redd-cli` 的中英文 README、包内 `cli-surface.md`、`generator-and-formulas.md`、`migration.md` 及新增正式 [ADR 0041](../adrs/0041-non-sensitive-db-state-and-split-credentials.md)。
