# ADR 0038: 采用官方镜像静态渲染 redis.conf 与 Redis 7 原生 ACL v2 替代定制构建与 sed 脚本

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-07
> **关联**: [生成器与科学公式详解](../designs/generator-and-formulas.md)

## 背景

原静态模板仓 `redis-kits` 采用自定义 `Dockerfile` (硬编码国内中科大 APT 源与 Debian bookworm 代号) 打包基础 `redis.conf`, 再于容器启动时通过 Bash `entrypoint.sh` 执行 `eval` 与 `sed -i` 原地改写配置, 并使用 Redis 7 已弃用的 `rename-command` 禁用 `CONFIG`/`FLUSHALL`/`FLUSHDB`。该模式带来多项缺陷:

1. `eval` 与未转义 `/` 的 `sed -i` 存在命令注入与含特殊字符密码崩溃风险;
2. 未使用 `exec` 导致 Bash 滞留 PID 1 吞噬 `SIGTERM`;
3. `4c8g/conf/redis.conf` 缺失 `maxmemory` 行导致 `sed` 静默失配直至 OOMKill;
4. 禁用 `CONFIG` 与运维排障指令正面冲突, 且全员共用单一 `requirepass` 无法实现最小权限隔离。

## 决策

1. **直接使用官方镜像 (`redis:7.4.4`, 可自定义镜像与 `@sha256:` 摘要)**: 零定制 `Dockerfile` 构建步骤, 消除地域 APT 源耦合与私有镜像仓依赖;
2. **构建期静态渲染 `redis.conf` 与 `sentinel.conf.init`**: 由严格渲染器 (`renderTemplate`) 一次渲染完毕并以只读卷挂载 (Sentinel 启动时复制到可写状态卷并 `exec redis-sentinel`), 彻底移除运行时 `sed`/`eval`;
3. **采用 Redis 7 原生 ACL v2 (`users.acl`)**: 强制关闭 `user default off`, 拆分为 `admin` / `probe` (`+ping` only) / `backup` / `repl` / `sentinel` 及每业务独立账号 (`-@dangerous -@admin`, 可选键前缀与只读权限)。

## 后果

- **正面**: 零运行时脚本注入面、零自定义镜像构建耗时、`SIGTERM` 直达 `redis-server` / `redis-sentinel` PID 1、探针与备份凭据泄露影响面被最小权限隔离。
- **代价**: 调整硬件配额或持久化策略时需更新 `deploy.json` 并重新运行 `redd` 生成部署包 (与 `codd` 声明式装配范式完全一致)。

## 演进注记 (2026-12-07)

在「决策」确立的官方镜像与静态渲染路线之上, 经 `harden-loop` 与 `ship-gate` 进一步落定三项实现边界:

1. **口令字符集取舍**: 为杜绝容器、脚本与配置文件多载体之间的转义歧义, 校验器 (`validate.ts`) 统一限定手动配置的密码须满足 `[A-Za-z0-9]+` (`ALNUM_RE`), 并禁用 `CHANGE_ME`。
2. **模板渲染规则**: 静态渲染器 `renderTemplate` 额外支持 `{{#zh}}` 与 `{{#en}}` 双语块裁剪, 并放行 Go/Helm 的 `{{.Field}}` 表达式。
3. **Podman 启动与权限边界**: Podman 容器启动采用不含 `eval` 与 `sed` 的极简 POSIX `sh -ec` 命令, 将宿主机 `0600` 只读配置复制到 `/run/redd` (哨兵模式下将 `redis.conf` 与 `sentinel.conf` 首次复制到可写的 `/data/`, 以支持 `CONFIG REWRITE`)。复制完成后执行 `chown 999:999` 与 `chmod 0600` 设定属主与权限, 再经 `exec gosu redis` (回退为 `su-exec redis`) 降权为 UID 999 的 PID 1 进程。
4. **默认镜像基准升级至 Redis 8 (`redis:8.12.1`)**: 将默认官方镜像标签从 `7.4.4` 升级对齐至 Redis 8 稳定版 `8.12.1` (AGPLv3 / RSALv2 / SSPLv1 三重许可)。官方 `redis:8` 镜像仍以 `gosu redis` (UID 999) 降权, 与既有 Podman/K8s 启动与非 root 契约完全兼容; `io-threads` 在 Redis 8 中原生异步同时处理读写 (`io-threads-do-reads` 保留写入且在 Redis 8 为无害兼容项, 兼顾用户手动回切 `7.4.x` 或 Valkey 镜像); 系统白名单账号 (`-@all +<cmd>`) 与业务 `-@dangerous -@admin` 策略天然兼容 Redis 8 扩展的模块命令 ACL 分类。
