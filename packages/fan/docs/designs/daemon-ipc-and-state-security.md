# 本地守护 IPC 与状态存储安全设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/fan` (见 [主包文档入口](../README.md))

在 macOS 上写 `AppleSMC` 需要 `root` 权限。如果每次调速都弹一次 `sudo` 密码, 交互体验会非常割裂; 但如果为了省去 `sudo` 而放开一个不设防的本地 socket (套接字), 本机任何恶意进程就能借这个 `root` 守护提权或乱改系统状态。`@iyowei/fan` 通过受严格白名单和双向身份验真约束的 Unix Domain Socket (`fan.sock`) 解决这个矛盾, 实现首次授权后免 `sudo` 调速。

## `fan.sock` `v=1` 白名单协议

守护进程 (`fan-helper daemon`) 在 `/Library/Application Support/iyowei-fan/fan.sock` 监听单行 JSON IPC 请求 (`packages/fan/native/ipc.c` 与 `packages/fan/src/ipc.ts`), 协议版本固定为 `v: 1`。

为了把 `root` 进程暴露的攻击面压到最小, 服务端对请求体做**封闭白名单校验**:

- 顶层只允许出现 `v`、`op`、`requests`、`persist`、`updates`、`reattach` 这 6 个字段;
- `op` 只开放两个操作:
  - `ping`: 只允许 `{ "v": 1, "op": "ping" }`, 用于存活探活;
  - `mutate`: 携带 1 到 16 条风扇变更 (`fanIndex`、`kind: "auto" | "manual"`、`targetRpm`) 及可选持久化开关 `persist` / `updates` / `reattach`;
- **绝对不接收**文件路径、任意 SMC FourCC (4 字符 AppleSMC 键名) 键名、shell 命令或可执行参数。`mutate` 里的目标转速也会在服务端按真实 `F{i}Mn` / `F{i}Mx` 再卡一遍范围, 越界直接打回 `INVALID_SPEED`。

## 双向身份验真 (`getpeereid`) 与路径完整性校验

只校验报文内容还不够, 客户端和服务端必须互相验明正身:

- **服务端验客户端 (`is_authorized_peer`)**: 收到连接后立刻调用 macOS 的 `getpeereid(fd, &peer_uid, &peer_gid)` 查询对端进程的有效 UID 和 GID。守护以 `root` 运行时, 只放行 `peer_uid == 0` (root 自身) 或属于 `admin` 管理员组的本地用户 (通过 `getgrnam("admin")` 与 `getgrouplist` 核对); 套接字文件权限设为 `root:admin` `0660`, 普通非管理员账户连 `connect()` 都过不去。
- **客户端验服务端 (`cmd_ipc_client`)**: 在 `require_root` 为真 (生产模式硬性开启, 不可通过环境变量关闭) 时, 客户端在 `connect()` 之前会先调用 `path_has_symlink_ancestor` 自根向下排查 `fan.sock` 全部祖先路径组件是否含符号链接 (仅豁免 macOS 标准根软链 `/var`、`/tmp`、`/etc`), 再用 `lstat` 核查父目录和 `fan.sock` 本身: 必须是真实目录和 `S_ISSOCK` 套接字, 拒绝符号链接, 属主必须是 `uid == 0` 且不能有全局可写位 (`mode & 0002 == 0`)。`connect()` 成功后, 再调一次 `getpeereid` 确认对端确确实实是 `uid == 0` 的进程, 才把指令发出去。

## 16 KiB / 2.0s Slowloris 防护与 fail-closed

恶意客户端即使连上 socket, 也可能只发半个 JSON 占着连接不放 (Slowloris 慢速连接耗尽攻击) 或灌入超大载荷撑爆内存。`ipc.h` 与 `ipc.c` 卡死了两条硬指标:

- **请求载荷上限 `16 KiB`** (`MAX_IPC_REQUEST_BYTES = 16384`): 读满 16 KiB 还没看到换行符就直接断开;
- **单连接总截止时间 `2.0s`** (`IPC_CONN_TIMEOUT_SEC = 2.0`): 从 `accept` 开始算死线, 读写全程用 `poll` 盯紧剩余时间, 超时立刻断开。

所有安全校验不通过的情况 (`ipc_untrusted`、`ipc_unauthorized`) 一律走 **fail-closed** 策略: 客户端直接抛 `FanError('PERMISSION_DENIED')`, **绝不静默降级回 `sudo`**。只有在 `isIpcUnavailableError(error)` 为真 (即 `DAEMON_FAILED` 且 `reason === 'ipc_unavailable'`, 代表守护尚未安装或 `fan.sock` 还没建起来) 时, 控制器才会按需回退直连 `/usr/bin/sudo` 调用 `fan-helper`。

## `state.json` 原子校验与硬件回滚

持久化状态文件位于 `/Library/Application Support/iyowei-fan/state.json` (`v1`), 由 TS 侧 (`packages/fan/src/state.ts`) 与 C 侧 (`packages/fan/native/state_fs.c`) 共同维护同一套校验语义:

1. **防符号链接攻击**: 无论读还是写, TS 侧 (`readPersistedState` / `assertNoSymlinkPath`) 与 C 侧 (`read_and_validate_state` / `atomic_write_bytes` / `path_has_symlink_ancestor` / `ensure_dir_secure`) 均自根向下对**全部祖先中间路径组件**及目标自身逐一执行 `lstat` 符号链接检查 (仅豁免 macOS 标准根软链 `/var`、`/tmp`、`/etc`, C 侧临时文件亦通过 `O_NOFOLLOW` 打开), 发现符号链接即拒绝操作 (读盘及 TS 侧校验直接抛 `STATE_CORRUPT`), 从源头堵住路径中途被软链掉包;
2. **前置损坏拦截**: 执行持久化写操作 (`set` / `max` / `min` / `auto`) 前先读盘合并现有状态。如果磁盘上的 `state.json` 已经损坏 (非法 JSON、schema 版本不对或条目超限), 直接拒绝写入, 不动硬件也不覆盖旧文件; 只读 `status` 或临时 `--once` (`persist: false`) 则正常返回硬件读数并附带 `STATE_CORRUPT` 告警;
3. **原子落盘与失败回滚**: 写盘时先写同目录临时文件, 设好 `0644` 权限再原子 `rename` 覆盖目标文件。如果多风扇 `AppleSMC` 写入半途失败 (C 侧 `handle_mutate`), 或硬件写入已经成功但紧接着写 `state.json` 失败且错误不是 `PERMISSION_DENIED`, 无论 TS 控制器还是 C IPC 服务端都会立即拿写入前保存的风扇快照 (`prev[]`) 做一次尽最大努力的硬件回滚, 并抛出明确说明回滚结果 (已回滚或回滚失败) 的错误, 避免出现"风扇已经锁速, 状态文件里却没记上"的分裂状态。

4. **特权路径环境覆盖拒止 (`untrusted_env_path`)**: 执行需 `sudo` 提权的守护装卸 (`installPersistDaemon` / `uninstallPersistDaemon` / `ensurePersistDaemon`) 或状态落盘 (`createMacOsFanStateStore`) 时, 若检测到 `FAN_STATE_PATH` 或 `FAN_SOCKET_PATH` 环境变量将路径改写为非默认系统目录, 直接抛 `FanError('PERMISSION_DENIED', ..., { details: { reason: 'untrusted_env_path', path } })` 拒行, 防止调用方环境借环境变量诱导 root 进程读写任意文件 (仅显式传入受控 `deps` 选项的测试沙箱可注入自定义路径)。
5. **升级后自动守护同步 (`update-daemon-sync.ts`)**: `fan update` 在 macOS 完成真实升级后, 若本机已安装 `com.iyowei.fan`, 优先通过绝对 `PATH` 解析到的新装 `fan` 可执行文件运行 `fan persist sync --json` (按 `fan-helper` 与 `plist` 摘要比对按需重载, 未变化零 `sudo` 跳过), 并在 `fan update --json` 输出中附加 `daemonSync: { attempted, ok, action?, warning? }` 字段; 同步异常不破坏已成功的升级退出码。

## 修订记录

| 日期       | 修订说明                                                                                              |
| ---------- | ----------------------------------------------------------------------------------------------------- |
| 2026-12-03 | 初版: 依据 `native/ipc.c`、`src/ipc.ts`、`src/state.ts` 与 `src/controller.ts` 整理                   |
| 2026-12-03 | 补充 `native/state_fs.c` (`ensure_dir_secure`) 对全部祖先中间路径组件的符号链接检查                   |
| 2026-12-03 | 同步 TS 侧 `assertNoSymlinkPath` 与 C 侧 IPC 客户端全祖先软链检查及 SMC 半途写失败回滚                |
| 2026-12-04 | 补充特权路径环境变量拒止 (`untrusted_env_path`) 与 `fan update` 后自动守护同步 (`update-daemon-sync`) |
