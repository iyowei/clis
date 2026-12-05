/**
 * `@iyowei/wake` 原生网络原语: 本机 IPv4 网卡过滤、定向 UDP 魔术包广播、TCP 就绪探测与 ARP 邻接发现。
 * 全程零第三方依赖、零 shell 字符串拼接。
 */
import { execFile } from 'node:child_process';
import { createSocket } from 'node:dgram';
import { createConnection } from 'node:net';
import { networkInterfaces } from 'node:os';
import { win32 } from 'node:path';

import { WakeError, sleepCancelable, throwIfAborted } from './errors.ts';
import { type WakeLocale, loc } from './locale.ts';
import {
  buildMagicPacket,
  computeBroadcastIpv4,
  normalizeMac,
  parseIpv4Octets,
  sameIpv4Subnet,
} from './magic.ts';
import { resolveAbsoluteBinary, resolveWindowsSystemRoot } from './relay.ts';
import type {
  ArpNeighborEntry,
  LocalLanInterface,
  TcpProbeResult,
  UdpBurstResult,
} from './types.ts';

const VIRTUAL_IFACE_PREFIXES =
  'utun tun tap wg wireguard openvpn bridge tailscale zt docker br- veth vethernet hyper-v vmnet vmware vboxnet virtualbox zerotier virbr lo gif stf llw awdl meta'.split(
    ' ',
  );

const BROADCAST_PORTS = [9, 7] as const;

function isLikelyVirtualInterface(name: string): boolean {
  const lower = name.toLowerCase();
  return VIRTUAL_IFACE_PREFIXES.some((prefix) => lower.startsWith(prefix));
}

/** 枚举本机外向 IPv4 网卡并标注虚拟/隧道接口 (优先真实物理局域网 NIC) */
export function listLocalLanInterfaces(
  readInterfaces: typeof networkInterfaces = networkInterfaces,
): LocalLanInterface[] {
  const all = readInterfaces();
  const out: LocalLanInterface[] = [];
  for (const [ifaceName, addrs] of Object.entries(all)) {
    if (!Array.isArray(addrs)) continue;
    for (const info of addrs) {
      if (info.family !== 'IPv4' || info.internal) continue;
      if (parseIpv4Octets(info.address) === null) continue;
      const broadcast =
        computeBroadcastIpv4(info.address, info.netmask) ?? '255.255.255.255';
      out.push({
        name: ifaceName,
        address: info.address,
        netmask: info.netmask,
        broadcast,
        isVirtual: isLikelyVirtualInterface(ifaceName),
      });
    }
  }
  return out.sort((a, b) => {
    if (a.isVirtual !== b.isVirtual) return a.isVirtual ? 1 : -1;
    return a.name.localeCompare(b.name);
  });
}

/** 为本机发包计算最佳目的广播列表与绑定源 IPv4 (避免 WireGuard 等虚拟网卡抢占广播路由) */
export function resolveBroadcastTargets(options: {
  host?: string;
  explicitBroadcasts?: readonly string[];
  interfaces: readonly LocalLanInterface[];
}): {
  destinations: string[];
  sourceAddresses: string[];
  matchedSubnet: boolean;
} {
  const lanIfaces = options.interfaces.filter((nic) => !nic.isVirtual);
  const candidateIfaces =
    lanIfaces.length > 0 ? lanIfaces : [...options.interfaces];

  const hostIsIpv4 =
    options.host !== undefined && parseIpv4Octets(options.host) !== null;
  const sameSubnetIfaces = hostIsIpv4
    ? candidateIfaces.filter((nic) =>
        sameIpv4Subnet(nic.address, options.host!, nic.netmask),
      )
    : [];

  const matchedSubnet = sameSubnetIfaces.length > 0;
  const activeIfaces = matchedSubnet ? sameSubnetIfaces : candidateIfaces;

  const destinations: string[] = [];
  const seenDest = new Set<string>();
  const addDest = (ip: string | undefined): void => {
    if (ip === undefined || parseIpv4Octets(ip) === null) return;
    if (!seenDest.has(ip)) {
      seenDest.add(ip);
      destinations.push(ip);
    }
  };

  for (const explicit of options.explicitBroadcasts ?? []) {
    addDest(explicit);
  }
  for (const nic of activeIfaces) {
    addDest(nic.broadcast);
  }
  if (hostIsIpv4) {
    addDest(options.host);
  }
  addDest('255.255.255.255');

  const sourceAddresses: string[] = [];
  const seenSrc = new Set<string>();
  for (const nic of activeIfaces) {
    if (!seenSrc.has(nic.address)) {
      seenSrc.add(nic.address);
      sourceAddresses.push(nic.address);
    }
  }

  return { destinations, sourceAddresses, matchedSubnet };
}

function sendPacketAsync(
  socket: ReturnType<typeof createSocket>,
  packet: Uint8Array,
  port: number,
  address: string,
): Promise<void> {
  return new Promise((resolve, reject) => {
    socket.send(packet, 0, packet.byteLength, port, address, (error) => {
      if (error !== null && error !== undefined) reject(error);
      else resolve();
    });
  });
}

async function sendOneRound(
  socket: ReturnType<typeof createSocket>,
  packets: readonly Uint8Array[],
  destinations: readonly string[],
  sourceAddress: string | undefined,
  warnings: string[],
): Promise<number> {
  const tasks: Array<readonly [Uint8Array, string, number]> = [];
  for (const packet of packets) {
    for (const dest of destinations) {
      for (const port of BROADCAST_PORTS) tasks.push([packet, dest, port]);
    }
  }
  let sent = 0;
  for (const [packet, dest, port] of tasks) {
    try {
      await sendPacketAsync(socket, packet, port, dest);
      sent += 1;
    } catch (error) {
      warnings.push(
        `${sourceAddress ?? 'default'} -> ${dest}:${String(port)}: ${(error as Error).message}`,
      );
    }
  }
  return sent;
}

async function sendBoundBurst(
  packets: readonly Uint8Array[],
  destinations: readonly string[],
  sourceAddress: string | undefined,
  repeatPerDestination: number,
): Promise<{ sent: number; warnings: string[] }> {
  const socket = createSocket({ type: 'udp4', reuseAddr: true });
  const warnings: string[] = [];
  let sent = 0;

  const onRuntimeError = (err: Error): void => {
    warnings.push(`${sourceAddress ?? 'default'}: ${err.message}`);
  };

  try {
    await new Promise<void>((resolve, reject) => {
      socket.once('error', reject);
      socket.bind(0, sourceAddress, () => {
        socket.removeListener('error', reject);
        socket.on('error', onRuntimeError);
        resolve();
      });
    });
    socket.setBroadcast(true);

    for (let r = 0; r < repeatPerDestination; r += 1) {
      sent += await sendOneRound(
        socket,
        packets,
        destinations,
        sourceAddress,
        warnings,
      );
    }
  } finally {
    socket.removeListener('error', onRuntimeError);
    try {
      socket.close();
    } catch {
      // 忽略关闭竞争异常
    }
  }

  return { sent, warnings };
}

/** 经由本机 UDP socket 发送多轮 WoL 魔术包突刺 */
export async function sendUdpMagicBurst(options: {
  macs: readonly string[];
  destinations: readonly string[];
  sourceAddresses: readonly string[];
  repeatPerDestination: number;
  rounds: number;
  roundIntervalMs: number;
  signal?: AbortSignal;
  locale?: WakeLocale;
}): Promise<UdpBurstResult> {
  const { locale } = options;
  throwIfAborted(options.signal, locale);
  if (options.destinations.length === 0) {
    throw new WakeError(
      'NETWORK_FAILED',
      loc(
        locale,
        '未找到可用的 IPv4 广播目的地址',
        'No usable IPv4 broadcast destination found',
      ),
    );
  }
  const packets = options.macs.map((mac) => buildMagicPacket(mac, locale));
  const sources: Array<string | undefined> =
    options.sourceAddresses.length > 0
      ? [...options.sourceAddresses]
      : [undefined];

  let totalSent = 0;
  const warnings: string[] = [];

  for (let round = 0; round < options.rounds; round += 1) {
    throwIfAborted(options.signal, locale);
    for (const src of sources) {
      throwIfAborted(options.signal, locale);
      try {
        const outcome = await sendBoundBurst(
          packets,
          options.destinations,
          src,
          options.repeatPerDestination,
        );
        totalSent += outcome.sent;
        warnings.push(...outcome.warnings);
      } catch (error) {
        warnings.push(`${src ?? 'default'} bind: ${(error as Error).message}`);
      }
    }
    if (round + 1 < options.rounds && options.roundIntervalMs > 0) {
      await sleepCancelable(
        undefined,
        options.roundIntervalMs,
        options.signal,
        locale,
      );
    }
  }

  if (totalSent === 0) {
    const detail =
      warnings[0] ?? loc(locale, '未知套接字错误', 'unknown socket error');
    throw new WakeError(
      'NETWORK_FAILED',
      loc(
        locale,
        `UDP 魔术包发送全部失败 (${detail})`,
        `All UDP magic packet sends failed (${detail})`,
      ),
    );
  }

  return {
    packetsSent: totalSent,
    destinations: [...options.destinations],
    sourceAddresses: [...options.sourceAddresses],
    warnings,
  };
}

/** 探测目标主机 TCP 端口连通性 (纯连通握手, 不读写业务数据) */
export function probeTcpPort(
  host: string,
  port: number,
  timeoutMs = 1_200,
  signal?: AbortSignal,
): Promise<TcpProbeResult> {
  const start = Date.now();
  if (signal?.aborted === true) {
    return Promise.resolve({
      reachable: false,
      latencyMs: 0,
      reason: 'ABORTED',
    });
  }
  return new Promise((resolve) => {
    let settled = false;
    const socket = createConnection({ host, port });

    const finish = (reachable: boolean, reason?: string): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener('abort', onAbort);
      socket.removeAllListeners();
      try {
        socket.destroy();
      } catch {
        // 清理连接尽力而为
      }
      resolve({
        reachable,
        latencyMs: Math.max(0, Date.now() - start),
        ...(reason !== undefined ? { reason } : {}),
      });
    };

    const onAbort = (): void => finish(false, 'ABORTED');
    signal?.addEventListener('abort', onAbort, { once: true });

    const timer = setTimeout(
      () => {
        finish(false, `timeout after ${String(timeoutMs)}ms`);
      },
      Math.max(50, timeoutMs),
    );

    socket.once('connect', () => finish(true));
    socket.once('error', (error: NodeJS.ErrnoException) => {
      finish(false, error.code ?? error.message);
    });
  });
}

function execNoShell(
  cmd: string,
  args: readonly string[],
  timeoutMs: number,
): Promise<{ ok: boolean; stdout: string }> {
  return new Promise((resolve) => {
    execFile(
      cmd,
      [...args],
      {
        encoding: 'utf8',
        timeout: timeoutMs,
        windowsHide: true,
        env: { ...process.env, LC_ALL: 'C', LANG: 'C' },
      },
      (error, stdout) => {
        if (error !== null) {
          resolve({ ok: false, stdout: '' });
          return;
        }
        resolve({ ok: true, stdout: stdout ?? '' });
      },
    );
  });
}

/** 补齐 macOS / BSD `arp -an` 省略前导零的十六进制分段 (如 `0:11:22:3:44:5` -> `00:11:22:03:44:05`) */
function padColonSeparatedMac(raw: string): string {
  const parts = raw.split(':');
  if (parts.length !== 6) return raw;
  if (!parts.every((part) => /^[0-9a-fA-F]{1,2}$/.test(part))) return raw;
  return parts.map((part) => part.padStart(2, '0')).join(':');
}

function isUsefulNeighborMac(mac: string): boolean {
  return (
    mac !== '00:00:00:00:00:00' &&
    mac !== 'ff:ff:ff:ff:ff:ff' &&
    !mac.startsWith('01:00:5e:') &&
    !mac.startsWith('33:33:')
  );
}

function tryRecordNeighbor(
  entries: ArpNeighborEntry[],
  seen: Set<string>,
  ip: string,
  rawMac: string,
  extra: { iface?: string; state?: string },
): void {
  if (parseIpv4Octets(ip) === null) return;
  try {
    const mac = normalizeMac(padColonSeparatedMac(rawMac));
    if (!isUsefulNeighborMac(mac)) return;
    const key = `${ip}|${mac}`;
    if (seen.has(key)) return;
    seen.add(key);
    entries.push({
      ip,
      mac,
      ...(extra.iface !== undefined ? { iface: extra.iface } : {}),
      ...(extra.state !== undefined ? { state: extra.state } : {}),
    });
  } catch {
    // 忽略 `(incomplete)` 等非 6 字节 MAC 行
  }
}

/** 解析 `ip -4 neigh show` 与 `arp -an` 输出 (纯确定性解析, 供 `wake init` 自动建议目标) */
export function parseArpTableOutput(raw: string): ArpNeighborEntry[] {
  const entries: ArpNeighborEntry[] = [];
  const seen = new Set<string>();

  for (const line of raw.split(/\r?\n/)) {
    const trimmed = line.trim();
    if (trimmed === '') continue;

    // Linux `ip -4 neigh show`: 192.0.2.10 dev eth0 lladdr 00:11:22:33:44:55 REACHABLE
    const ipNeigh =
      /^(\d{1,3}(?:\.\d{1,3}){3})\s+dev\s+(\S+)\s+lladdr\s+([0-9a-fA-F:.-]+)(?:\s+(\S+))?/.exec(
        trimmed,
      );
    if (ipNeigh !== null) {
      tryRecordNeighbor(entries, seen, ipNeigh[1]!, ipNeigh[3]!, {
        iface: ipNeigh[2]!,
        state: ipNeigh[4],
      });
      continue;
    }

    // macOS / BSD `arp -an` 与 Linux net-tools `arp -an`:
    //   macOS: ? (192.0.2.10) at 00:11:22:33:44:55 on en0 ifscope [ethernet]
    //   Linux: ? (192.0.2.10) at 00:11:22:33:44:55 [ether] PERM on eth0
    const bsdArp =
      /\((\d{1,3}(?:\.\d{1,3}){3})\)\s+at\s+([0-9a-fA-F:.-]+)(?:\s+\[[^\]]+\])?(?:\s+[A-Z]+)*\s+on\s+(\S+)/.exec(
        trimmed,
      );
    if (bsdArp !== null) {
      tryRecordNeighbor(entries, seen, bsdArp[1]!, bsdArp[2]!, {
        iface: bsdArp[3]!,
      });
      continue;
    }

    // Windows `arp -a`:  192.0.2.10   00-11-22-33-44-55   dynamic
    const winArp =
      /^(\d{1,3}(?:\.\d{1,3}){3})\s+([0-9a-fA-F-]{17})\s+(\S+)/.exec(trimmed);
    if (winArp !== null) {
      tryRecordNeighbor(entries, seen, winArp[1]!, winArp[2]!, {
        state: winArp[3]!,
      });
    }
  }

  return entries;
}

function resolveSystemNetworkBin(
  name: 'ip' | 'arp',
  platform: NodeJS.Platform,
): string | null {
  let fallbacks: readonly string[];
  if (platform === 'win32') {
    const sysRoot = resolveWindowsSystemRoot();
    fallbacks = [win32.join(sysRoot, 'System32', `${name}.exe`)];
  } else if (name === 'ip') {
    fallbacks = ['/usr/sbin/ip', '/sbin/ip', '/usr/bin/ip', '/bin/ip'];
  } else {
    fallbacks = ['/usr/sbin/arp', '/sbin/arp', '/usr/bin/arp', '/bin/arp'];
  }
  // ip/arp 优先遵循过滤后的绝对 PATH 目录 (保障 CI/PTY 沙箱桩与用户工具链可覆写, 同时拒绝相对条目), 未命中再回退固定系统路径
  return resolveAbsoluteBinary(name, fallbacks, platform, {
    preferStandardFirst: false,
  });
}

/** 读取本机 ARP 邻接表发现近期通信过的局域网主机 */
export async function discoverArpNeighbors(
  options: { platform?: NodeJS.Platform; timeoutMs?: number } = {},
): Promise<ArpNeighborEntry[]> {
  const platform = options.platform ?? process.platform;
  const timeoutMs = options.timeoutMs ?? 2_500;

  if (platform === 'linux') {
    const ipBin = resolveSystemNetworkBin('ip', platform);
    if (ipBin !== null) {
      const ipRes = await execNoShell(
        ipBin,
        ['-4', 'neigh', 'show'],
        timeoutMs,
      );
      if (ipRes.ok && ipRes.stdout.trim() !== '') {
        return parseArpTableOutput(ipRes.stdout);
      }
    }
  }

  const arpArgs = platform === 'win32' ? ['-a'] : ['-an'];
  const arpBin = resolveSystemNetworkBin('arp', platform);
  if (arpBin !== null) {
    const arpRes = await execNoShell(arpBin, arpArgs, timeoutMs);
    if (arpRes.ok && arpRes.stdout.trim() !== '') {
      return parseArpTableOutput(arpRes.stdout);
    }
  }
  return [];
}
