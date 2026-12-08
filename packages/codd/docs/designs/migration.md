# codd migrate 数据库迁移设计

> 文档类型: 包级产品设计 (`@iyowei/codd` 核心编排 + `@iyowei/codd-cli` 命令面)
> 状态: 已定稿 (Accepted)
> 关联入口: [产品设计索引](README.md) · [codd 包文档](../README.md) · [CLI 命令面与交互契约](../../../codd-cli/docs/designs/cli-surface.md)

## 1. 目标与核心原则

`codd migrate` 用于将任意部署形态 (裸机、云托管、Docker、Podman、Kubernetes 或本地离线归档) 的 MongoDB 数据库安全迁移至目标 MongoDB (尤其是 `codd` 托管的新实例), 支持跨主机、跨大版本与目标库重命名。

设计坚持三条正交原则:

1. **数据库位置与网络通道彻底解耦 (严禁私有协议 URI)**:
   - 数据库位置仅接受标准 MongoDB URI (`mongodb://` / `mongodb+srv://`)、本地离线归档 (`--from-archive <path>`) 或 `codd` 清单 (`--to <mongodb-shared.json>`); 拒绝 `docker://`、`podman://`、`ssh+mongodb://`、`k8s://` 等非标准私有 URI。
   - 网络通道按需通过标准 SSH 隧道 (`--from-ssh <sshTarget>` / `--to-ssh <sshTarget>`) 独立挂载, 复用 `@iyowei/codd` 既有的 `parseSshInput()` 解析逻辑 (兼容 SSH 别名、`user@host`、`ssh -p 2222 -i <key> user@host`, 拒绝 Shell 元字符与 `-F`/`-J`)。
   - **源端零侵入**: 不假设源主机安装 Docker / Podman / `mongodump`, 不在源主机写临时文件, 全程仅对源库执行只读操作。
2. **命名空间与集合过滤显式可控**:
   - 支持单库改名 (`--from-db huso --to-db links`) 与多库显式映射 (可重复 `--map huso=links --map a=b`)。
   - 支持集合级白名单/黑名单 (`--include` / `--exclude`, 可重复传入, 绝不按空白分词, 完整保留带空格集合名如 `invite codes`)。
3. **沿用 `codd` 双包契约**:
   - 全部核心编排、安全校验、SSH 隧道生命周期、跨版本体检、对账与清理逻辑沉淀于 `@iyowei/codd` (`migrateDatabase`);
   - 参数解析、交互向导 (`codd migrate -i` / `--wizard`) 与 HIG 终端渲染位于 `@iyowei/codd-cli`;
   - 保持零第三方运行时依赖、Bun 优先 + Node `>= 22.18.0` 双运行时、`zh`/`en` 双语、`--dry-run` 零副作用、`--json` (`stdout` 数据 / `stderr` 日志与错误 / 禁交互)、`NO_COLOR`、退出码 `0 / 1 / 130`。

## 2. CLI 表面与参数矩阵

```text
codd migrate [options]
```

| 分类       | 选项                               | 取值 / 说明                                                                                              |
| ---------- | ---------------------------------- | -------------------------------------------------------------------------------------------------------- |
| 源端       | `--from <uri>`                     | 源端标准 MongoDB URI (`mongodb://` 或 `mongodb+srv://`, 严禁内联密码)                                    |
| 源端       | `--from-archive <path>`            | 本地离线 `mongodump` 归档文件 (与 `--from`/`--from-ssh`/`--stream`/`--oplog` 互斥)                       |
| 源端       | `--from-ssh <sshTarget>`           | 源端可选 SSH 隧道目标 (兼容 `~/.ssh/config` 别名与 `ssh -p ...`)                                         |
| 源端       | `--from-user <user>`               | 源端用户名 (密码走 `CODD_FROM_PASSWORD` 或交互无回显输入, 严禁命令行明文)                                |
| 源端       | `--from-auth-source <db>`          | 源端认证库 (默认沿用 URI `authSource` -> URI 路径库名 -> `admin`)                                        |
| 源端       | `--from-auth-mechanism <mech>`     | 源端认证机制 (默认自动协商, 兼容 `SCRAM-SHA-1` 与 `SCRAM-SHA-256`)                                       |
| 目标端     | `--to <manifest\|uri>`             | 目标 `codd` 清单 (`mongodb-shared.json` 或全局索引裸名) 或标准 MongoDB URI (严禁内联密码)                |
| 目标端     | `--to-ssh <sshTarget>`             | 目标端可选 SSH 隧道 (覆盖清单中 `nodes[0].sshTarget`)                                                    |
| 目标端     | `--to-user <user>`                 | 目标端用户名 (URI 模式; 密码走 `CODD_TO_PASSWORD` 或交互无回显输入)                                      |
| 目标端     | `--to-auth-source <db>`            | 目标端认证库 (URI 模式; 默认沿用 URI `authSource` 或 `admin`)                                            |
| 目标端     | `--to-host <host:port>`            | 显式覆盖目标连接地址 (如 K8s `kubectl port-forward` 后配合 `--to <mongodb-shared.json>` 使用)            |
| 映射与过滤 | `--from-db <db>`                   | 单库模式源库名 (可从 `--from` URI 路径推断; 与 `--map` 互斥)                                             |
| 映射与过滤 | `--to-db <db>`                     | 单库模式目标库名 (缺省同 `--from-db`, 不静默改名; 与 `--map` 互斥)                                       |
| 映射与过滤 | `--map <src=dst>`                  | 多库显式映射, 可重复传入 (禁止重复源/目标库名与系统保留库)                                               |
| 映射与过滤 | `--include <pattern>`              | 仅迁移指定集合 (可重复; 支持 `coll` 或 `db.coll`, 完整保留空格与特殊字符)                                |
| 映射与过滤 | `--exclude <pattern>`              | 排除指定集合 (可重复; 支持 `coll` 或 `db.coll`, 完整保留空格与特殊字符)                                  |
| 执行与兼容 | `-i, --wizard`                     | 启动 4 步交互式迁移向导 (与 `--json` 互斥)                                                               |
| 执行与兼容 | `--dry-run`                        | 仅执行阶段 1 Preflight 体检并输出完整计划与风险项, 零磁盘与数据库写入副作用                              |
| 执行与兼容 | `--stream`                         | 流式 `mongodump \| mongorestore` 免占双倍磁盘 (不支持 `--from-archive`)                                  |
| 执行与兼容 | `--oplog`                          | 副本集全实例一致快照 (`mongodump --oplog` + `--oplogReplay`, 不支持单机/改库名/部分集合或存在未映射源库) |
| 执行与兼容 | `--drop`                           | 覆写目标库同名集合 (绝不执行 `dropDatabase()`; 非 `--yes` 交互模式需二次确认)                            |
| 执行与兼容 | `--strip-deprecated-index-options` | 跨大版本恢复时剥离 `v: 1` / `dropDups` / `safe` / `ns` / `background` 并重建合规 `v: 2` 索引             |
| 执行与兼容 | `--no-index-restore`               | 恢复时跳过二级索引 (`mongorestore --noIndexRestore`), 留待迁移后人工重建                                 |
| 执行与兼容 | `--keep-archive`                   | 失败 (或按需排障) 时保留本地临时归档并输出路径与 SHA-256 (0600 凭据文件始终无条件删除)                   |
| 执行与兼容 | `--post-backup`                    | 目标为 `codd` Podman 栈且验真通过后触发 `make backup` 生成新版本首份原生备份                             |
| 工具与通用 | `--tools <auto\|local\|container>` | 工具链策略: `auto` 优先本机二进制, 缺失时复用目标 `codd` 栈 `mongo-tools` 容器                           |
| 工具与通用 | `--tools-image <image>`            | 容器后端可选镜像覆写 (缺省复用目标 `codd` 栈工具镜像或 `mongo:<tag>`)                                    |
| 工具与通用 | `--local`                          | 保留选项 (默认按清单同目录伴生锁 `<stem>.lock.json` 解析, 未命中时自动回查全局索引)                      |
| 工具与通用 | `-y, --yes`                        | 跳过交互二次确认 (`--drop --json` 或非 TTY 下必须显式传入)                                               |
| 工具与通用 | `--json`                           | 结构化 JSON 输出至 `stdout`, 日志与错误至 `stderr`, 禁用交互提问                                         |
| 工具与通用 | `--lang <system\|en\|zh>`          | 单次覆盖显示语言                                                                                         |
| 工具与通用 | `-h, --help`                       | 显示 `codd migrate` 帮助页                                                                               |

### 凭据与环境变量契约

- `CODD_FROM_PASSWORD`: 源库密码 (禁止经命令行参数传递)。
- `CODD_TO_PASSWORD`: 目标库密码。当 `--to` 指向 `codd` 清单时, `loadCoddMigrationTarget` 改为只读加载无敏伴生锁 `<stem>.lock.json` 获取 `fingerprint`、目标宿主机/端口、栈目录与 `rootUsername`, 并按 4 级运行期优先级获取目标端凭据 (绝不依赖本地明文状态文件):
  1. 显式环境变量 `CODD_TO_PASSWORD`;
  2. 目标 Podman 节点 `.env.secrets` (本地直读或经 `sshTarget` 远端安全读取 `MONGO_INITDB_ROOT_PASSWORD` 及按需读取目标业务账号密码);
  3. 目标 Kubernetes Secret (`kubectl get secret` 读取 `mongo-root-password` 及按需读取业务密码);
  4. 交互无回显提示输入 (非 TTY 且前 3 级均不可用时给出清晰指引报错)。
     阶段 4 后置对账时, 若已取得目标库业务账号密码则以业务账号执行权限验真; 若仅持有 `root` 凭据 (例如仅传 `CODD_TO_PASSWORD`), 则以 `root` 完成集合与文档/索引全量对账并输出明确提示告警。
- CLI 严格拒收 `--from` / `--to` URI 中的内联密码 (`mongodb://user:pass@host`), 且不提供 `--from-password` / `--to-password` 选项。
- 所有密码与用户名在构造内部连接串时统一经 `encodeURIComponent` 编码, 经子进程 `0600` 临时 YAML `--config` (`mongodump` / `mongorestore`) 或子进程环境变量 `CODD_MONGO_URI` (`mongosh`) 传递, 严禁暴露于 `ps aux` / `/proc/<pid>/cmdline`。
- 终端输出、错误信息与 `--json` 载荷经统一脱敏器将所有 MongoDB URI 凭据段替换为 `[**REDACTED**]`。

## 3. 五阶段执行流水线

```text
[1. Preflight 体检] -> (--dry-run 在此结束, 零副作用)
        |
[2. 安全导出与完整性校验] -> 0600 临时归档 + gzip 解压验通 + SHA-256 (或 --stream 直通; 跨主机落地后复算 SHA-256 一致)
        |
[3. 命名空间映射恢复] -> mongorestore --archive --gzip --nsInclude --nsFrom --nsTo --stopOnError (放行跨版本预期 Warning)
        |
[4. 后置对账与权限验真] -> 使用目标业务账号 (codd 清单用 apps[].user) 逐集合核对集合清单、文档总数、索引数与索引名
        |
[5. 清理与可选首份备份] -> 销毁凭据文件、清理临时归档 (按 --keep-archive 决策)、关闭全部 SSH 隧道、可选触发 make backup
```

### 工具链发现与容器复用策略

1. `local` 模式 / `auto` 优先路径: 通过绝对路径安全解析 `mongodump`、`mongorestore`、`mongosh` (严禁裸名调用防 Windows cwd 劫持), 校验工具版本。
2. `container` 回退路径: 当本机缺少 MongoDB Tools 且目标为 `codd` Podman 栈 (或显式传入 `--tools container`) 时, 自动复用目标栈内置的 `mongo-tools` 容器镜像 (内含同版本 `mongodump`、`mongorestore`、`mongosh` 与 `bun`):
   - 本地容器经只读挂载 `0700` 临时目录传 `--config=/codd-cfg/tool.yml` 与 `-e CODD_MONGO_URI` 继承环境变量 (零凭据进 `argv`);
   - 远端 SSH 栈先将已校验归档流式传输至远端 `0700` 临时目录并复算 SHA-256 逐字节比对一致 (若源库为远端可直达的云/VPC/裸机地址且未设 `--from-ssh`, 亦可在远端 `mongo-tools` 容器直接导出并校验 gzip + SHA-256), 再由远端 `mongo-tools` 容器执行恢复与验真。

## 4. 跨版本兼容矩阵

| 源端 MongoDB 版本      | 实时迁移支持    | 处理策略与引导                                                                                                       |
| ---------------------- | --------------- | -------------------------------------------------------------------------------------------------------------------- |
| `< 4.4` (3.6/4.0/4.2)  | 拦截拒绝        | Preflight 识别版本或 `OP_QUERY` 协议异常后明确报错, 引导在源端用旧版 `mongodump` 导出后走 `--from-archive` 离线迁移  |
| `4.4` - `8.x` -> `9.0` | 正式支持        | 兼容 `SCRAM-SHA-1` 与 `SCRAM-SHA-256` 自动协商; 放行 `mongorestore` 跨版本 Warning, 严格按退出码与后置全量对账判成败 |
| 同大版本 / 降级        | 支持 (降级告警) | 目标主版本低于源端时输出高风险降级提示                                                                               |

### 元数据与索引前置扫描规则

| 检出特征                                             | 默认行为       | 处置建议                                                                                                                                                                                      |
| ---------------------------------------------------- | -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `v: 1` 旧版索引 / `dropDups` / `safe` / `bucketSize` | Preflight 拦截 | 传入 `--strip-deprecated-index-options` 自动剥离废弃选项 (`ns`/`background`/低版 `textIndexVersion` & `2dsphereIndexVersion`/`collation.version`) 并重建 `v: 2` 索引, 或 `--no-index-restore` |
| `geoHaystack` 索引 (MongoDB 5.0 已移除)              | Preflight 拦截 | 必须改为 `2d` / `2dsphere`, 或传 `--no-index-restore` 先迁数据后人工建索引                                                                                                                    |
| `background` 索引选项                                | 风险提示       | 4.2+ 已忽略, 传 `--strip-deprecated-index-options` 时一并清理                                                                                                                                 |
| `2dsphere` 地理索引                                  | 风险提示       | 提示高版本 GeoJSON 几何拓扑校验更严格, 需关注异常多边形数据                                                                                                                                   |
| Collection Validator (`$jsonSchema`)                 | 风险提示       | 提示历史存量文档可能不满足高版本严格 Schema 校验                                                                                                                                              |
| Views / Time-Series / Capped / Special Collation     | 风险提示       | 提示改库名时核对 View `$lookup` 跨库引用、Time-Series 桶格式与 ICU Collation 变化                                                                                                             |
| 含空格或 `*`/`$`/`\` 的集合名                        | 信息提示       | 自动经 `escapeNsPattern` 精确转义, 绝不按空白分词或经 Shell 展开                                                                                                                              |

## 5. 故障回滚、SSH 隧道与清理保证

1. **SSH 隧道可靠性**:
   - 绑定随机可用本地 `127.0.0.1` 端口, 固定参数数组 `-N -T -o ExitOnForwardFailure=yes -o BatchMode=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=3 -o ConnectTimeout=15`;
   - 主动 TCP 探活确认本地转发端口就绪后再连接 MongoDB, 消除竞态 `ECONNREFUSED`;
   - 经隧道连接自动补齐 `directConnection=true`, 避免驱动重定向至远端容器内网主机名 (如 `mongo:27117`), 并在多节点副本集场景核查主从角色 (目标为从节点时前置报错)。
2. **强制信号与异常清理**:
   - 统一监听 `SIGINT` / `SIGTERM` 与 `finally` 路径, 无论成功、失败还是 `Ctrl+C` (退出码 `130`), 均按序终止全部子进程 (`SIGTERM` -> 短等待 -> `SIGKILL`)、关闭全部 SSH 隧道、无条件删除全部 `0600` 凭据配置文件并回收两端临时归档 (仅在显式 `--keep-archive` 且异常/指定保留时留存数据归档)。
3. **不破坏目标库与源库**:
   - 全程严禁执行 `dropDatabase()`, 即使 `--drop` 也只清同名集合, 保留目标库权限与其它无关集合;
   - 任意阶段失败后目标库残留需由人工依据失败阶段决定重试 (`--drop`) 或清理, 避免自动回滚引发二次误删。

## 6. 产品边界

- **定位为冷迁移 / 维护窗口停写迁移**: 不提供 CDC 实时双写或不停机增量同步; 单机源库 (无 oplog) 明确告警持续写入会导致跨集合不一致, 建议停写窗口操作; 副本集源库支持只读从节点优先或同库名场景按需 `--oplog`。
- **源库绝对只读**: 任何选项组合均不写入、不修改、不删除源库数据, 不提供「迁完删源库」选项。
- **系统库硬拦截**: 源或目标指向 `admin`、`local`、`config` 一律拒绝。
- **目标非空默认拒写**: 目标库存在任意非系统集合时默认中止, 必须显式 `--drop` (+ 二次确认或 `--yes`)。
- **防 `codd` 孤儿库**: `--to` 指向 `codd` 清单时, 目标库必须在清单的 `apps` 列表中, 否则拒绝并提示先登记 `apps` 并执行 `make init`。

## 修订记录

| 日期       | 修订                                                                                                                                                                       |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 2026-12-08 | 初稿: 定义 `codd migrate` 架构原则、CLI 参数矩阵、5 阶段流水线、跨版本矩阵与安全红线                                                                                       |
| 2026-12-08 | 适配无敏伴生锁 ([ADR 0041](../../../../docs/adrs/0041-non-sensitive-db-state-and-split-credentials.md)): `--to <manifest>` 切换至 `<stem>.lock.json` 与 4 级运行期凭据解析 |
