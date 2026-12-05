# `@iyowei/wake` API 面与网络传输设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/wake` (见[主包文档入口](../README.md))

## 1. 设计目标

1. 在 Bun 与 Node.js (`>= 22.18.0`) 下提供一致的 Wake-on-LAN 可编程 API, 保持零第三方运行时依赖。
2. 默认区隔 VPN/虚拟隧道网卡 (`utun`、`wg`、`tailscale`、`docker` 等) 与真实局域网 NIC, 在本地同网段发包时绑源地址定向 UDP 广播 (`:9` / `:7`), 避免广播流量误入隧道接口导致丢弃。
3. 跨网段场景下按目标配置 `relays[]` 依次经 `ssh` (`BatchMode=yes`, 严格参数白名单, 禁用 shell 拼接) 触发中继主机本地广播, 前序节点离线或响应超时自动故障转移至下一个中继, 全中继失败再视 `--no-local-fallback` 决定是否回退本机广播。
4. 配置与所有状态操作支持全内存注入 (`WakeDeps`: `network`、`relay`、`clock`), 确保单测与契约测试在离线沙箱下确定性执行。

## 2. 配置契约 (`config.json` v1)

- 路径解析优先级: 显式 `--config` > 环境变量 `WAKE_CONFIG` > POSIX `~/.config/wake/config.json` (或 `$XDG_CONFIG_HOME/wake/config.json`) / Windows `%APPDATA%\wake\config.json`。
- 目标条目字段:
  - `macs`: 非空规范化 MAC 列表 (支持同一主机多个可唤醒网卡);
  - `host` / `port`: 可选就绪探测 IP/主机名与 TCP 端口 (缺省 `22`);
  - `broadcast`: 可选显式定向广播 IPv4 列表;
  - `relays`: 可选 SSH 中继列表 (按顺序故障转移);
  - `remoteWakeBin`: 可选远端中继节点 `wake` 可执行路径 (缺省 `'wake'`, 允许绝对路径、命令名或 `~/` 开头路径, 禁止 `..`、`~/` 裸前缀、`~user/...` 及控制/元字符, 与 `relay-protocol.ts` 同源校验);
  - `note`: 可选人工备注说明;
  - `waitTimeoutMs` / `relayTimeoutMs`: 等待上线与单中继超时毫秒数 (缺省 `90_000` / `10_000`)。

## 3. 公开 API

- `wakeTarget(options, deps?)`: 执行预检 -> 中继故障转移或本机广播 -> 可选就绪轮询与周期补发, 支持 `options.signal` (`AbortSignal`) 即时中断并返回/抛出 `CANCELLED`, 支持 `options.locale?: WakeLocale` 原生双语, 正常返回 `WakeReport` (`already-online` / `dispatched` / `woken` / `timeout`)。
- `diagnoseWake(options?, deps?)`: 严格只读环境体检 (`config`、`interfaces`、目标 TCP 连通性、SSH 中继可用性, 支持 `locale?: WakeLocale`), 绝不发出魔术包。
- `resolveWakeConfigPath` / `resolveDefaultWakeConfigPath` / `validateWakeConfig` / `resolveTargetFromConfig` / `loadWakeConfig` / `tryLoadWakeConfig` / `saveWakeConfig` / `upsertWakeTarget` / `removeWakeTarget`: 带 `0o600` 权限、符号链接防逃逸及 Win32 设备命名空间前缀 (`\\.\` / `\\?\`) 拒收保护的原子配置管理与配置结构校验。
- `normalizeMac` / `normalizeMacList` / `buildMagicPacket` / `computeBroadcastIpv4` / `sameIpv4Subnet`: 102 字节标准魔术包及纯算术 IPv4 子网运算。
- `listLocalLanInterfaces` / `resolveBroadcastTargets` / `sendUdpMagicBurst` / `probeTcpPort` / `discoverArpNeighbors`: 底层网卡过滤、UDP 突刺、TCP 握手探测及 ARP 邻接表解析。
- `sanitizeLine` / `WakeLocale`: 单行输出净化原语与源头原生双语 (`'zh' | 'en'`, 见 [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md))。
- `WakeError` / `isWakeError`: 结构化错误类 (`CONFIG_ABSENT` / `CONFIG_READ_FAILED` / `CONFIG_INVALID` / `CONFIG_WRITE_FAILED` / `TARGET_NOT_FOUND` / `INVALID_TARGET` / `INVALID_MAC` / `INVALID_HOST` / `INVALID_PORT` / `INVALID_BROADCAST` / `INVALID_RELAY` / `NETWORK_FAILED` / `RELAY_FAILED` / `CANCELLED`)。

## 4. 本机网卡过滤、纯算术子网计算与 ARP 解析 (`network.ts` / `magic.ts`)

平时在笔记本上唤醒同局域网设备, 本机往往同时挂着 VPN 隧道、虚拟机网桥或容器网口。直接向全局广播地址 `255.255.255.255` 发包, 系统默认路由很容易把流量拐进隧道口, 目标主板网卡根本收不到。`network.ts` 与 `magic.ts` 把网卡筛除、子网匹配、定向发包与邻接设备发现拆成了可独立单测的纯确定性步骤。

### 虚拟与隧道网卡过滤 (`VIRTUAL_IFACE_PREFIXES`)

`listLocalLanInterfaces()` 从 `os.networkInterfaces()` 采集外部 IPv4 接口 (`family === 'IPv4' && !internal` 且通过 `parseIpv4Octets` 校验), 对接口名转小写后按模块私有列表 `VIRTUAL_IFACE_PREFIXES` 做前缀匹配, 命中任一前缀即标为 `isVirtual: true` 并排在物理局域网网卡之后 (`isVirtual` 升序, 同组按名称字典序排序), 这 23 个过滤前缀包括,

- **VPN 与隧道接口**: `utun`、`tun`、`tap`、`wg`、`tailscale`、`zt`、`zerotier`、`gif`、`stf`;
- **容器与虚拟化网桥**: `docker`、`br-`、`veth`、`vethernet`、`hyper-v`、`vmnet`、`vmware`、`vboxnet`、`virtualbox`、`virbr`;
- **系统本地与无线直连辅助接口**: `lo`、`llw`、`awdl`、`meta`。

`resolveBroadcastTargets()` 优先只从 `!nic.isVirtual` 的物理接口挑选出站通道, 只有本机一块物理局域网 IPv4 网卡都找不到时, 才退而接受包含虚拟接口在内的全部列表。若调用方传入的 `host` 是合法 IPv4, `resolveBroadcastTargets()` 会再用 `sameIpv4Subnet` 筛出与目标同网段的候选接口 (`matchedSubnet === true`); 若未命中任何同子网物理接口且用户未显式指定 `broadcast`, 唤醒编排层 (`wake.ts`) 会继续向候选广播地址发包, 同时附加一条 `LOCAL_SUBNET_MISMATCH` 告警提醒可能跨网段。

### 无位运算纯算术 IPv4 子网计算 (`magic.ts`)

为满足仓库静态规范对位运算符的禁用约束, `magic.ts` 全程使用整数整除与区间跨度 (`span = 256 - mask`) 完成 IPv4 校验与子网运算,

- **严格八位组校验 (`parseIpv4Octets` / `parseIpv4NetmaskOctets`)**: 点分四段均须满足 `/^\d{1,3}$/` 且在 `0..255` 内, 拒绝前导零 (如 `010`) 防八进制歧义; 子网掩码额外要求每段属于连续前缀合法集合 `{0, 128, 192, 224, 240, 248, 252, 254, 255}`, 且一旦出现非 `255` 段, 后续各段必须全为 `0`, 拒绝非连续掩码;
- **定向广播计算 (`computeBroadcastIpv4`)**: 逐段按掩码字节 `m` 与 IP 字节 `a` 算术推导 (`m === 255` 保留 `a`; `m === 0` 取 `255`; 其余情况取 `Math.floor(a / (256 - m)) * (256 - m) + (256 - m) - 1`), 非法输入返回 `null` (网卡列表计算时若返回 `null` 则回退 `'255.255.255.255'`);
- **同子网判定 (`sameIpv4Subnet`)**: 仅对掩码段非 `0` 的位组比较 `Math.floor(a[i] / (256 - mask)) === Math.floor(b[i] / (256 - mask))`, 全部匹配才返回 `true`, 输入不合法统一返回 `false`。

### 定向源地址 UDP 突刺与 ARP 邻接表 (`discoverArpNeighbors`) 解析边界

`resolveBroadcastTargets()` 按「显式 `--broadcast` > 选中接口的定向广播地址 > IPv4 `host` 本身 > `255.255.255.255`」的顺序收集并去重目的地址 `destinations`, 同时提取选中接口的 `sourceAddresses`。随后 `sendUdpMagicBurst()` 为每个 `mac` 构造标准 102 字节 AMD 魔术包 (`6` 字节 `0xff` 加 `16` 遍 `6` 字节 MAC), 默认连发 `2` 轮 (`rounds`, 轮间间隔 `roundIntervalMs = 350` ms), 每轮遍历每个源地址创建 `udp4` 套接字 (`reuseAddr: true`), 调用 `socket.bind(0, sourceAddress)` 锁定出站网卡并开启 `socket.setBroadcast(true)`, 向每个目的地址的 `9` 号与 `7` 号端口各连发 `repeatPerDestination` (默认 `2`) 份。单包发送异常只记入 `warnings` 不打断其余端口或目的地址, 仅当全轮次 `totalSent === 0` 时才抛出 `WakeError('NETWORK_FAILED')`。

在 `wake init` 交互向导里, `discoverArpNeighbors()` 读取本机 ARP 邻接表 (操作系统缓存近期通信过的局域网主机 IP 与 MAC 映射的本地表) 来帮用户预填设备参数, 具体执行与解析边界如下:

- **无 shell 分平台探测**: 通过 `resolveAbsoluteBinary(..., { preferStandardFirst: false })` 按平台语义遍历过滤后的绝对 `PATH` 目录 (`win32` / `posix`, 跳过空与相对条目), 未命中时再回退系统固定绝对路径 (Windows 如 `%SystemRoot%\system32\ARP.EXE`, Linux 如 `/usr/sbin/ip`、`/sbin/ip`, macOS 如 `/usr/sbin/arp`) 并用 `execFile` 直接拉起 (注入 `LC_ALL=C`、`LANG=C`、`windowsHide: true`, 默认超时 `2_500` ms)。Linux 优先执行 `ip -4 neigh show`, 失败或空输出时回退 `arp -an`; macOS / 其他 POSIX 执行 `arp -an`; Windows 执行 `arp -a`。命令失败或空输出不抛异常, 平滑返回 `[]`;
- **三端格式确定性解析 (`parseArpTableOutput`)**: 逐行匹配 Linux `ip -4 neigh show` (`<ip> dev <iface> lladdr <mac> [state]`)、Linux `net-tools` 与 macOS/BSD `arp -an` (`(<ip>) at <mac> ... on <iface>`) 以及 Windows `arp -a` (`<ip> <17 位连字符 MAC> <state>`);
- **脏条目过滤与去重**: IPv4 须通过 `parseIpv4Octets` 校验, MAC 须通过 `normalizeMac` 归一 (类似 BSD 输出里的 `(incomplete)` 会因校验失败被静默跳过); `isUsefulNeighborMac()` 额外剔除全零 `00:00:00:00:00:00`、广播 `ff:ff:ff:ff:ff:ff`、IPv4 组播前缀 `01:00:5e:` 与 IPv6 组播前缀 `33:33:`, 最后按 `${ip}|${mac}` 去重并保持首次出现顺序。

## 5. SSH 中继防注入与有序故障转移协议 (`relay.ts` / `relay-protocol.ts` / `wake.ts`)

跨网段唤醒需要借助目标局域网里的常开主机 (跳板机) 代发广播。由于中继别名、目标主机名与远端可执行路径经常直接来自配置文件或命令行参数, 若未加约束就传给 `ssh` 或拼进远端命令串, 像 `-oProxyCommand=...` 这样的参数或带分号的恶意输入就会造成 SSH 选项注入或远端 shell 注入。`relay.ts` (进程执行) 与 `relay-protocol.ts` (零 I/O 纯协议构造与输出解析) 均严格作为内部模块隐藏 (禁止经 `index.ts` 公开导出), 并与 `magic.ts`、`config.ts` 一起用多重白名单封死注入路径。

### 前导横线与字符集防注入 (`validateSafeRelay` / `validateSafeHost`)

所有进入中继调用链与配置载入的标识都必须在进入子进程前通过白名单校验:

- **`validateSafeHost` (`magic.ts`)**: 去除首尾空白后拒绝空串、以 `-` 开头 (拦截 SSH 选项注入)、长度超过 `253`、包含控制字符 (`\p{Cc}`) 或空白及 shell 元字符 (`[;&|$`<>\\()[\]{}!*?~'"\s]`), 失败抛 `WakeError('INVALID_HOST')`;
- **`validateSafeRelay` (`magic.ts`)**: 在同样拦截空串、前导 `-` (限制总长 `<= 255`)、控制字符与 shell 元字符/空白的基础上, 进一步要求整体严格匹配 `/^[a-zA-Z0-9._:@-]+$/` (仅放行 SSH 别名、`user@host` 或点分十进制 IPv4), 失败抛 `WakeError('INVALID_RELAY')`;
- **远端命令与实参再校验 (`relay-protocol.ts` 与 `config.ts`)**: `assertSafeRemoteCommand()` (`relay-protocol.ts`, 配置校验层 `config.ts` 与其保持一致) 校验 `remoteWakeBin` (缺省 `'wake'`), 先按 `trimmed.startsWith('~/') ? trimmed.slice(2) : trimmed` 提取路径主体, 拒绝空串、空主体 (`~/` 裸前缀)、前导 `-`、`..` 路径穿越、非前缀 `~/` 的波浪线 (如 `~root/wake` 或中段 `~`) 以及 `/^[a-zA-Z0-9._/@-]+$/` 以外的字符; `assertSafeRemoteToken()` (`relay-protocol.ts`) 用 `SAFE_REMOTE_TOKEN_RE = /^[a-zA-Z0-9._:@-]+$/` 复核传向远端的每个实参, 确保即使内部调用路径也不会透传危险符号。

### 固定 `ssh -T -n -o BatchMode=yes` 参数白名单与禁 shell 拼接

`runSshExec()` 先经 `resolveAbsoluteBinary` 定位 `ssh` 绝对路径 (优先检查系统标准路径: Windows 为 `%SystemRoot%\System32\OpenSSH\ssh.exe`, POSIX 为 `/usr/bin/ssh`、`/usr/local/bin/ssh`, 未命中再按绝对 `PATH` 目录回退解析), 全程直接调用 `execFile(sshBin, sshArgs, ...)` 而不经过任何 shell 拼接 (`execFile` 默认不启用 shell), 透传 `AbortSignal` 防取消后残留孤儿 `ssh` 进程, 并锁定注入 `LC_ALL=C`、`LANG=C` 与 `windowsHide: true`。传给本地 `ssh` 的选项固定为防交互与防转发白名单加上 `--` 选项结束符, 不允许从外部配置拼接任意 `-o` 选项,

```text
ssh -T -n -o BatchMode=yes -o ClearAllForwardings=yes -o ForwardAgent=no -o ControlMaster=no -o ConnectTimeout=<2..15> -o ServerAliveInterval=3 -o ServerAliveCountMax=2 -- <safeRelay> <remoteBin> ...
```

其中 `-T` / `-n` / `ClearAllForwardings=yes` / `ForwardAgent=no` / `ControlMaster=no` 防止用户 `~/.ssh/config` 里的伪终端、转发或复用配置污染 JSON 输出与扩大权限面; `BatchMode=yes` 保证遇未配置免密或需要交互确认时立即失败而不挂死自动化流程; `ConnectTimeout` 按单中继 `timeoutMs` 向上取整秒数并钳制在 `2..15` 秒; `--` 放在 `safeRelay` 之前, 与 `validateSafeRelay` 构成双保险, 防止中继名被本地 `ssh` 误当作旗标。

### 远端指令构造与有序故障转移协议

`buildRemoteWakeArgs()` 仅在 `plan.relays.length > 0` 时根据本机掌握的目标信息构造远端 `wake` 命令,

- **本地已知 MAC (优先无状态直传)**: 传递归一化 `--mac` (支持多网卡重复传入) 以及可选 `--host`、`--port`、`--broadcast`, 让跳板机即使没有自己的 `config.json` 也能直接发包;
- **本地无 MAC 且指定目标别名**: 当 `!localOnly`、提供 `target` 与 `--relay` 但本地未配置或未传入 MAC 时 (`allowRemoteLookup`), 改为传递 `<targetName>` 委托跳板机查询自身配置;
- **固定远端运行模式**: 尾部固定追加 `--local-only --no-wait --force --json`, 强制跳板机只在自己所处局域网直发广播、跳过嵌套中继与在线短路、不阻塞等待开机并输出 JSON。

拿到远端输出后, `parseRelayWakeOutput()` 严格把 `stdout` 解析为非数组 JSON 对象, 同时兼容远端 `wake-cli --json` 实际吐出的裸 `WakeReport` 载荷 (`ok !== false`, 且 `(dispatched === true && status ∈ {'dispatched', 'woken'}) || status === 'already-online'`) 与传统 `{ ok: true }` 信封 (`already-online` 缺省 `packetsSent` 按 `0` 计, 其余按 `1` 计, `destinations` 过滤为字符串数组); 只要命令退出码非 `0`、响应超时、JSON 解析失败或未包含合法成功态, 一律判为本跳失败防假阳性。只读体检接口 `probeSshRelay()` (`wake doctor` 调用) 则通过 `runSshExec` 执行 `[remoteBin, '-V']`, 显式区分本地 `spawn` 失败 (`ENOENT`/`EACCES`)、超时、退出码 `255` (SSH 不可达, `reachable: false`) 与 SSH 已通但远端缺少 `wake` (`reachable: true, remoteWakeAvailable: false`)。

执行层 `wake.ts` (`dispatchOnce`) 按 `plan.relays` 列表顺序逐一尝试中继 (`relayTimeoutMs` 缺省 `10_000` ms, 透传 `AbortSignal`), 每台结果都写入 `relayAttempts[]`, 任一中继返回 `ok: true` 即刻采纳 (`method: 'relay'`, 记入 `activeRelay`), 后续等待上线期间的周期补发 (`reburstIntervalMs` 默认 `15_000` ms, 每轮 `1` 遍) 优先尝试 `activeRelay` 并保留其余中继作为故障转移队列, 回退本机时清空过期 `activeRelay` 并汇入补发记录与告警。若列表中全部中继均告失败:

1. 若开启 `noLocalFallback`, 直接拼接全部失败原因抛出 `WakeError('RELAY_FAILED')`, 绝不偷发本机广播;
2. 若本地不掌握目标 MAC (`!hasExplicitMacs`), 同样抛出 `WakeError('RELAY_FAILED')`;
3. 否则记入 `RELAY_FALLBACK` 告警, 自动降级回退本机 `sendUdpMagicBurst()` (`method: 'local'`)。
