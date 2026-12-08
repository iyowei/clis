# ADR 0040: 全链路 12 位指纹隔离与四拓扑高可用 StatefulSet / 最小权限探针设计

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-07
> **关联**: [生成器与科学公式详解](../designs/generator-and-formulas.md) · [CLI 命令面契约](../../../redd-cli/docs/designs/cli-surface.md)

## 背景

多套 Redis 实例同机或同集群并行部署时, 硬编码容器名、网络名、卷名与备份路径极易互相覆盖; 同时在 Kubernetes 场景下, 使用 `Deployment` 挂载 `ReadWriteOnce` PVC 会在滚动更新时发生挂载死锁, 且将完整管理密码明文放入探针命令行会导致进程表凭据泄露或变量未展开认证失败。

## 决策

1. **12 位十六进制指纹全链路隔离**: 由 `.redd-state/<mode>-<name>.state.json` (`0600`) 幂等锁存指纹与全部高熵凭据, 贯穿目录名、容器名、卷名、网络名、备份目录、Helm Release 名及 macOS `.plist`;
2. **统一 StatefulSet 编排**: `k8s-single` (1 副本) 与 `k8s-sentinel` (3 Redis + 3 Sentinel) 均采用 StatefulSet + Headless Service 稳定 DNS, 持久化启用 `volumeClaimTemplates`, 纯内存回退 `emptyDir`, `k8s-sentinel` 自动附加 `PodDisruptionBudget` (`minAvailable: 2`) 与可选放行 UDP/TCP 53 DNS 的 `NetworkPolicy`;
3. **Secret 零明文落 ConfigMap 与最小权限 `probe` 探针**: K8s ConfigMap 零密码明文, `initContainer` 在内存临时目录组装复制认证; 存活/就绪探针经 `REDISCLI_AUTH` 环境变量使用仅具 `+ping` 权限的 `probe` 账号。

## 后果

- **正面**: 同机并行多实例 100% 零命名冲突, K8s 持久化滚动无 RWO 死锁, 故障转移具备稳定 Pod FQDN, 探针凭据即使暴露也无法读写任何键值。
- **代价**: K8s 集群内连接需通过 `create-secret.sh` 或外部 `existingSecret` 先创建包含 `users.acl` 的 Secret。

## 演进注记 (2026-12-07): 加固指纹状态持久化、修正 StatefulSet 高可用编排并收口最小权限探针与 Secret 边界

经多轮工程加固与上线前安全审计, 本 ADR 涉及的状态目录持久化、Kubernetes 高可用编排与探针凭据管理进一步明确了实现边界。

`.redd-state/` 除 `<deployId>.state.json` 外另产出 `.gitignore` (内容为 `*`) 与 `<deployId>.credentials.txt` (`0600`), 并引入跨平台硬链排他写锁 (`<stateFile>.lock` 与 `.reclaim` 回收)、祖先链符号链接守卫, 以及基于 `.redd-staging-*` 与 `.redd-backup-*` 的原子回滚提交。Windows NTFS 环境下额外输出 `icacls` (Windows 系统自带的 NTFS 权限管理工具, 用于配置文件访问控制列表) 提醒, 完整契约沉淀于 [生成器与科学公式详解](../designs/generator-and-formulas.md)。

Kubernetes 侧的网络隔离与高可用编排一并修正。`NetworkPolicy` 由 `k8s.enableNetworkPolicy` 独立控制, 同时适用于 `k8s-single` 与 `k8s-sentinel`; 出站 (Egress) DNS 规则收敛至 `kube-system` 命名空间集群 DNS 服务 (`kube-dns` 与 `coredns`) 的 UDP/TCP `53` 与 `5353` 端口, `NodePort` 模式下放行暴露端口入站。`k8s-sentinel` 创建双 `PodDisruptionBudget` (`minAvailable: 2`, Redis 与 Sentinel 各一); Sentinel StatefulSet 在持久化模式下挂载 1Gi PVC (`sentinel-data`), 纯内存模式回退至 `emptyDir`。初始化容器 `init-config` 与 `init-sentinel` 均声明 `requests == limits` (`100m/64Mi`), 启动时调用 `SENTINEL get-master-addr-by-name` (Redis Sentinel 内置查询命令, 用于返回当前主节点的地址与端口) 动态确定实时主节点 (仅冷启动回退 `-0`)。此外, `k8s.releaseName` 与 `fullname` 的长度上限收紧为 43 字符。

探针容错与 Secret 零明文约束同样收口。Redis 侧新增 300s 启动探针 (`startupProbe`), 且存活探针 (`livenessProbe`) 容忍 `PONG|LOADING`; Sentinel StatefulSet 探针使用 `sentinel-password`。外部 `existingSecret` 的必填键包含 `users.acl` 与 `probe-password` (哨兵模式另须 `repl-password` 与 `sentinel-password`), 独立安装 (`auth.existingSecret: ""`) 由 `secret.yaml` 经 Helm 模板函数 `lookup` (查询 Kubernetes 集群既有资源) 与 `randAlphaNum 24` (生成 24 位随机字母数字串) 自动生成并幂等复用。`statefulset.yaml` 以 `defaultMode: 292` (`0444`) 配合 `items` 仅投影 `users.acl`, `create-secret.sh` 改用 `umask 077` (Shell 内置文件权限掩码命令, 限制新建文件仅属主可读写) 与 `--from-file` (从文件读入 Secret 内容的命令行选项) 消除命令行参数 (argv) 明文。

Windows 本地部署维度亦已并入同一 12 位指纹隔离模型: `nodes[].os` 扩展支持 `"windows"`, 产物目录省略 SELinux `:Z` 卷标并保持容器配置文件无 BOM 纯 LF, 附带原生 PowerShell 运维脚本 `redd.ps1` (UTF-8 BOM + CRLF, 兼容 PowerShell 5.1 / 7+ 及 Podman Desktop / Docker Desktop) 与免策略报错入口 `redd.cmd`, 敏感文件通过当前用户 SID 经 `icacls` 收紧 NTFS ACL, 可选每日定时备份任务同样绑定指纹 `ReddRedisBackup-<fingerprint>` 以避免同机多实例冲突。
