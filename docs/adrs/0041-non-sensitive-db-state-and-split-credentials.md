# ADR 0041: 数据库部署工具无敏伴生状态、凭据物理拆分与共享状态底座

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-08
> **关联**: [db-state-and-credential-redesign.md](../designs/db-state-and-credential-redesign.md)、[ADR 0018](../../packages/codd/docs/adrs/0018-profile-engine-separation-and-bundle-generator.md)、[ADR 0038](../../packages/redd/docs/adrs/0038-static-rendered-config-and-acl-v2.md)、[ADR 0040](../../packages/redd/docs/adrs/0040-fingerprint-isolation-and-sentinel-ha-topologies.md)、[包分类与发布协议](../designs/package-classification.md)、[依赖方向纪律](../designs/dependency-direction.md)

---

## 背景

`codd` (MongoDB 9.0 部署装配器) 与 `redd` (Redis 8 部署装配器) 在早期版本中采用「清单 + `.codd-state/` / `.redd-state/` 明文状态目录 + 单一 `.env` / 明文配置文件」模式。在日常多机多实例运维和把基础设施配置纳入 Git 仓库的过程中, 这套旧设计暴露出四类结构性痛点:

1. **开发机长期囤积高敏明文凭据**: `.codd-state/<deployId>.state.json`、`*.credentials.txt`、`.redd-state/<deployId>.state.json` 以及每次重新生成出来的 `dist/` 均在开发机磁盘长期保存明文密码、`keyFile` 与 `users.acl`, 与「密码留在服务器运行期或团队密码库, 本地只保留声明式源码」的运维安全模型冲突。
2. **二次更新与非敏感配置变更耦合**: Podman 侧把 30+ 个非敏感配额参数与 5 个高敏凭据混写在单一 `.env` 中 (`redd` 还将明文分散在 `users.acl`、`redis.conf`、`sentinel.conf.init` 共 4 份文件), K8s 侧每次生成都重新写出带明文的 `create-secret.sh`。导致只改内存/镜像/备份保留天数或增量新增业务库/应用账号时, 面临「要么本地长期存密码, 要么覆盖线上既有凭据」的两难。
3. **状态路径强绑定 `cwd` 且泛化命名易撞车**: 默认 `deploy.json` 与目录级 `.codd-state/<mode>-<name>.state.json` 在同一运维目录并存 MongoDB 与 Redis 清单, 或跨目录重跑同一份清单时缺乏清晰的 1:1 锚定关系; `init` 默认把 `deploy*.json` 整类写入 `.gitignore`, 也阻碍将声明式清单直接提交 Git。
4. **跨工具重复维护底层状态原语**: `codd` 与 `redd` 在软链路径守卫、硬链排他锁、死锁回收、全局 XDG 工作区定位与 `ls` 盘点扫描上存在大量重复实现。

## 备选方案

在定稿前评估并排除了三条路线:

- **保留 `.codd-state/` / `.redd-state/` 并加密落盘 (如引入本地 passphrase 或 OS Keychain)**: 显著增加跨平台依赖与非交互 CI 摩擦, 仍未解决服务器运行期 `.env` 混排和二次更新覆盖线上凭据的本质问题。
- **要求用户每次二次更新手工输入全部既有密码**: 违背声明式编译器零心智负担的目标, 且在多应用账号场景下极易出错。
- **保留旧版 `.codd-state/` / `.redd-state/` 迁移器与远端 `make migrate-env` 兼容脚本**: 两套工具当前仅作者个人自用, 维护历史双轨兼容会平白引入大量死代码与双份模板分支, 决定直接切入纯净 v2 架构、不做旧状态迁移。

## 决策

### 1. 抽离仓内私有共享库 `@iyowei/db-state` 并物理守卫 `.d.ts` 零泄漏

新增 `packages/db-state/` (`@iyowei/db-state`, `"private": true`, `"clisRole": "shared-lib"`, 零第三方运行时依赖, Bun/Node 双运行时兼容), 统一收敛六类底层原语:

- `fs-guard.ts`: 祖先链软链防御 (兼容 macOS 大小写不敏感 `/var`/`/tmp`/`/etc` 系统根链接)、空路径与 NUL 拦截、硬链排他锁与过期 `.reclaim` 回收、原子写 (`0644`/`0600`);
- `sensitive-guard.ts`: 无敏落盘物理红线断言 (`assertNoSensitiveKeys`) 与清单手写明文凭据风险告警 (`detectManifestPlaintextSecrets`);
- `lock-file.ts` / `lock-validate.ts`: Schema v2 无敏伴生锁 (`<stem>.lock.json`) 读写、校验与增量业务账号 diff;
- `global-index.ts`: 全局 XDG 非敏感索引 (`index.json`) 排他读写、`ls` 盘点聚合、跨 `codd`/`redd` 工具的同宿主机+端口 (含 `sentinelPort` 与 K8s `NodePort`) 冲突预警;
- `naming.ts`: 服务优先默认命名 (`mongodb-<name>.json` / `redis-<name>.json`)、前缀去重、无参智能探测与向导同名冲突 4 级语义推导;
- `ephemeral-creds.ts`: 一次性凭据载荷与脱敏摘要辅助。

`@iyowei/codd`、`@iyowei/redd`、`@iyowei/codd-cli`、`@iyowei/redd-cli` 仅在 `devDependencies` 中引用 `@iyowei/db-state`, 构建期内联进各自单文件产物。同时扩展 `packages/{codd,redd}/scripts/build.ts` 与 `verify-release.ts`, 在原有相对路径 `.d.ts` 校验基础上增加「工作区私有包裸名 (`@iyowei/db-state` 等) 零引用」断言, 确保公开库 `dist/**/*.d.ts` 绝不向 npm 下游泄漏私有包路径。

### 2. 「声明式源码 + 领域编译器」双轨布局: 本地无敏伴生锁 + 全局 XDG 索引

彻底移除 `.codd-state/`、`.redd-state/` 与 `*.credentials.txt`, 建立清晰的职责边界:

- **Git 友好声明式源码**: `<dir>/<stem>.json` (服务优先命名, 默认标识名 `shared`) + 1:1 伴生无敏锁 `<dir>/<stem>.lock.json` (`0644`, 仅记录 `fingerprint`、`targets`、系统账号名、`provisionedApps` 列表等非敏感元数据, 写入前强制经过 `assertNoSensitiveKeys`)。`init` 生成的 `.gitignore` 仅忽略 `dist/` 与 `.env.secrets`。
- **全局可检索索引**: 每次正式生成自动将无敏条目登记至 `$XDG_STATE_HOME/<tool>/index.json` (`~/.local/state/<tool>/index.json`, Windows `%LOCALAPPDATA%\<tool>\state\index.json`, 支持 `<TOOL>_STATE_HOME` > `<TOOL>_HOME/state` 覆盖), 支撑 `codd ls`/`redd ls` 全局盘点、跨目录裸名定位与跨工具宿主机+端口冲突预警; 同时提供 `--global-only` 零当前目录写入模式 (锁落 `<stateDir>/instances/<fp>.lock.json`, 产物落 `$XDG_DATA_HOME/<tool>/dist/` 或 `<TOOL>_HOME/dist/`)。
- **一次性凭据交付 (`ephemeralCredentials`)**: 仅在首次建库、增量新增业务账号、`--rotate` 或 `--rotate-all` 真正生成新凭据时, 于终端渲染一次性凭据卡片并在 `--json` 输出显式 `ephemeralCredentials` 载荷; 二次无敏更新与 `--dry-run` 严格不输出任何凭据。`--rotate` 严禁轮换集群身份根凭据 (`codd` 的 `root`/`keyFile`, `redd` 的 `admin`/`repl`/`sentinel`)。

### 3. 运行时凭据物理拆分与零明文热重载

- **Podman / Docker 双文件拆分**:
  - `.env`: 纯非敏感参数, 每次二次更新可安全覆盖;
  - `.env.secrets` (`0600`): **仅**在首次生成 (或 `--new-fingerprint`) 时落盘于 `dist/`, 部署后由服务器长期持有; 二次无敏更新、增量加应用与 `--rotate`/`--rotate-all` 均不再产出 `.env.secrets` (`dist/` 100% 零明文), 杜绝误覆写线上口令。
  - `codd` 与 `redd` 的 `Makefile` 严禁顶层 `-include .env.secrets` 与 `export`, `check-env` 物理拦截 `.env` 混入敏感键且校验失败绝不回显凭据字面量; 提供 stdin 驱动的 `make add-extra-app` / `make add-app` / `make apply-secrets` 原地原子维护 `.env.secrets` (`0600`)。
  - `redd` 同步消除 `users.acl`、`redis.conf`、`sentinel.conf.init` 中的静态明文密码: 容器启动与宿主机侧 `make acl-reload` / `.\redd.cmd acl-reload` 经 stdin 注入变量渲染 `/run/redd/users.acl`、`/run/redd/repl-auth.conf` 与 `/run/redd/probe.pass`, 实现无陈旧 env、无 inode 钉死的在线热重载与健康检查探针平滑轮换。
- **Kubernetes Helm 二次更新零明文**: 伴生锁已存在或显式配置 `existingSecret` 时, `dist/` 不再产出 `create-secret.sh`, `deploy.sh` 仅做 `NotFound` 安全校验; 增量新增业务账号时产出零明文内嵌的 `patch-secret-apps.sh` 引导在目标集群原地补写 Secret。
- **保留并适配 `codd migrate --to <manifest.json>`**: 数据库迁移子命令继续保留, 改为读取 `<stem>.lock.json` 与运行期 4 级凭据来源 (`CODD_TO_PASSWORD` -> 本地/SSH `.env.secrets` -> K8s Secret -> 交互输入), 彻底解除对旧 `.codd-state/` 明文密码的依赖。

## 后果

- **正面**: 开发机与 Git 仓库实现零明文凭据常驻, 二次修改硬件配额、镜像版本或增量扩应用不再误覆写线上口令; 同目录自然并存 `mongodb-*.json` 与 `redis-*.json`, 支持无参智能探测与向导 4 级冲突命名; 跨 `codd`/`redd` 统一底座消除重复代码, 并通过 `.d.ts` 私有包零泄漏、无敏落盘红线与全链路自动化回归测试守卫。
- **代价**: 本次为破坏性架构升级, 不提供旧版 `.codd-state/` / `.redd-state/` 或远端单 `.env` 的自动迁移器 (已按作者明确决策舍弃); 首次或轮换输出的一次性凭据需由运维侧在当次部署或密码库中妥善记录, 无法再次从本地锁文件回查。
