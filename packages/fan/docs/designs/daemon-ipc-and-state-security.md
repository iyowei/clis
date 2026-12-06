# 本地守护 IPC 与状态存储安全设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/fan` (见 [主包文档入口](../README.md))

在 macOS 上写 `AppleSMC` 需要 `root` 权限。如果每次调速都弹一次 `sudo` 密码, 交互体验会非常割裂; 但如果为了省去 `sudo` 而放开一个不设防的本地 socket (套接字), 本机任何恶意进程就能借这个 `root` 守护提权或乱改系统状态。`@iyowei/fan` 通过受严格白名单和双向身份验真约束的 Unix Domain Socket (`fan.sock`) 解决这个矛盾, 实现首次授权后免 `sudo` 调速。

## `fan.sock` `v=1` 白名单协议

守护进程 (`fan-helper daemon`) 在 `/Library/Application Support/iyowei-fan/fan.sock` 监听单行 JSON IPC 请求 (`packages/fan/native/ipc.c` 与 `packages/fan/src/ipc.ts`), 协议版本固定为 `v: 1`。

为了把 `root` 进程暴露的攻击面压到最小, 服务端对请求体做**封闭白名单校验**:

- 顶层只允许出现 `v`、`op`、`requests`、`persist`、`updates`、`reattach`、`boostTempC`、`boostFullTempC` 这 8 个字段;
- `op` 只开放两个操作:
  - `ping`: 只允许 `{ "v": 1, "op": "ping" }`, 用于存活探活;
  - `mutate`: 携带必填布尔持久化开关 `persist`、风扇变更列表 `requests` (`fanIndex`、`kind: "auto" | "manual"`、`targetRpm`) 及可选 `updates` (`persist: true` 且 `requests` 非空时必填) / `reattach`; 未携带 `boostTempC` 与 `boostFullTempC` 时 `requests` 须为 1..16 条, 而在 `persist: true` 下携带 `boostTempC` (`30–85` 有限数字或 `null` 恢复默认 `45°C`) 和/或 `boostFullTempC` (`35–95` 有限数字或 `null` 恢复默认 `63°C`) 时允许 `requests: []` (最多 16 条) 仅更新散热曲线并由守护即时按当前热点温度重评估托管风扇;
- **绝对不接收**文件路径、任意 SMC FourCC (4 字符 AppleSMC 键名) 键名、shell 命令或可执行参数。`mutate` 里的目标转速在服务端按真实 `F{i}Mn` / `F{i}Mx` 校验范围 (越界打回 `INVALID_SPEED`), `boostTempC` 按 `30–85°C`、`boostFullTempC` 按 `35–95°C` 校验并在合并既有状态后额外校验 `targetFull >= targetStart + 5°C` (非法、越界或跨度不足均打回 `INVALID_TEMPERATURE`, 且 `persist: false` 禁止夹带 `boostTempC` 或 `boostFullTempC`)。

## 双向身份验真 (`getpeereid`) 与路径完整性校验

只校验报文内容还不够, 客户端和服务端必须互相验明正身:

- **服务端验客户端 (`is_authorized_peer`)**: 收到连接后立刻调用 macOS 的 `getpeereid(fd, &peer_uid, &peer_gid)` 查询对端进程的有效 UID 和 GID。守护以 `root` 运行时, 只放行 `peer_uid == 0` (root 自身) 或属于 `admin` 管理员组的本地用户 (通过 `getgrnam("admin")` 与 `getgrouplist` 核对); 套接字文件权限设为 `root:admin` `0660`, 普通非管理员账户连 `connect()` 都过不去。
- **客户端验服务端 (`cmd_ipc_client`)**: 客户端在 `connect()` 之前会无条件调用 `path_has_symlink_ancestor` 自根向下排查 `fan.sock` 全部祖先路径组件是否含符号链接 (仅豁免 macOS 标准根软链 `/var`、`/tmp`、`/etc`), 再用 `lstat` 核查父目录和 `fan.sock` 本身确为真实目录与 `S_ISSOCK` 套接字 (拒绝符号链接与非套接字); 在 `require_root` 为真 (生产模式硬性开启, 不可通过环境变量关闭) 时进一步强制要求属主为 `uid == 0`、无全局可写位 (`mode & 0002 == 0`), 并在 `connect()` 成功后调用 `getpeereid` 复核对端确为 `uid == 0` 的进程, 才把指令发出去。

## 16 KiB / 2.0s Slowloris 防护与 fail-closed

恶意客户端即使连上 socket, 也可能只发半个 JSON 占着连接不放 (Slowloris 慢速连接耗尽攻击) 或灌入超大载荷撑爆内存。`ipc.h` 与 `ipc.c` 卡死了两条硬指标:

- **请求载荷上限 `16 KiB`** (`MAX_IPC_REQUEST_BYTES = 16384`): 累计接收字节严格超过 16 KiB 时立即回写错误 JSON 行并断开 (未满上限且缺少换行符的慢速连接则受下方 `2.0s` 读截止时间兜底断开);
- **单连接读/写截止时间 `2.0s`** (`IPC_CONN_TIMEOUT_SEC = 2.0`): 从 `accept` 起以 `2.0s` 截止时间盯紧鉴权与请求读取循环 (`poll` 检查剩余时间, 超时立即断开), `dispatch_request` 的 SMC I/O 完成后另起独立 `+ 2.0s` 截止时间发回响应。

所有安全校验不通过的情况 (`ipc_untrusted`、`ipc_unauthorized`) 一律走 **fail-closed** 策略: 客户端直接抛 `FanError('PERMISSION_DENIED')`, **绝不静默降级回 `sudo`**。此外, 当守护处于系统睡眠态 (`is_sleeping`) 时会拒绝一切 `mutate` 请求, 处于合盖或后台维护唤醒暂停态 (`is_suspended`) 时会拒绝手动锁速 (`wants_manual`) 但放行 `auto` / 纯 `boostTempC` / `boostFullTempC` 更新, 均返回 `DAEMON_FAILED` (`reason: 'daemon_suspended'`), 因不属于 `ipc_unavailable`, 客户端同样不回退 `sudo` 而直接向调用方报错。只有在 `isIpcUnavailableError(error)` 为真 (即 `DAEMON_FAILED` 且 `reason === 'ipc_unavailable'`, 代表守护尚未安装、停服或 `fan.sock` 不可达) 时, 控制器才会按需回退直连 `/usr/bin/sudo` 调用 `fan-helper`。

## `state.json` 原子校验与硬件回滚

持久化状态文件位于 `/Library/Application Support/iyowei-fan/state.json` (`v1`), 由 TS 侧 (`packages/fan/src/state.ts`) 与 C 侧 (`packages/fan/native/state_fs.c`) 共同维护同一套校验语义:

1. **防符号链接攻击**: 无论读还是写, TS 侧 (`readPersistedState` / `assertNoSymlinkPath`) 与 C 侧 (`read_and_validate_state` / `atomic_write_bytes` / `path_has_symlink_ancestor` / `ensure_dir_secure`) 均自根向下对**全部祖先中间路径组件**及目标自身逐一执行 `lstat` 符号链接检查 (仅豁免 macOS 标准根软链 `/var`、`/tmp`、`/etc`, C 侧临时文件亦通过 `O_NOFOLLOW` 打开), 发现符号链接即拒绝操作 (读盘及 TS 侧校验直接抛 `STATE_CORRUPT`), 从源头堵住路径中途被软链掉包;
2. **前置损坏拦截**: 执行持久化写操作 (`set` / `max` / `min` / `auto` / `setBoostTemp`) 前先读盘合并现有状态。如果磁盘上的 `state.json` 已经损坏 (非法 JSON、超过 `65,536` 字节上限、schema 版本不对、条目超限或 `boostTempC` / `boostFullTempC` 非法/越界/温差不足 `5°C`), 直接拒绝写入, 不动硬件也不覆盖旧文件; 只读 `status` 或临时 `--once` (`persist: false`) 则正常返回硬件读数并附带 `STATE_CORRUPT` 告警;
3. **原子落盘与失败回滚**: 写盘时先写同目录临时文件, 设好 `0644` 权限再原子 `rename` 覆盖目标文件。如果多风扇 `AppleSMC` 写入半途失败 (C 侧 `handle_mutate`), 或硬件写入已经成功但紧接着写 `state.json` 失败且错误不是 `PERMISSION_DENIED`, 无论 TS 控制器还是 C IPC 服务端都会立即拿写入前保存的风扇快照 (`prev[]`) 做一次尽最大努力的硬件回滚, 并抛出明确说明回滚结果 (已回滚或回滚失败) 的错误, 避免出现"风扇已经锁速, 状态文件里却没记上"的分裂状态。

4. **特权路径环境覆盖拒止 (`untrusted_env_path`)**:
   - `FAN_STATE_PATH` 与默认精确路径 (`DEFAULT_FAN_STATE_PATH`) 不完全一致 (即便留在同目录下更换文件名) 时, 在守护装卸/需要变更的同步 (`installPersistDaemon` / `uninstallPersistDaemon` / `ensurePersistDaemon`, 其中 `ensurePersistDaemon` 在已确认 `unchanged` 无需写入时直接跳过)、持久化本地守护 IPC 写入 (`shouldPersist === true` 与非空 `apply()`) 以及 `createMacOsFanStateStore` 的 `root`/`sudo` 落盘路径 (非 root 路径按顺序先做路径形态、软链与父目录权限前置校验) 均 fail-closed 抛 `FanError('PERMISSION_DENIED', ..., { details: { reason: 'untrusted_env_path', path } })` 拒行;
   - `FAN_SOCKET_PATH` 与默认精确路径 (`DEFAULT_DAEMON_SOCKET_PATH`) 不完全一致时, 在特权守护装卸/同步 (`daemon.ts`) 同样以 `untrusted_env_path` 拒行; 而在客户端 IPC (`createMacOsDaemonIpc`) 中则由 `fan-helper ipc-client` (`requireRootSocket`) 执行路径、属主与对端凭证校验: `mutate()` 对异常或无权套接字直接 fail-closed 抛 `PERMISSION_DENIED` (`reason: 'ipc_untrusted'` 或 `'ipc_unauthorized'`), 套接字缺失或不可达时返回 `DAEMON_FAILED` (`reason: 'ipc_unavailable'`, 由控制器按需回退 `/usr/bin/sudo`), 只读 `ping()` 失败统一返回 `false`。
   - 上述防线防止调用方借环境变量诱导特权进程或守护读写任意文件 (仅显式传入受控 `deps` 选项的测试沙箱可注入自定义路径)。
5. **升级后自动守护同步 (`update-daemon-sync.ts`)**: `fan update` 在 macOS 完成真实升级后, 若本机已安装 `com.iyowei.fan`, 优先解析当前 CLI 入口 `process.argv[1]` (含 Homebrew `Cellar/.../libexec/bin/fan.mjs` 映射), 未命中再回退扫描 `PATH` 中的绝对路径定位新装 `fan`, 运行 `fan persist sync --json` (校验守护处于 `installed && running`、无遗留 `fan-daemon.py`, 且按 `fan-helper` SHA-256 摘要与 `plist` 全文一致比对按需重载, 未变化零 `sudo` 跳过), 并在 `fan update --json` 输出中附加 `daemonSync: { attempted, ok, action?, warning? }` 字段; 同步异常不破坏已成功的升级退出码。

## 修订记录

| 日期       | 修订说明                                                                                                                                         |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| 2026-12-03 | 初版: 依据 `native/ipc.c`、`src/ipc.ts`、`src/state.ts` 与 `src/controller.ts` 整理                                                              |
| 2026-12-03 | 补充 `native/state_fs.c` (`ensure_dir_secure`) 对全部祖先中间路径组件的符号链接检查                                                              |
| 2026-12-03 | 同步 TS 侧 `assertNoSymlinkPath` 与 C 侧 IPC 客户端全祖先软链检查及 SMC 半途写失败回滚                                                           |
| 2026-12-04 | 补充特权路径环境变量拒止 (`untrusted_env_path`) 与 `fan update` 后自动守护同步 (`update-daemon-sync`)                                            |
| 2026-12-06 | `mutate` 白名单新增可选 `boostTempC` (`30–85°C` / `null`) 与 `boostFullTempC` (`35–95°C` / `null`, 最小跨度 `5°C`) 及 `INVALID_TEMPERATURE` 校验 |
