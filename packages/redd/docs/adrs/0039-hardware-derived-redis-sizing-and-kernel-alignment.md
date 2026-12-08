# ADR 0039: 按硬件与持久化模式统一推导 COW 预留 maxmemory、留核 io-threads 与四层内核参数

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-07
> **关联**: [生成器与科学公式详解](../designs/generator-and-formulas.md)

## 背景

在按规格拆目录维护静态配置 (`1c2g/`、`2c4g/`、`4c8g/`) 的旧模式中, 不同文件之间普遍出现严重数值冲突:

- `entrypoint.sh` 硬编码 80% `maxmemory` 与容量规划要求的 30% 可用内存及 `fork()` 写时复制 (COW) 预算冲突;
- `4c8g` 配置设 `io-threads 4` 违背 Redis 4 核至少留 1 核原则, `1c2g` 关闭 `lazyfree` 却开启主事件循环 `activedefrag yes` 造成单核毛刺;
- `tcp-backlog` (`2048`/`20000`)、VM `somaxconn` (`256`/`512`/`4096`) 与 `fs.file-max` (`5000`) 之间严重脱节, 导致内核静默截断队列或耗尽全局句柄。

## 决策

以单一确定性公式引擎 (`packages/redd/src/formulas.ts`) 取代分目录手写配置, 强制保证全部跨层因果不变量:

1. `maxmemory` 感知持久化与负载 (`memory-only` 75%-80%, 持久化 `60%-70%` 留足 COW 空间), 并以精确字节数写入 `redis.conf`;
2. `io-threads` 在 `<4C` 恒为 `1`, `>=4C` 恒满足 `<= floor(cpuCores) - 1` 且封顶 `8`; `activedefrag`/`lazyfree`/`jemalloc-bg-thread` 仅在 `>=2C` 启用;
3. `nofile >= maxclients + 1024`, `vmSomaxconn >= 2 x tcp-backlog`, `vmFileMax >= 4 x nofile`, PVE 宿主机参考按 VM `4x` (`nf_conntrack_max` 为 VM `8x`), 并通过 `tune-linux-host.sh` 一并关闭 THP。

## 后果

- **正面**: 任意 CPU/RAM/Disk 与持久化组合均可一键得出物理自洽的四层参数, 消除手写配置跨文件漂移。
- **代价**: 清单禁止手写 `overrides` 绕过公式, 需扩缩容时统一修改 `hardware` 字段后重跑生成器。

## 演进注记 (2026-12-07)

在「决策」确立的跨层不变量基础上, 当前公式实现与配置模板细化了四项精确边界,

- **碎片整理内存门槛**: `lazyfree-*` 与 `jemalloc-bg-thread` 在 `cpuCores >= 2` 时启用, 而 `activedefrag` 额外要求 `memoryGb >= 2`, 即须同时满足 `cpuCores >= 2 && memoryGb >= 2`。
- **PVE 内核上下限**: 宿主机参考参数设定下限 `pveSomaxconn >= 16384` 与 `pveFileMax >= 1048576`, `pveNfConntrackMax` 封顶 `4194304` (`Math.min(4194304, vmNfConntrackMax * 8)`, 例如 `4C/8G` 为 `1024000`)。
- **THP 关闭持久化边界**: `tune-linux-host.sh` 直接写入 `/sys/kernel/mm/transparent_hugepage/{enabled,defrag}` 立即生效 (宿主机重启后还原), 进程级持久兜底由 `redis.conf` 的 `disable-thp yes` 保障。
- **K8s 全规格 Guaranteed QoS 与整数精度**: `formulas.ts` 对全 CPU 规格统一设定 `k8sRequestCpu === cpuLimit` (匹配内存 `requests == limits`), 确保全规格达成 K8s Guaranteed QoS; 同时配合 Helm 配置模板 `configmap.yaml` 的 `| int64`, 防止 Go `float64` 以科学计数法输出 `maxmemory`。
