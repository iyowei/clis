# @iyowei/redd 生成器规格详解: 输入清单、计算公式、安全与状态模型、四拓扑产物及编程接口

> **状态**: 已定稿 (Accepted)
> **日期**: 2026-12-07
> **标签**: [架构, 公式引擎, Redis, ACL]
> **影响范围**: [packages/redd/, packages/redd-cli/]

## 修订记录

| 日期       | 修订                                                                                                                                                                                                                                                                                    |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-07 | 初稿: 沉淀 Redis 7.4 四拓扑部署模型、COW 预留 `maxmemory` 公式、四层内核联动、Redis 7 ACL v2 与指纹隔离规范                                                                                                                                                                             |
| 2026-12-07 | 同步: 补齐 25 项清单字段、状态锁与原子提交、四拓扑加固产物、运维脚本、公开 API 及 `4C/8G` 内核示例边界                                                                                                                                                                                  |
| 2026-12-07 | 升级: 默认镜像对齐至 Redis 8 (`redis:8.12.1`), 补充异步 `io-threads` 与 ACL v2 分类兼容说明                                                                                                                                                                                             |
| 2026-12-07 | 扩展: 支持 `nodes[].os: "windows"` 本地/桌面部署, 新增原生 `redd.ps1` / `redd.cmd` 运维脚本                                                                                                                                                                                             |
| 2026-12-08 | 重构: 切入 `@iyowei/db-state` 无敏伴生锁 (`<stem>.lock.json`)、全局无敏索引、`.env`/`.env.secrets` 物理拆分、零明文 `users.acl.tmpl`/`redis.conf`/`sentinel.conf.init` 与宿主机侧 `acl-reload` ([ADR 0041](../../../../docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)) |

## 一、设计准则、生成管线与模板资产

[`packages/redd/template/`](../../template) 维护唯一参数化模板源, 构建期封装进 `packages/redd/assets/template/` (附 `assets/manifest.json` 锚点校验) 并同步至 `packages/redd-cli/assets/template/`。用户工作目录 `dist/` 只输出目标环境运行所需的自包含部署文件, 且全部宿主目录、备份路径、容器、卷、网络、Helm Release、Linux `sysctl.d`/`limits.d` 文件与 macOS 定时任务均嵌入 12 位唯一十六进制指纹码 (`randomBytes(6).toString('hex')`), 保证同机多实例 100% 零命名冲突。核心架构决策见 [ADR 0038](../adrs/0038-static-rendered-config-and-acl-v2.md)、[ADR 0039](../adrs/0039-hardware-derived-redis-sizing-and-kernel-alignment.md) 与 [ADR 0040](../adrs/0040-fingerprint-isolation-and-sentinel-ha-topologies.md)。

主入口 `generateBundle` ([generate.ts](../../src/generate.ts)) 按五阶段确定性管线驱动生成: 读取并白名单校验 `redis-*.json` 清单 -> 由硬件配额与持久化模式推导容器、Kubernetes、Redis 8 与四层内核参数 -> 在 `<stem>.lock.json` 排他写锁内规划指纹与按需生成的一次性高熵凭据 (`--dry-run` 仅只读测算, 零凭据输出) -> 经双语零残留模板引擎渲染零明文目标拓扑与运维脚本至暂存目录 -> 通过逐段路径守卫完成无敏伴生锁落盘、产物目录原子切换与全局 XDG 索引登记。

模板定位、资产载体还原与严格渲染分别由 [assets.ts](../../src/assets.ts) 与 [render.ts](../../src/render.ts) 单源维护:

- **点号载体名映射 (`ASSET_CARRIERS`)**: 包管理器 (npm / yarn / pnpm / bun) 在打包或解包阶段容易静默剔除以 `.` 开头的模板文件, 因此构建与读取两端共用单一映射表 `.env.tmpl` <-> `env.tmpl`、`.env.secrets.tmpl` <-> `env.secrets.tmpl`、`.helmignore` <-> `_helmignore`。`resolveTemplateFilePath` 读取模板时优先匹配无点载体文件名 (`assets/template/`), 缺失时回退原始文件名 (`template/`), 并拦截空路径、绝对路径、盘符前缀、NUL 字节、`.`/`..` 段与模板目录逃逸。
- **模板根解析优先级 (`resolveTemplateRoot`)**: 依次按 `options.templateDir` (在 `generateBundle` 中相对 `workDir` 解析) > 环境变量 `REDD_TEMPLATE_DIR` > 构建资产 `assets/template/` > 开发态源码 `template/` 定位。向上逐级查找包根最多 8 层, 须同时命中 `package.json` 与模板锚点 (`podman/podman-compose.yml.tmpl` 及 `helm/Chart.yaml`, 资产态另验 `assets/manifest.json`), 兼容源码态、API 产物态、CLI 打包态与 npm 装包态。
- **双语裁剪与零残留渲染 (`renderTemplate`)**: 替换占位符前先按 `locale` (`zh` | `en`) 裁剪 `{{#zh}}...{{/zh}}` 与 `{{#en}}...{{/en}}` 区块, 再严格替换全部大写蛇形占位符 `{{UPPER_SNAKE}}`。任意必填变量缺失或渲染后残留未替换花括号 (`{{` 或 `}}`) 一律抛 `TemplateRenderError`, 仅显式放行 Go/Helm 模板格式表达式 `{{.Field}}` (如 `podman ps --format '{{.Names}}'`), 避免运维命令误报。

## 二、用户输入清单 (`redis-*.json`) 与校验契约

包内内置 1C2G 起步参考示例 [redis-1c2g.example.json](../../template/schema/redis-1c2g.example.json) 与完整 JSON Schema [deploy.schema.json](../../template/schema/deploy.schema.json) (经 `redd init` 一键导出)。完整命令面、4 步向导、无参探测、退出码与 `--json` 输出规格见 [CLI 命令面与交互契约](../../../redd-cli/docs/designs/cli-surface.md), 常用命令如下:

```shell
redd wizard
redd init
redd redis-shared.json --dry-run
redd redis-shared.json --rotate
redd redis-shared.json --rotate-all
redd redis-shared.json --new-fingerprint
```

### 清单顶层字段规格 (25 项)

顶层对象及全部子对象均由 [validate.ts](../../src/validate.ts) 执行严格白名单校验 (`additionalProperties: false`), 禁止手写 `fingerprint` 或 `overrides`, 发现未知字段或禁用字段即抛 `ConfigError`:

| 字段               | 必填        | 默认行为                                  | 说明                                                                                                                                          |
| ------------------ | ----------- | ----------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| `$schema`          | 否          | 留空不影响运行                            | 字符串, 可选指向 `./deploy.schema.json` 以启用编辑器智能校验                                                                                  |
| `mode`             | 是          | 无                                        | `single` \| `sentinel` \| `k8s-single` \| `k8s-sentinel`                                                                                      |
| `name`             | 是          | 无                                        | 实例逻辑名 (DNS-1123 标签 `^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$`, `<= 32` 字符)                                                                  |
| `stackPrefix`      | 否          | `"redis"`                                 | 目录、容器、卷、网络与 Release 命名前缀 (DNS-1123 标签, `<= 32` 字符)                                                                         |
| `hardware`         | 否          | `1C / 2G / 20G / cache` (告警)            | `{ cpuCores, memoryGb, diskGb, workload?, expectedAppConnections? }`, 边界详见「硬件边界、负载类型与低内存告警」                              |
| `persistence`      | 否          | `"memory-only"`                           | `memory-only` \| `rdb` \| `aof` \| `hybrid`                                                                                                   |
| `maxmemoryPolicy`  | 否          | 按 `persistence`/`workload` 自动推导      | `allkeys-lru` \| `allkeys-lfu` \| `volatile-lru` \| `volatile-lfu` \| `allkeys-random` \| `volatile-random` \| `volatile-ttl` \| `noeviction` |
| `databases`        | 否          | `16`                                      | Redis 逻辑数据库数量 (整数 `1-128`)                                                                                                           |
| `imageName`        | 否          | `"redis"`                                 | OCI 镜像仓库名 (`^[A-Za-z0-9][A-Za-z0-9._/:-]{0,254}$`, 禁 `..`)                                                                              |
| `imageTag`         | 否          | `"8.12.1"`                                | OCI 镜像标签, 支持 `<tag>@sha256:<64hex>` 或 `@?sha256:<64hex>` 摘要钉死 (Podman 与 Helm 同步识别连接符)                                      |
| `tz`               | 否          | `"Asia/Shanghai"`                         | IANA 时区标识, 注入容器 `TZ` 环境变量                                                                                                         |
| `port`             | 否          | `6479`                                    | Redis TCP 监听端口 (`1024-65535`; 命中 `6379`/`16379`/`26379` 或 `>= 32768` 告警)                                                             |
| `hostPort`         | 否          | 等于 `port`                               | Podman `bridge` 模式宿主机映射端口 (`1024-65535`); `sentinel` 或 `networkMode=host` 强制等于 `port`                                           |
| `sentinelPort`     | 否          | `26479`                                   | Sentinel TCP 监听端口 (`1024-65535`); 哨兵模式禁与 `port` 相同, 默认扫描/临时区间告警                                                         |
| `masterName`       | 否          | `"mymaster"`                              | Sentinel 监控主节点名 (`^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$`)                                                                                   |
| `networkMode`      | 否          | `"bridge"`                                | Podman 容器网络模式: `"bridge"` (隔离桥接) 或 `"host"` (宿主机网络栈, macOS 节点禁用)                                                         |
| `multiNetAlias`    | 否          | `false`                                   | 仅 `single` + `bridge` 生效: `true` 时省略通用 `redis` 网络别名, 仅保留 `<stackPrefix>-<fp>` 防跨多隔离网重名                                 |
| `keepDaily`        | 否          | `7`                                       | `backup.sh` 每日备份保留份数 (整数 `>= 1`)                                                                                                    |
| `keepWeekly`       | 否          | `4`                                       | `backup.sh` 周日长期归档保留份数 (整数 `>= 0`, `0` 禁用周备)                                                                                  |
| `backupMinFreeMb`  | 否          | 按 `diskGb` 5% 自动推导 (`512-10240`)     | 备份前最小可用空间门禁 MiB (整数 `>= 0`, `0` 禁用)                                                                                            |
| `backupMaxTotalMb` | 否          | 按 `diskGb` 1.5x 自动推导 (`2048-524288`) | 备份目录总容量软告警阈值 MiB (整数 `>= 0`, `0` 禁用)                                                                                          |
| `apps`             | 是          | 无 (至少 1 项)                            | `[{ name, user, password?, keyPrefix?, readOnly?, subscribeChannels? }]`                                                                      |
| `auth`             | 否          | 5 系统默认用户名 + 自动 24 位 hex 密码    | 系统 ACL 用户名/密码覆盖与 `existingSecret` 引用 (11 项可选字段, 详见「嵌套子字段规格 (`auth` / `nodes[]` / `k8s`)」)                         |
| `nodes`            | Podman 必填 | `single` 1 项 / `sentinel` 3 项; K8s 忽略 | Podman 宿主机节点数组 (`os`、`backupDir` 必填, `sentinel` 另必填私网 `bindIp`, 详见「嵌套子字段规格 (`auth` / `nodes[]` / `k8s`)」)           |
| `k8s`              | 否          | K8s 拓扑生效                              | Kubernetes Helm 发布、`namespace`、`releaseName`、`serviceType` 与 `NetworkPolicy` 配置 (详见「嵌套子字段规格 (`auth` / `nodes[]` / `k8s`)」) |

### 嵌套子字段规格 (`auth` / `nodes[]` / `k8s`)

各嵌套子字段均受 [validate-sections.ts](../../src/validate-sections.ts) 与 [validate-nodes.ts](../../src/validate-nodes.ts) 白名单约束:

- **`auth` (11 项可选字段)**:
  - `adminUsername` (默认 `"admin"`)、`backupUsername` (默认 `"backup"`)、`probeUsername` (默认 `"probe"`)、`replUsername` (默认 `"repl"`)、`sentinelUsername` (默认 `"sentinel"`): 均须 1-63 位 `[A-Za-z0-9_-]`, 禁 `default` 与 `CHANGE_ME`, 且 5 个系统角色之间不可重复;
  - `adminPassword`、`backupPassword`、`probePassword`、`replPassword`、`sentinelPassword`: 均须匹配 `ALNUM_RE` 且禁 `CHANGE_ME`;
  - `existingSecret`: 外部托管 K8s Secret 名 (合规 DNS-1123 子域名 `<= 253` 字符, 或空串 `""`)。
- **`nodes[]` (8 项字段)**:
  - `os` (必填): `"linux"` | `"macos"` | `"windows"`;
  - `backupDir` (必填): 目标宿主机安全绝对路径 (POSIX 匹配 `SAFE_ABS_PATH_RE`, Windows 匹配盘符绝对路径 `SAFE_WIN_ABS_PATH_RE`);
  - `name` (可选): 节点标识 (`single` 默认 `"main"`, `sentinel` 默认 `"node1"`..`"node3"`), 匹配 `^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$` (禁 `..`), 节点间唯一;
  - `bindIp` (可选 / `sentinel` 必填): 合法 IPv4; `single` 默认 `"127.0.0.1"`, `sentinel` 必填私网/WireGuard IP 且禁 `127.0.0.1`/`0.0.0.0` 并保证三节点唯一;
  - `host` (可选): 对外宣告地址或主机名 (`single` 默认 `"127.0.0.1"`, `sentinel` 默认等于 `bindIp`), 节点间唯一;
  - `sshTarget` (可选): SSH 目标或命令 (如 `ops@10.0.0.10` 或 `ssh -p 2222 -i ~/.ssh/id_ed25519 ops@10.0.0.10`), 供渲染上传/启动指引; Windows 本地部署留空时直接就地启动;
  - `stackDir` (可选): 目标宿主机栈部署绝对路径 (同 `backupDir` 校验; POSIX 省略默认 `~/srv/stacks/<dirName>`, Windows 本地无 SSH 省略时默认直接于产物目录运行);
  - `podmanBin` (可选): 容器命令名或绝对路径 (默认 `"podman"`, 支持 `"docker"` / `"docker.exe"` 或安全绝对路径; macOS `.plist` 回退探测 `/opt/homebrew/bin/podman`, Windows `redd.ps1` 在默认 `podman` 缺失时自动回退探测 `docker`, 禁 `..` 与 Shell 元字符)。
- **`k8s` (9 项可选字段)**:
  - `namespace`: 默认 `"data"` (DNS-1123 标签 `<= 63` 字符);
  - `releaseName`: 默认按 `<stackPrefix>-<name>-<fp>` 生成并优先截断前缀永不截断 12 位指纹, 强制上限 **43 字符** (保证 `<fullname>-sentinel` `<= 52` 字符, 叠加 StatefulSet 修订哈希后不超 K8s 63 字符标签硬顶);
  - `storageClass`: 默认 `""` (集群默认 StorageClass, DNS-1123 子域名 `<= 253` 字符);
  - `serviceType`: `"ClusterIP"` (默认) | `"NodePort"`;
  - `nodePort`: Redis NodePort (`30000-32767`, 默认 `30479`);
  - `sentinelNodePort`: Sentinel NodePort (`30000-32767`, 默认 `30579`; `k8s-sentinel` + `NodePort` 时不得与 `nodePort` 相同);
  - `podAntiAffinity`: `"hard"` | `"soft"` (`k8s-sentinel` 默认 `"hard"`, `k8s-single` 默认 `"soft"`, 仅 `replicaCount > 1` 时开启);
  - `existingSecret`: 外部托管 K8s Secret 名 (DNS-1123 子域名 `<= 253` 字符; 默认空串时 `values.generated.yaml` 自动填 `<releaseName>-auth` 并由 `create-secret.sh` 创建);
  - `enableNetworkPolicy`: 布尔值, 默认 `false`。

### 清单安全读取与硬校验不变量

除字段格式外, 入口读取与校验引擎强制守卫以下文件安全与跨字段不变量:

- **清单文件安全读取 (`readManifestFileText`)**: 读取 JSON 清单时强制校验目标为普通文件 (拦截 FIFO 与目录, 防阻塞挂死) 且体积 `<= 2 MiB`, 解析前自动剥离 UTF-8 BOM (`\uFEFF`), 非法时直接抛 `ConfigError`。
- **禁止手写 `overrides` 与 `fingerprint`**: 两项字段完全归公式引擎与无敏伴生锁 `<stem>.lock.json` 管理, 出现即抛 `ConfigError`; 若清单手写明文 `auth.*Password` 或 `apps[].password`, 校验阶段发出明确安全警告提醒改由工具自动生成并留存服务器运行期。
- **系统核心目录黑名单 (`validateSafeAbsPath`)**: POSIX 节点拦截根 `/`、`.`/`..` 段、Shell 元字符、占位路径 `/path/to`, 以及通用受保护目录 (`/proc`、`/sys`、`/dev`、`/boot`、`/etc`、`/private/etc`、`/bin`、`/sbin`、`/lib`、`/lib64`、`/usr/bin`、`/usr/sbin`、`/usr/lib`、`/usr/lib64`), `node.os === 'macos'` 额外大小写无关拦截 `/System` 与 `/Applications`; `node.os === 'windows'` 强制安全盘符绝对路径 (`SAFE_WIN_ABS_PATH_RE`, 如 `C:/Users/dev/redd-backups` 或 `D:\backups\redd`), 拦截驱动器根目录 (`C:\`)、盘符相对路径 (`C:foo`)、UNC/设备前缀、受保护系统目录 (`Windows`、`ProgramData`、`System32`、`Recovery`、`PerfLogs`、`Boot`、`path/to`) 及 Windows 保留设备名 (`CON`/`PRN`/`AUX`/`NUL`/`COM1-9`/`LPT1-9`)。
- **拓扑与网络硬约束**: `sentinel` 强制恰好 3 节点、无完全重复节点定义、`bindIp` 禁 `127.0.0.1` 与 `0.0.0.0`、`hostPort === port`、`sentinelPort !== port`; `networkMode=host` 强制 `hostPort === port` 且禁止 `node.os === 'macos'` 与 `node.os === 'windows'` (两者容器均运行在 VM 内, 不支持宿主机网络栈); `sentinel` 搭配 `macos` 或 `windows` 时均输出跨平台端口转发提醒; `k8s-*` 即使忽略节点生成, 若清单附带 `nodes` 仍校验 `nodes` 结构合法性。
- **`existingSecret` 一致性**: `auth.existingSecret` 与 `k8s.existingSecret` 同时非空时必须完全相同, 冲突即抛 `ConfigError`。
- **`sshTarget` 净化与远端路径幂等推导 ([ssh.ts](../../src/ssh.ts))**: `parseSshInput` 拒绝控制字符 (`< 0x20` 或 `0x7f`) 及 Shell 元字符 (反引号及 `;|$&()<>'"\`), 禁止直接传 `-F` / `-J` (防 `rsync` 跳转或配置文件丢失, 应改用 `~/.ssh/config` 主机别名), 拒绝附带远程命令或多余主机参数, 并校验 `-p` (`1-65535`)、`-i` 私钥路径 (禁 `..` 与 `-` 开头) 与 `-l` 用户名。远端目录经 `resolveServerBackupDir` / `resolveServerStackDir` 按 POSIX 或 Windows 盘符风格严格幂等推导: 无论传入根目录、旧无指纹路径 (`<prefix>-<name>`) 还是已含指纹路径, 均归一为 `<base>/<prefix>-<name>-<fp>[-<nodeName>]` (Windows 使用 `\`); `deriveRemoteHome` 从 `/Users/<user>`、`/home/<user>`、`/root` 或 `<Drive>:\Users\<user>` 推导家目录。

### 安全端口推荐 (`recommendSafePort`) 与软告警边界

- **安全端口推荐**: `recommendSafePort` 配合 `digitalRoot` 从 `10002-29997` 区间按步长 `3` 筛选十进制数根为 `{3, 6, 9}` 的 5 位端口, 天然低于 Kubernetes NodePort 区间 (`30000-32767`) 与系统临时端口 (`>= 32768`), 且避开 `6379` (低于下界)、`26479` (数根为 `1`) 以及显式排除的 `16379` (Cluster 总线)、`26379` (Sentinel 默认)、`27017`-`27020` (MongoDB)、`11211`、`15672` 等基础设施与常见扫描端口。
- **非阻断软告警 (`warnings[]`)**: `k8s.serviceType=NodePort` 且 `enableNetworkPolicy=true` 时输出安全提示 (说明已放行暴露端口入站防 NodePort 断流, 提醒配合节点防火墙或安全组限制来源 CIDR); 另覆盖 `bindIp=0.0.0.0`、`sentinel` + `macos` `gvproxy` 端口转发风险、默认/临时端口、策略错配、低内存、连接数封顶、`--rotate-all` 与 Windows NTFS 权限告警。

## 三、资源配额计算与四层内核联动公式

清单通过校验后, [formulas.ts](../../src/formulas.ts) 根据硬件配额 `hardware: { cpuCores, memoryGb, diskGb, workload?, expectedAppConnections? }` 与持久化模式 `persistence`, 确定性推导全套容器、Kubernetes、Redis 8 与 Linux 内核参数。

### 硬件边界、负载类型与低内存告警

`computeSizing` 执行推导前先校验硬件边界常量 `HARDWARE_BOUNDS`, 越界或枚举非法直接抛 `SizingError` (清单校验阶段由 `validate.ts` 抛 `ConfigError`):

- `cpuCores`: `0.5-256` 核 (有限数字);
- `memoryGb`: `0.5-1024` GiB (有限数字);
- `diskGb`: `5-65536` GiB (有限数字);
- `workload`: `cache` | `balanced` | `write-heavy` | `read-heavy`, 省略时默认 `cache`;
- `expectedAppConnections`: 可选预期应用并发连接数, 须为 `>= 1` 的安全整数 (`1` 至 `Number.MAX_SAFE_INTEGER`);
- `persistence`: `memory-only` (默认) | `rdb` | `aof` | `hybrid`;
- **低内存告警阈值**: 当 `memoryGb < 1`, 或启用持久化 (`persistence !== 'memory-only'`) 且 `memoryGb < 2` 时, `warnings[]` 输出低内存风险告警, 提示预留足够的 `fork()` 写时复制 (COW) 空间。清单完全省略 `hardware` 时, `generateBundle` 自动回落至 `1C / 2G / 20G (cache)` 起步基线并记录告警。

### 全量派生公式汇总与典型规格对照

全部容器、Kubernetes、Redis 与 Linux 内核派生项按以下公式推导 (示例列统一对照 `1C/2G/20G cache memory-only` 与 `4C/8G/50G balanced aof` 两组完整规格):

| 参数                             | 计算公式与工程依据                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | 典型示例 (`1C/2G/20G cache memory-only` -> `4C/8G/50G balanced aof`)                                                                                                                                                  |
| -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `CPU / RAM 与 K8s QoS`           | `cpuLimit = cpuCores < 2 ? roundMilli(cpuCores x 0.9) : roundMilli(cpuCores)` (2 核以下预留 10% 给 OS); Podman 内存软保护 `memoryReservation = memoryGb <= 2 ? min(memoryGb, 1) : max(1, roundQuarter(0.5 x memoryGb))`; K8s 全规格设 `k8sRequestCpu === cpuLimit`、`k8sRequestMemory === k8sLimitMemory === memoryGb`, 且 `init-config` 与 `init-sentinel` 均声明 `requests == limits` (`100m / 64Mi`), Redis StatefulSet 实现真正的 **Guaranteed QoS** 防 OOM 驱逐 (Sentinel 主容器维持轻量 `100m/128Mi` -> `500m/256Mi` Burstable QoS) | `0.9C / 2g (res 1g), K8s 0.9C/2Gi` -> `4C / 8g (res 4g), K8s 4C/8Gi`                                                                                                                                                  |
| `maxmemory`                      | 纯内存 `memory-only`: `<= 2G` 取 `75%`, `> 2G` 取 `80%`; 持久化 (`rdb`/`aof`/`hybrid`): `write-heavy` 取 `60%`, 其余取 `70%` (预留 30%-40% 物理内存吸收 `BGSAVE`/AOF rewrite 写时复制 COW 峰值); 向下 1 MiB 对齐且保底 `128 MiB` (`134217728 B`), 以精确字节数落盘 `redis.conf` 避开 `mb`/`m` 进制歧义; Helm [configmap.yaml](../../template/helm/templates/configmap.yaml) 通过 `{{ .Values.redis.maxmemoryBytes \| int64 }}` 输出精确整数防科学计数法                                                                                   | `1536 MiB` (`1610612736 B`) -> `5734 MiB` (`6012534784 B`; `write-heavy` `4915 MiB`)                                                                                                                                  |
| `maxmemory-policy`               | 未显式指定时: `memory-only` 或 `workload=cache` 默认 `allkeys-lru`; 持久化非缓存 (`balanced`/`write-heavy`/`read-heavy`) 默认 `noeviction`。注意: 省略 `workload` 时默认回落为 `cache`, 即使启用持久化仍默认选 `allkeys-lru`; 显式错配 (`memory-only` + `noeviction` 或持久化 + `allkeys-*`) 触发告警                                                                                                                                                                                                                                     | `allkeys-lru` -> `noeviction`                                                                                                                                                                                         |
| `io-threads`                     | `cpuCores < 4` 强制 `1` (`io-threads-do-reads no`, 避免低核上下文切换损耗); `cpuCores >= 4` 取 `clamp(floor(cpuCores x 0.75), 2, min(8, floor(cpuCores) - 1))`, 始终至少留 1 核给 OS 与持久化子进程。Redis 8 异步 I/O 线程原生同时处理读写, 保留写入 `io-threads-do-reads` 在 Redis 8 下为无害兼容项, 兼顾手动指定 `7.4.x` / Valkey 镜像                                                                                                                                                                                                  | `1 (no)` -> `3 (yes)`                                                                                                                                                                                                 |
| `后台维护与碎片整理`             | `cpuCores >= 2` 开启全套 `lazyfree-*` 与 `jemalloc-bg-thread yes`; `cpuCores >= 2 && memoryGb >= 2` 开启 `activedefrag yes` (ignore `100mb`, threshold `15/90`, cycle `1-25`); 单核全部关闭杜绝主事件循环延迟毛刺                                                                                                                                                                                                                                                                                                                         | 全关 (`no`) -> 全开 (`yes`)                                                                                                                                                                                           |
| `连接、队列与句柄`               | 基线 `base = clamp(floor500(memoryGb x 1000), 1000, 50000)`, 硬顶 `hardCeiling = clamp(floor500(memoryGb x 2500), 2000, 65000)`; 传入 `expectedAppConnections` 时按 `ceil500(expectedAppConnections x 1.25)` 上浮, 超出硬顶则封顶至 `hardCeiling` 并告警; `nofile = clamp(ceil65536(maxclients + 1024), 65536, 262144)`; `tcp-backlog = clamp(roundUp512(max(2048, round(0.5 x maxclients))), 2048, 16384)`                                                                                                                               | `2000 / 2048 / 65536` -> `8000 / 4096 / 65536`                                                                                                                                                                        |
| `VM 与 PVE 四层内核`             | `vmSomaxconn = max(4096, tcpBacklog x 2)`, `vmTcpMaxSynBacklog = vmSomaxconn`, `vmFileMax = max(262144, nofile x 4)`, `vmNfConntrackMax = clamp(maxclients x 16, 65536, 1048576)`, `vm.overcommit_memory=1`, `vm.swappiness=1`; PVE 宿主机参考 `pveSomaxconn = max(16384, vmSomaxconn x 4)` (下限 `16384`), `pveFileMax = max(1048576, vmFileMax x 4)` (下限 `1048576`), `pveNfConntrackMax = min(4194304, vmNfConntrackMax x 8)` (硬上限 `4194304`)                                                                                      | `VM somaxconn=4096, conntrack=65536; PVE somaxconn=16384, file-max=1048576, conntrack=524288` -> `maxclients 8000 -> VM somaxconn=8192, conntrack=128000 -> PVE somaxconn=32768, file-max=1048576, conntrack=1024000` |
| `复制缓冲、AOF 重写、时钟与停机` | `repl-backlog-size = clamp(round16(memoryGb x 16), 16, 512) MB`; `client-output-buffer-limit replica` 硬限 `max(256, 2 x replBacklog) MB`、软限 `max(64, floor(hard / 4)) MB` (持续 `60s`); `auto-aof-rewrite-min-size = clamp(round32(max(64, maxmemoryMb x 0.1)), 64, 512) MB`; `hz = cpuCores >= 4 ? 20 : 10` (`dynamic-hz yes`); `slowlog-log-slower-than = workload === 'write-heavy' ? 5000 : 10000` us (ConfigMap 同经 `\| int64` 输出); `stop_grace_period`: 纯内存 `15s`, 持久化 `clamp(round(memoryGb x 10), 30, 300)s`         | `repl 32MB / 缓冲 256MB·64MB / AOF 160MB / hz 10 / slowlog 10000us / 15s` -> `repl 128MB / 缓冲 256MB·64MB / AOF 512MB / hz 20 / slowlog 10000us / 80s`                                                               |
| `备份防爆配额与日志轮转`         | `backupMinFreeMb = clamp(round((diskGb x 1024 x 0.05) / 256) x 256, 512, 10240)` MiB; `backupMaxTotalMb = clamp(round((diskGb x 1024 x 1.5) / 1024) x 1024, 2048, 524288)` MiB (两者均可由清单显式覆盖, `0` 禁用); `logMaxSize = diskGb >= 100 ? '100m' : '50m'`                                                                                                                                                                                                                                                                          | `1024 MiB / 30720 MiB / 50m` -> `2560 MiB / 76800 MiB / 50m` (`>= 100G` 取 `100m`)                                                                                                                                    |

> 资源配额、缓存上限、`io-threads` 与内核参数均由 `hardware` 与 `persistence` 严格联动推导, 禁止在清单中手写 `overrides` 覆盖。

### 四层内核联动机制与宿主机调优作用域

四层内核联动不是孤立的 `redis.conf` 调参, 而是从物理宿主机 (Layer 1 PVE) -> 虚拟机/宿主 OS (Layer 2 VM) -> 容器运行时 (Layer 3 `ulimits` 与资源配额) -> Redis 进程 (Layer 4 `tcp-backlog` / `maxclients`) 的因果约束链。缺了上层对齐, Linux 内核会在启动时把 Redis 声明的 `tcp-backlog` 静默截断为 `net.core.somaxconn`, 或在突发连接洪峰下因 `nf_conntrack` 表满直接丢弃 SYN 包。这套四层联动就像四级串联水闸: 下游把闸口拉得再宽, 上游任意一道闸门没同步放开, 流量仍会卡死在最窄的断面。

四层调优按权限边界清晰分工: Layer 4 与 Layer 3 由生成器直接落进 `redis.conf`、Compose 与 Helm 资源声明; Layer 2 由 Podman 产物内的 `tune-linux-host.sh` 在 Linux 宿主机以 `root`/`sudo` 负责持久化 `sysctl.d`、`limits.d` 并即时关闭透明大页 (THP), 跨重启的 THP 防护由 Redis 8 配置项 `disable-thp yes` (进程级 `PR_SET_THP_DISABLE`) 兜底; Layer 1 (PVE / 物理宿主机) 不允许脚本越权改动, 仅在终端打印参考 `sysctl` 供多层虚拟化管理员手工核对 (`tune-linux-host.sh` 的完整写入项与执行规格详见「宿主机调优、生命周期与 K8s 凭据发布脚本」)。

## 四、安全边界、无敏伴生锁 (`<stem>.lock.json`) 与原子落盘模型

ACL 模板与明文渲染、无敏伴生锁与凭据规划、排他写锁、输出路径守卫与原子提交由 [acl.ts](../../src/acl.ts)、[state.ts](../../src/state.ts)、[state-plan.ts](../../src/state-plan.ts)、[state-commit.ts](../../src/state-commit.ts) 与仓内共享私有库 `@iyowei/db-state` ([ADR 0041](../../../../docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)) 协同完成, 共同保证本地零明文凭据常驻、多进程并发零覆盖与异常中断零半成品。

### Redis 8 原生 ACL v2 权限模型 (`users.acl.tmpl` / 运行时 `/run/redd/users.acl`)

所有拓扑均在 `acl.ts` 中首行关闭匿名默认账号 (`user default off`), 彻底替代已弃用的 `rename-command`, 按最小权限拆分为 5 个系统账号与若干业务账号; Podman 产物静态交付零明文占位模板 `users.acl.tmpl` (密码位使用 `${REDIS_*_PASSWORD}` / `${REDD_APP_PWD_<NAME>}`), 由容器启动与宿主机侧 `acl-reload` 在 `/run/redd/users.acl` (`0600`) 运行时渲染:

| 角色       | 生效拓扑                    | 默认用户名 | 实际 ACL 授权规则                                                                                                                                                                                             | 用途说明                                                                                                                                           |
| ---------- | --------------------------- | ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- |
| `admin`    | 全拓扑                      | `admin`    | `~* &* +@all`                                                                                                                                                                                                 | 全权限运维账号, 支持 `CONFIG` / `INFO` / `SLOWLOG` / `MEMORY PURGE` / `ACL`                                                                        |
| `probe`    | 全拓扑                      | `probe`    | `-@all +ping`                                                                                                                                                                                                 | 探活专用账号, 专供容器 `healthcheck` 与 K8s `startupProbe`/`livenessProbe`/`readinessProbe`                                                        |
| `backup`   | 全拓扑                      | `backup`   | `-@all +ping +info +bgsave +lastsave +bgrewriteaof +time`                                                                                                                                                     | 备份专用账号, 仅触发持久化快照与读取状态                                                                                                           |
| `repl`     | `sentinel` / `k8s-sentinel` | `repl`     | `-@all +psync +replconf +ping`                                                                                                                                                                                | 主从复制专用账号 (Redis 8 官方最小复制权限)                                                                                                        |
| `sentinel` | `sentinel` / `k8s-sentinel` | `sentinel` | `resetchannels &__sentinel__:* -@all +ping +info +role +multi +exec +slaveof +replicaof +config +publish +subscribe +unsubscribe +psubscribe +punsubscribe +client +hello +auth +select +readonly +readwrite` | Sentinel 监控、频道选举与故障转移专用账号                                                                                                          |
| `apps[]`   | 全拓扑                      | 业务自定义 | `resetkeys <keyPat> resetchannels <chanPat> <cmdGrant> [(+subscribe +unsubscribe &<ch>...)]`                                                                                                                  | 业务最小权限账号 (`keyPrefix` 约束键与频道, 默认 `+@all -@dangerous -@admin`, `readOnly` 收窄为只读, `subscribeChannels` 声明跨应用只读订阅选择器) |

业务账号 (`apps[]`) 遵循四项硬约束:

- **键空间与频道双隔离 (`keyPrefix`)**: 填写 `keyPrefix` (如 `shop:`, 长度 `<= 64`, 匹配 `^[A-Za-z0-9._:/-]+(?:\*)?$`) 时, 同时生成键模式 `~<prefix>*` 与 Pub/Sub 频道模式 `&<prefix>*` (末尾已含 `*` 不重复追加); 省略或填为空串 `""` 等价不限, 授予 `~*` 与 `&*`。
- **跨应用只读 Pub/Sub 订阅白名单 (`subscribeChannels`)**: 可选声明最多 32 个去重精确频道名 (每个 1-128 位, 严格匹配 `^[A-Za-z0-9._:/-]+$` 且禁止 `__sentinel__:` 前缀与任何通配符/空白/ACL 元字符), 由 `acl.ts` 渲染为 Redis 8 ACL v2 选择器 `(+subscribe +unsubscribe &<ch1> &<ch2>)`, 仅授予跨命名空间只读订阅且禁止跨命名空间 `PUBLISH`; 同步落盘无敏伴生锁并在增删时触发 `acl-reload` 变更告警。
- **危险与管理指令全禁**: `readOnly: false` (默认) 授予 `+@all -@dangerous -@admin`; `readOnly: true` 收窄至 `+@read +@connection +ping +echo +select +hello -@dangerous -@admin`, 彻底拦截 `FLUSHALL` / `FLUSHDB` / `CONFIG` / `KEYS` / `DEBUG` / `SHUTDOWN` / `MONITOR` / `MIGRATE` / `MODULE`。在 Redis 8 中, 内建模块命令同样归入 `@read`/`@write`/`@dangerous`/`@admin` 分类, 因此上述最小权限策略及系统白名单 (`-@all +<cmd>`) 在 Redis 8 下继续生效且无额外放权面。
- **凭据字符集与唯一性**: 所有系统账号 (`auth.*Password`) 与业务账号 (`apps[].password`) 若手动指定密码, 均须严格匹配 `ALNUM_RE` (`^[A-Za-z0-9]+$`) 且禁用占位值 `CHANGE_ME`, 杜绝 ACL 语法空格、换行与引号元字符注入 (并触发明文安全告警); 缺省则按需由 `randomAlnumSecret(12)` 自动生成 24 位十六进制高熵密码并在当次生成通过 `ephemeralCredentials` 一次性返回, 绝不写进 `<stem>.lock.json`。系统保留名 (`default`、`admin`、`backup`、`probe`、`repl`、`sentinel`) 禁止被 `apps[].name` 或 `apps[].user` 占用, 且全部系统与业务用户名全局唯一。

### 无敏伴生锁、全局索引与敏感文件原子写

- 常规模式下每个清单 `<dir>/<stem>.json` 一一对应同目录无敏伴生锁 `<dir>/<stem>.lock.json` (`0644`, 可安全提交 Git; `--global-only` 下落盘于全局 XDG 状态目录 `$REDD_STATE_HOME` / `$XDG_STATE_HOME/redd/instances/<fingerprint>.lock.json`), 仅记录 `schemaVersion: 2`、`tool: "redd"`、`fingerprint`、`mode`、`name`、`targets`、系统 ACL 用户名与 `provisionedApps` 列表, 落盘前经 `@iyowei/db-state` `assertNoSensitiveKeys()` 物理红线校验杜绝任何口令键或字面量进入锁文件或全局 `index.json`。彻底移除 `.redd-state/` 与 `*.credentials.txt`。
- 读取既有伴生锁 (`readInstanceLock`) 自动剥离 UTF-8 BOM 并严格校验 `schemaVersion: 2`、指纹格式、去重后的系统用户名 (拦截 `default`/`CHANGE_ME` 及重复值) 与零敏感键, 任一篡改或损坏直接抛 `ConfigError` 拒载。`--dry-run` 路径只读旧锁测算, 不加锁、不写盘、不输出 `ephemeralCredentials`。
- 仅在首次建库或 `--new-fingerprint` 产出运行期敏感产物 (`.env.secrets` 或初始 `create-secret.sh`, 外部 `existingSecret` 跳过 `create-secret.sh`) 时, 通过 `writeSecretFile` 强制 LF 换行、`openSync(..., 'wx', 0o600)` 临时文件 + `fsyncSync` + `chmod 0600` + 原子 `rename` 落盘 (Windows 遇 `EPERM`/`EACCES`/`EBUSY` 退避重试)。二次无敏更新、增量增业务与 `--rotate`/`--rotate-all` 均不在 `dist/` 输出 `.env.secrets` 或 `create-secret.sh`。

### 凭据生成与轮换矩阵 (`planReddCredentials`)

| 场景 / 轮换模式           | CLI 旗标       | 生成与交付范围                                                        | 保持不变                                           | 交付物与约束                                                                                    |
| ------------------------- | -------------- | --------------------------------------------------------------------- | -------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| 首次建库 (`initial`)      | 无             | 系统账号 (`single` 仅 `admin`/`backup`/`probe`, 哨兵全 5 项) + 全业务 | 无 (新指纹)                                        | 产出 `0600` `.env.secrets` / K8s `create-secret.sh` + 一次性凭据卡片                            |
| 二次无敏更新 (`none`)     | 无             | 零新凭据 (结果省略 `ephemeralCredentials`)                            | `fingerprint` 与服务器既有 `.env.secrets` / Secret | 不产出 `.env.secrets` / `create-secret.sh`, 仅刷新无敏 `.env` 与配置                            |
| 增量新增业务 (`add-apps`) | 无             | 仅为 `apps[]` 中未在锁中登记的新业务账号生成一次性密码                | `fingerprint` 与服务器全部既有系统/业务密码        | 不产出 `.env.secrets`; 提供 `make add-app` + `make acl-reload` / K8s `patch-secret-apps.sh`     |
| 常规轮换 (`apps`)         | `--rotate`     | 全部 `apps[]` + `backup` + `probe`                                    | `fingerprint`、`admin`、`repl`、`sentinel` (铁律)  | `dist/` 零 `.env.secrets`, 一次性展示新口令; 服务器经 stdin `apply-secrets` + `acl-reload` 生效 |
| 全量轮换 (`all`)          | `--rotate-all` | 全部业务账号与当前拓扑全部系统账号 (含 `admin`/`repl`/`sentinel`)     | `fingerprint` (除非叠加 `--new-fingerprint`)       | `dist/` 零 `.env.secrets`, 存在既有锁时输出高危告警; 服务器经 `apply-secrets` + `restart` 生效  |

- **显式清单密码优先**: 清单中显式指定的 `auth.*Password` 或 `apps[].password` 仅作为本次规划值使用并伴随明文安全告警, 绝不写入伴生锁。
- **合并后全局唯一性复验**: 合并历史伴生锁中的系统用户名后, 重新校验 5 个系统角色之间及所有 `apps[].user` 与系统角色之间均无碰撞, 冲突即抛 `ConfigError`。

### 跨平台并发排他写锁 (`withStateLock`)

正式生成全程在 `${stateFile}.lock` 排他锁内执行。这套锁机制不是先建空文件再写入 PID, 而是先在同目录以 `wx` (`0600`) 将完整的 `pid=<pid>\ntoken=<16hex>\ncreatedAt=<ISO>` 写进 `.init.<pid>.<rand>` 临时文件, 再经 `linkSync` 硬链接原子落锁至 `${stateFile}.lock` (仅在底层文件系统返回 `EPERM`/`EXDEV`/`ENOTSUP`/`ENOSYS` 不支持硬链时, 回退直接 `openSync(..., 'wx', 0o600)` 写盘)。缺少「写齐再硬链」时, 并发进程可能在写 PID 之前读到 0 字节文件并误判成遗留空锁强抢; 就像先把门牌字写完整再一次性挂上门钩, 不让旁人看到空白门牌。

- **安全拦截 (fail-closed)**: `inspectLockFile` 通过 `lstatSync` 检查锁路径, 遇到符号链接、目录或其他非普通文件, 或 `lstat` 报错时一律判为不安全并抛 `ConfigError` 拒行; 非空但无法解析有效 PID 的损坏锁文件同样不自动回收, 直接报并发锁冲突等待人工清理。
- **死锁与超时空锁回收**: 锁冲突时最多重试 3 次。仅当锁中 PID (`1..2147483647`) 经 `process.kill(pid, 0)` 确认进程已亡 (`EPERM` 视同进程存活), 或锁文件为 0 字节且 `mtime` 持续 `>= 2000ms` 时判为过期。回收前先竞争获取 `${stateFile}.lock.reclaim` 回收守卫锁, 将旧锁 `rename` 为 `.stale.<pid>.<rand>` 二次复验仍过期后再删并重落锁 (若复验发现已被活进程接管则用 `linkSync` 尝试还回, 严禁 `rename` 覆盖活锁)。
- **归属校验释放**: `finally` 解锁前核对锁文件内 `token` 与当前进程一致才删除, 杜绝误删其他进程的新锁。

### 输出路径守卫与产物目录原子提交回滚

- **未折叠祖先链逐段禁软链 (`@iyowei/db-state` `fs-guard.ts` / [state.ts](../../src/state.ts))**: 所有锁目录、输出目录与目标文件路径在拼接时先通过 `joinRawUncollapsed` 保留未折叠原始段 (防止 `path.resolve` 提前消去 `symlink/..` 造成词法逃逸), 再沿原始路径逐段执行 `lstatSync`, 拒绝任意环节为符号链接或非预期文件类型。仅在 macOS (`darwin`) 上对非叶祖先或标记为父容器的目录 (如 `-o /tmp`, 传入 `treatLeafAsAncestor = true`) 大小写无关豁免系统根链接 `/var`、`/tmp`、`/etc`。
- **平台危险路径拦截**: 拒绝空路径、NUL 字节、目录尾部斜杠、`.`/`..` 叶段、Win32 设备前缀 (`\\?\` / `\\.\`) 与 Windows 盘符相对路径 (`C:foo`)。
- **暂存切换与逆序回滚 ([state-commit.ts](../../src/state-commit.ts))**: 全部部署文件先渲染进 `<outDir>/.redd-staging-<pid>-<rand>/`。提交阶段 `commitStagedBundles` 先复验 `outDir` 与全部 `bundleDirs` 严格落在 `outDir` 之内并创建 `.redd-backup-<pid>-<rand>/`, 原子写入无敏伴生锁 `lockFile` (`0644`), 再逐个将旧目录 `rename` 移入备份目录并把暂存目录 `rename` 切入正式位置。任意一步失败即逆序回滚已切换目录并尽力恢复旧伴生锁; 回滚未完全成功时保留 `.redd-backup-*` 供人工核查, 成功则在 `finally` 经 `removeDirBestEffort` (遇只读子目录先放宽 `0700`) 无抛错清理临时目录。
- **Windows NTFS 权限告警**: 在 `win32` 平台产出 `.env.secrets` 或 `create-secret.sh` 后自动追加告警, 提醒 POSIX `0600` 在 NTFS 上不强制生效, 须使用 `icacls` 核查文件与目录 ACL 仅限当前用户访问。

## 五、四拓扑产物与运维脚本规格

### Podman 单机 (`single`) 与哨兵高可用 (`sentinel`)

Podman 拓扑由 [emit-podman.ts](../../src/emit-podman.ts) 渲染, 严格区分单机与 3 物理节点哨兵部署形态:

- **目录布局、macOS `.plist` 与 Windows 原生运维脚本**:
  - `single`: 输出 `dist/<stackPrefix>-<name>-<fp>/`, 公共包含纯无敏 `.env`、零明文 `users.acl.tmpl`、`redis.conf`、`podman-compose.yml` (均保持无 BOM 纯 LF 以供 Linux 容器挂载), 以及按需产出的 `.env.secrets` (`0600`, 仅首次建库或 `--new-fingerprint` 落盘); Linux / macOS 节点额外输出 `Makefile`、`tune-linux-host.sh` (`0755`)、`backup.sh` (`0755`)、`restore.sh` (`0755`)、`bench.sh` (`0755`); Windows 节点 (`node.os === 'windows'`) 跳过 POSIX 脚本并改出 `redd.ps1` (UTF-8 BOM + CRLF) 与 `redd.cmd` (CRLF);
  - `sentinel`: 输出 3 个独立物理节点目录 `dist/<stackPrefix>-<name>-<fp>-<nodeName>/` (默认 `node1`..`node3`; 首节点为 `primary`, 其余为 `replica` 并预置 `replicaof`), 共用 12 位指纹, 全部包含零明文 `users.acl.tmpl`、`redis.conf` (改用 `include /run/redd/repl-auth.conf`) 与 `sentinel.conf.init` (运行时注入 `requirepass` / `sentinel auth-pass`), 仅首次建库或 `--new-fingerprint` 产出 `.env.secrets` (`0600`);
  - `com.redd.redis-backup-<fp>.plist` 仅在 `node.os === 'macos'` 时生成, 同时支持 `single` 与 `sentinel` 两种拓扑;
  - Windows 原生脚本 [redd.ps1.tmpl](../../template/podman/redd.ps1.tmpl) / [redd.cmd.tmpl](../../template/podman/redd.cmd.tmpl) 覆盖 `check-env`、`up`、`down`、`restart`、`status`、`logs`、`cli`、`info`、`slowlog`、`acl-reload`、`add-app`、`apply-secrets`、`backup`、`drill`、`restore`、`bench`、`schedule-backup` 与 `unschedule-backup`: `Import-ReddEnv` 拒绝 `.env` 中混入敏感键并独立读取 `.env.secrets`, `acl-reload` 经 `ProcessStartInfo` stdin 管道在宿主机侧渲染 `/run/redd/users.acl` 与 `/run/redd/probe.pass` 并下发 `ACL LOAD`。
- **宿主机 `0600` `.env.secrets` 与运行时渲染降权启动**:
  - 宿主机 `.env` 纯无敏可随时安全覆盖, `.env.secrets` 锁定 `0600` 并由 [Makefile.tmpl](../../template/podman/Makefile.tmpl) 的 `check-env` (`up` 前置依赖) 校验文件存在、无敏感键混入 `.env` 且强制 `chmod 0600`; `Makefile` 严禁顶层 `-include .env.secrets` 与 `export`, 所有需密目标在子 Shell 按需加载 `.env.secrets`;
  - 容器通过 `env_file: [./.env.secrets]` 注入运行时口令, 启动脚本将只读挂载的 `users.acl.tmpl` 渲染至容器内 `/run/redd/users.acl` (`0600`), 同时写出 `/run/redd/probe.pass` (`0600`, 供 `healthcheck` 实时读取以兼容在线轮换) 及哨兵 `/run/redd/repl-auth.conf` (`0600`), 随后 `chown -R 999:999 /run/redd /data` 并 `exec gosu redis redis-server ...` 降权接管 PID 1;
  - 宿主机侧 `make acl-reload` / `.\redd.cmd acl-reload` 直接读取宿主最新 `.env.secrets` 与 `users.acl.tmpl`, 经 `exec -i` stdin 将渲染结果原子覆写容器内 `/run/redd/users.acl` 与 `/run/redd/probe.pass` 并执行 `ACL LOAD`, 彻底规避容器旧环境变量与 bind-mount inode 钉死问题;
  - `make add-app` / `make apply-secrets` (及 Windows 对等子命令) 全部经 stdin 读取单条或白名单键值并原子写回 `0600` `.env.secrets`, 零明文进入命令行 `argv`。
- **Compose、Makefile 与 Sentinel 关键参数**:
  - [podman-compose.yml.tmpl](../../template/podman/podman-compose.yml.tmpl) 日志驱动统一采用 `driver: json-file` 且仅声明 `options.max-size` (`50m` / `100m`), 兼顾 Podman 与 Docker Compose; Redis 固定 `mem_swappiness: 0`、`ulimits.nofile` 与基于 `probe` 账号的 `healthcheck`; Sentinel 服务固定轻配额 (`0.5C / 256m`, `reservation 64m`, `stop_grace_period: 15s`);
  - `Makefile` 全部含密目标 (`status`、`cli`、`info`、`slowlog`) 均使用 `@` 静默前缀并通过 shell 级环境变量 `$$REDIS_*_PASSWORD` 经 `-e REDISCLI_AUTH` 透传进容器, 保证 `make -n` 预览与宿主机进程表零明文密码;
  - [sentinel.conf.tmpl](../../template/podman/sentinel.conf.tmpl) 固化高可用阈值: `quorum = 2`、`down-after-milliseconds 5000`、`failover-timeout 60000`、`parallel-syncs 1`、`deny-scripts-reconfig yes`, 且 Sentinel 自身 `requirepass` 与访问 Redis 主从的 `sentinel auth-pass` 共享 `REDIS_SENTINEL_PASSWORD`。
- **Windows 上传指引**: 宿主机为 `win32` 时生成 `ssh` + `scp -r` 与 `cmd.exe` 双引号转义命令; 当本地产物目录基名与远端栈目录基名一致时自动将源目录 `scp -r` 至远端父目录 (`<remoteParent>/`), 防止产生 `<dir>/<dir>` 双重嵌套目录。

### Kubernetes Helm (`k8s-single` 与 `k8s-sentinel`)

Kubernetes 拓扑由 [emit-k8s.ts](../../src/emit-k8s.ts) 渲染, 输出完整便携 Helm 部署包:

- **目录命名与长度上限**: 默认输出 `dist/<release>-k8s/`; 若清单自定义 `k8s.releaseName` 且不含 12 位指纹, 目录自动回退为 `dist/<release>-<fp>-k8s/` 防覆盖。`k8s.releaseName` 与 Chart 内部 `redd.fullname` 统一封顶 **43 字符**。目录内含自包含零明文 `chart/`、`values.generated.yaml` (零明文密码)、`deploy.sh` (`0700`), 以及按需产出的 `create-secret.sh` (`0700`, 仅首次建库且未配置 `existingSecret`) 与 `patch-secret-apps.sh` (`0700`, 增量新增业务账号时输出; 凭据导入与发布脚本规格详见「宿主机调优、生命周期与 K8s 凭据发布脚本」)。
- **独立安装与外部 `existingSecret` 凭据契约**:
  - 独立安装 Chart (`auth.existingSecret: ""`): [secret.yaml](../../template/helm/templates/secret.yaml) 经 Helm `lookup "v1" "Secret"` 复用集群既有 Secret 键, 缺失时用 `randAlphaNum 24` 自动生成并同步组装 `users.acl` 及全部角色密码, 防止重复 `helm upgrade` 覆写口令;
  - 经生成器输出并引用外部托管 `existingSecret` (Vault / ExternalSecrets) 时: 外部 `existingSecret` 在 `k8s-single` 必填 `users.acl` 与 `probe-password`, 在 `k8s-sentinel` 另须必填 `repl-password` 与 `sentinel-password` (另可按需提供 `admin-password`/`backup-password` 供运维工具使用), 对应零明文占位与预检行为由 `create-secret.sh` 与 `deploy.sh` 协同保证。
- **`statefulset.yaml` 安全上下文、初始化与三级探针**:
  - [statefulset.yaml](../../template/helm/templates/statefulset.yaml) 强制非 root 安全上下文 (`runAsUser: 999`、`runAsGroup: 999`、`fsGroup: 999`、`runAsNonRoot: true`、`seccompProfile.type: RuntimeDefault`, 容器 `allowPrivilegeEscalation: false` + `drop: ["ALL"]`);
  - `auth-secret` 卷仅以 `defaultMode: 292` (`0444`, 因 Kubernetes 不对 Secret 卷应用 `fsGroup`, 以只读权限供非 root UID 999 读取) 配合 `items` 仅投影 `users.acl` 单键至 `/run/secrets/redd/users.acl`, 不把其他密码键挂载进文件系统;
  - `init-config` (以及 [sentinel-statefulset.yaml](../../template/helm/templates/sentinel-statefulset.yaml) 的 `init-sentinel`) 均固定 `requests == limits == 100m / 64Mi`, 通过 `env` `secretKeyRef` 读取 `repl-password` / `sentinel-password`, 严格校验拒绝含 CR/LF 字符的口令并经 `printf` + `sed` 安全转义反斜杠与双引号后写入 `0600` 运行时配置;
  - Redis 容器配置三级最小权限探针 (均经 `REDISCLI_AUTH` 环境变量使用 `probe` 账号): `startupProbe` 最长 **300s** (`periodSeconds: 10`, `failureThreshold: 30`, 要求 `PONG`), `livenessProbe` 放行 `PONG|LOADING` (防止大快照加载期间误杀重启), `readinessProbe` 严格要求 `PONG` 才开放流量。
- **`k8s-sentinel` 高可用编排**:
  - 3 副本 Redis StatefulSet (`OrderedReady`) + 3 副本 Sentinel StatefulSet (`Parallel`), 均配独立 Headless Service (`publishNotReadyAddresses: true`);
  - [pdb.yaml](../../template/helm/templates/pdb.yaml) 同时创建两份 `PodDisruptionBudget` (Redis 与 Sentinel 各一), 均设 `minAvailable: 2`, 防止节点驱逐同时破坏大多数仲裁;
  - 动态寻主防脑裂: `init-config` (重试 3 次) 与 `init-sentinel` 不是把 `-0` Pod 永久硬编码为主节点, 而是在启动时优先向 `<fullname>-sentinel` Service 查询 `SENTINEL get-master-addr-by-name <masterName>` 获取当前真实主节点, 仅冷启动未就绪时回退至 `<fullname>-0` Headless FQDN。否则集群发生故障转移后, 旧 `-0` Pod 重启仍会自认主节点并造成双主脑裂;
  - 可写状态与持久化: Redis 挂载内存型 `runtime-config` (`emptyDir.medium: Memory`) 支持运行期 `CONFIG REWRITE`; Sentinel 在 `persistence.enabled: true` 时启用 **1Gi PVC** (`sentinel-data`, `ReadWriteOnce`) 持久化 `/data/sentinel.conf` 故障转移纪元, 纯内存模式回退 `emptyDir: {}`;
  - [NOTES.txt](../../template/helm/templates/NOTES.txt) 在 `k8s-sentinel` 模式下输出 `-sentinel` Service 端点, 指引 `kubectl port-forward svc/<fullname>-sentinel` 并先经 `SENTINEL get-master-addr-by-name` 发现当前活跃主节点。
- **`NetworkPolicy` ([networkpolicy.yaml](../../template/helm/templates/networkpolicy.yaml))**:
  - 同时支持 `k8s-single` 与 `k8s-sentinel`, `podSelector` 按 `app.kubernetes.io/name` 与 `app.kubernetes.io/instance` 覆盖全部 Redis 与 Sentinel Pod;
  - Ingress 仅放行 Redis 端口 (哨兵模式加开 Sentinel 端口); `ClusterIP` 限定仅同命名空间入站 (`kubernetes.io/metadata.name`), `NodePort` 开启时省略 `from` 放行暴露端口入站以免断流;
  - Egress 严格收敛 DNS 出口至 `kube-system` 命名空间下 `k8s-app in (kube-dns, coredns)` 的 UDP/TCP `53` 与 `5353` 端口, 同时允许同 Release Pod 间经 Redis / Sentinel 端口内部互通。

### 宿主机调优、生命周期与 K8s 凭据发布脚本

全部随部署包交付的 Shell 运维脚本均遵循最小权限、`umask 077` 防泄露、失败自动清理与零命令行明文凭据准则:

- **[tune-linux-host.sh.tmpl](../../template/podman/tune-linux-host.sh.tmpl) (`0755`, 宿主机内核调优)**: 在非 Linux 宿主机自动跳过并退出 `0`; 在 Linux 宿主机以 `root`/`sudo` 运行时, 自动落地 VM / Host Layer 2 配置: 写入 `/etc/sysctl.d/99-redd-<fp>.conf` (含 `somaxconn`、`tcp_max_syn_backlog`、`netdev_max_backlog`、`tcp_tw_reuse=1`、`tcp_fin_timeout=30`、`tcp_keepalive_*`、`ip_local_port_range=10000 65535`、`fs.file-max`、`vm.overcommit_memory=1`、`vm.swappiness=1`, 存在 `nf_conntrack_max` 节点时追加写入) 并执行 `sysctl --system`, 写入 `/etc/security/limits.d/99-redd-<fp>.conf` (`* soft/hard nofile`), 同时即时向 `/sys/kernel/mm/transparent_hugepage/{enabled,defrag}` 写入 `never` 关闭透明大页 (THP)。脚本末尾仅向终端打印 PVE / 物理宿主机 Layer 1 参考 `sysctl`, 供多层虚拟化管理员手工核对, 不会越权改动宿主机内核。
- **[backup.sh.tmpl](../../template/podman/backup.sh.tmpl) (`0755`, 备份演练与防爆裁剪)**: `umask 077`, `--drill` 在 `mktemp -d` (`0700`) 隔离目录演练并在 `EXIT` 自动清理不污染线上目录; `EXIT` trap 兜底清理 `.partial` 与临时文件; 校验 `BACKUP_MIN_FREE_MB` 空间底线; `LASTSAVE` 同秒对齐防误判, 先查 `INFO persistence` 确认未在快照中再发 `BGSAVE SCHEDULE`, 轮询 180s 等待 `LASTSAVE` 推进并核查 `rdb_last_bgsave_status`; 复制 `dump.rdb` 经 `gzip -c` 写 `.partial`、`chmod 0600`、`gzip -t` 验完整后再原子 `mv`; `aof`/`hybrid` 模式额外执行 `tar -czf - -C /data appendonlydir`, 允许活跃写入导致的 `tar rc=1`, 但强制校验归档非空 (`-s`)、`tar -tzf` 非空且包含 `appendonlydir/` 前缀后才原子 `mv`; 周日且 `KEEP_WEEKLY > 0` 时周备同步收录 `dump-*.rdb.gz` 与 `aof-*.tar.gz` (优先硬链回退复制), 按 `KEEP_DAILY`/`KEEP_WEEKLY` 独立裁剪并核对 `BACKUP_MAX_TOTAL_MB` 软告警。
- **[restore.sh.tmpl](../../template/podman/restore.sh.tmpl) (`0755`, 隔离还原与 RDB 转 AOF)**: `umask 077`, 同时支持 `aof-*.tar.gz`/`*.tgz` 与 `dump-*.rdb.gz`。AOF 归档先逐行做 Zip-Slip 路径穿越检查 (拦截 `/*` 与 `..` 段) 并确认含 `appendonlydir/`, 停容器后在 `--network none` 容器内清空重建 `/data` 并 `chown -R 999:999 /data`; RDB 归档先 `gzip -t` 并验前 5 字节 `REDIS` 魔数, 在 `aof`/`hybrid` 模式下于 `--network none` 隔离容器内以 `--port 0 --unixsocket /tmp/redd-restore.sock --unixsocketperm 600` 拉起临时实例加载 RDB、执行 `CONFIG SET appendonly yes` 转换为一致 AOF, 轮询 `INFO persistence` 直至 `aof_rewrite_in_progress=0`、`aof_rewrite_scheduled=0`、`aof_last_bgrewrite_status=ok` 且 `/data/appendonlydir/appendonly.aof.manifest` 非空后 `SHUTDOWN NOSAVE` 并 `chown -R 999:999 /data`; 重启容器后在 `RESTORE_WAIT_SEC` (默认 `180` 秒) 内轮询 `probe` `PING` (`PONG`) 与 `admin` `DBSIZE` 确认加载完成。
- **[bench.sh.tmpl](../../template/podman/bench.sh.tmpl) (`0755`, 临时账号压测)**: `umask 077`, 经 `stdin` 管道发送 `ACL SETUSER` 动态创建随机临时压测账号 (`__redd_bench_<12hex>`), 权限仅限 `resetkeys ~__redd_bench__:* resetchannels &__redd_bench__:* -@all +ping +set +get`, 完成单命令 SET/GET 与 `-P 16` 管道压测后由 `EXIT` trap 经 `ACL DELUSER` 回收, `REDIS_ADMIN_PASSWORD` 全程经 `-e REDISCLI_AUTH` 透传, 零 admin 密码进入命令行 argv。
- **`create-secret.sh`、`patch-secret-apps.sh` 与 `deploy.sh` (`0700`, K8s 凭据导入、零明文增量与原子发布)**: `create-secret.sh` 仅在首次建库且未配置 `existingSecret` 时产出, 采用 `umask 077` + `mktemp -d` (`0700`) + `EXIT` trap 清理, 经 `kubectl create secret generic --from-file=...` 落盘且零明文进入 argv; 既有锁二次更新或显式配置 `existingSecret` 时 `dist/` 不再产出 `create-secret.sh`, `deploy.sh` 仅做 `NotFound` 安全存在性校验防止误覆写既有 Secret; 增量新增业务账号时产出零明文内嵌的 `patch-secret-apps.sh`, 在管控机经 stdin 安全补写 `users.acl` 并指引经 `kubectl` 读取 `admin-password` 通过 stdin 下发 `AUTH` + `ACL LOAD`; 凭据就绪后 `deploy.sh` 执行 `helm upgrade --install --atomic --wait --timeout 5m` 完成原子发布。

## 六、`@iyowei/redd` 编程 API 与领域错误契约

[index.ts](../../src/index.ts) 作为 API 主包唯一公共出口, 按职责导出 6 组运行时能力、核心 TypeScript 类型与 4 类领域异常。

### 公共导出符号与核心类型分组

| 能力分组             | 导出符号                                                                                                                                                                                                                                                                                                                                                                         |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 生成主编排           | `generateBundle`                                                                                                                                                                                                                                                                                                                                                                 |
| 公式与端口推导       | `computeSizing`、`HARDWARE_BOUNDS`、`digitalRoot`、`recommendSafePort`                                                                                                                                                                                                                                                                                                           |
| 清单校验与正则       | `validateManifest`、`validateAppInput`、`validateNodeBindIp`、`validateSafeAbsPath`、`RESERVED_ACL_USERS`、`DNS_LABEL_RE`、`DNS_SUBDOMAIN_RE`、`IPV4_RE`、`ALNUM_RE`、`APP_NAME_RE`、`ACL_KEY_PREFIX_RE`、`SAFE_ABS_PATH_RE`、`SAFE_WIN_ABS_PATH_RE`                                                                                                                             |
| 模板资产与渲染       | `ASSET_CARRIERS`、`resolvePackageRoot`、`resolveTemplateRoot`、`resolveTemplateFilePath`、`readTemplateFile`、`copyTemplateFile`、`readPackageVersion`、`renderTemplate`                                                                                                                                                                                                         |
| 无敏伴生锁与排他锁   | `deriveCompanionLockPath`、`deriveGlobalOnlyLockPath`、`readInstanceLock`、`writeInstanceLock`、`withStateLock`、`assertSafeStateDir`、`assertSafeStateFile`、`joinRawUncollapsed`、`readManifestFileText`、`removeDirBestEffort`、`writeSecretFile`、`randomAlnumSecret`、`randomFingerprint`                                                                                   |
| SSH 与远端目录       | `parseSshInput`、`deriveRemoteHome`、`resolveServerBackupDir`、`resolveServerStackDir`                                                                                                                                                                                                                                                                                           |
| 核心 TypeScript 类型 | `DeployManifest`、`DeployMode`、`PersistenceMode`、`MaxmemoryPolicy`、`NetworkMode`、`NodeOs`、`RotateMode`、`AppInput`、`NodeInput`、`HardwareSpec`、`WorkloadType`、`ComputedSizing`、`ComputeSizingOptions`、`KernelTuningSpec`、`FormulaStep`、`GenerateOptions`、`GenerateResult`、`InstanceLock`、`EphemeralCredentials`、`TargetSummary`、`ParsedSshTarget`、`ReddLocale` |

### 四类领域错误与触发边界

| 错误类型              | 触发边界                                                                                                                                                                                     |
| --------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ConfigError`         | 清单格式/字段/跨字段校验失败、未知字段、状态文件损坏或字段篡改、并发锁冲突或不安全锁路径、符号链接或路径守卫拦截、模板路径逃逸、SSH 目标非法、清单非普通文件或超过 2 MiB、非法 `rotate` 模式 |
| `SizingError`         | `computeSizing` 检测到硬件配额超出 `HARDWARE_BOUNDS`、非法 `workload`/`persistence`/`maxmemoryPolicy` 或非法 `expectedAppConnections`                                                        |
| `TemplateRenderError` | `renderTemplate` 缺少必填 `{{KEY}}` 占位符变量, 或渲染完成后残留未替换花括号 (`{{` / `}}`)                                                                                                   |
| `RangeError`          | `digitalRoot` 收到非正整数或非安全整数                                                                                                                                                       |
