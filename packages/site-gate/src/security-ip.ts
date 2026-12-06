/**
 * `@iyowei/site-gate` IP 地址分类、DNS 钉选校验、子进程环境净化、LIFO 清理栈与安全编码原语 (`security-ip.ts`)。
 */
import { createHash } from 'node:crypto';
import { lookup as dnsLookup } from 'node:dns/promises';
import { isIP } from 'node:net';

import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';

const WINDOWS_RESERVED_NAMES: ReadonlySet<string> = new Set([
  'con',
  'prn',
  'aux',
  'nul',
  'com1',
  'com2',
  'com3',
  'com4',
  'com5',
  'com6',
  'com7',
  'com8',
  'com9',
  'lpt1',
  'lpt2',
  'lpt3',
  'lpt4',
  'lpt5',
  'lpt6',
  'lpt7',
  'lpt8',
  'lpt9',
]);

const SCRUBBED_ENV_EXACT: ReadonlySet<string> = new Set([
  'BUN_OPTIONS',
  'NODE_OPTIONS',
  'LD_PRELOAD',
  'LD_LIBRARY_PATH',
  'LD_AUDIT',
  'BASH_ENV',
  'ENV',
  'ZDOTDIR',
]);

const SCRUBBED_ENV_PREFIX_RE = /^(?:DYLD_|npm_config_)/i;

/** 剔除可劫持子进程加载器的危险环境变量 (BUN_OPTIONS / NODE_OPTIONS / LD_PRELOAD / DYLD_* / npm_config_*) */
export function buildSanitizedChildEnv(
  baseEnv: NodeJS.ProcessEnv = process.env,
  extra?: Readonly<Record<string, string>>,
): Record<string, string> {
  const clean: Record<string, string> = {};
  for (const [k, v] of Object.entries(baseEnv)) {
    if (v === undefined) continue;
    if (SCRUBBED_ENV_EXACT.has(k) || SCRUBBED_ENV_PREFIX_RE.test(k)) continue;
    clean[k] = v;
  }
  if (extra !== undefined) {
    for (const [k, v] of Object.entries(extra)) {
      if (SCRUBBED_ENV_EXACT.has(k) || SCRUBBED_ENV_PREFIX_RE.test(k)) continue;
      clean[k] = v;
    }
  }
  return clean;
}

export type IpClass =
  | 'public'
  | 'benchmark'
  | 'loopback'
  | 'private'
  | 'link-local'
  | 'cgnat'
  | 'reserved'
  | 'invalid';

function parseIpv4Octets(ip: string): [number, number, number, number] | null {
  const parts = ip.split('.');
  if (parts.length !== 4) return null;
  const nums: number[] = [];
  for (const part of parts) {
    if (!/^\d{1,3}$/.test(part)) return null;
    const n = Number(part);
    if (!Number.isInteger(n) || n < 0 || n > 255) return null;
    nums.push(n);
  }
  return [nums[0]!, nums[1]!, nums[2]!, nums[3]!];
}

function classifyIpv4Octets(a: number, b: number, c: number): IpClass {
  if (a === 127) return 'loopback';
  if (a === 0) return 'reserved';
  if (a === 10) return 'private';
  if (a === 172 && b >= 16 && b <= 31) return 'private';
  if (a === 192 && b === 168) return 'private';
  if (a === 169 && b === 254) return 'link-local';
  if (a === 100 && b >= 64 && b <= 127) return 'cgnat';
  if (a === 192 && b === 0 && (c === 0 || c === 2)) return 'reserved';
  if (a === 198 && (b === 18 || b === 19)) return 'benchmark';
  if (a === 198 && b === 51 && c === 100) return 'reserved';
  if (a === 203 && b === 0 && c === 113) return 'reserved';
  if (a >= 224) return 'reserved';
  return 'public';
}

function expandIpv6Groups(rawIp: string): number[] | null {
  const zoneIdx = rawIp.indexOf('%');
  const ip = (zoneIdx === -1 ? rawIp : rawIp.slice(0, zoneIdx)).toLowerCase();
  let working = ip;
  if (ip.includes('.')) {
    const lastColon = ip.lastIndexOf(':');
    if (lastColon === -1) return null;
    const v4 = parseIpv4Octets(ip.slice(lastColon + 1));
    if (v4 === null) return null;
    const hi = (v4[0] * 256 + v4[1]).toString(16);
    const lo = (v4[2] * 256 + v4[3]).toString(16);
    working = `${ip.slice(0, lastColon)}:${hi}:${lo}`;
  }
  const halves = working.split('::');
  if (halves.length > 2) return null;
  const left = halves[0] === '' ? [] : halves[0]!.split(':');
  const right =
    halves.length === 2 && halves[1] !== '' ? halves[1]!.split(':') : [];
  const missing = 8 - (left.length + right.length);
  if (halves.length === 1 && missing !== 0) return null;
  if (halves.length === 2 && missing < 0) return null;
  const full = [
    ...left,
    ...Array.from({ length: Math.max(0, missing) }, () => '0'),
    ...right,
  ];
  if (full.length !== 8) return null;
  const out: number[] = [];
  for (const hex of full) {
    if (!/^[0-9a-f]{1,4}$/.test(hex)) return null;
    out.push(Number.parseInt(hex, 16));
  }
  return out;
}

function classifyEmbeddedIpv4(hiGroup: number, loGroup: number): IpClass {
  const a = Math.floor(hiGroup / 256);
  const b = hiGroup % 256;
  const c = Math.floor(loGroup / 256);
  return classifyIpv4Octets(a, b, c);
}

/** 精确分类 IPv4 / IPv6 地址 (含 IPv4-mapped IPv6、NAT64 64:ff9b::/96、6to4、Teredo、CGNAT 与云元数据) */
export function classifyIpAddress(rawIp: string): IpClass {
  const trimmed = rawIp.trim().replace(/^\[|\]$/g, '');
  const kind = isIP(trimmed.split('%')[0] ?? trimmed);
  if (kind === 4) {
    const octets = parseIpv4Octets(trimmed);
    return octets === null
      ? 'invalid'
      : classifyIpv4Octets(octets[0], octets[1], octets[2]);
  }
  if (kind !== 6) return 'invalid';

  const g = expandIpv6Groups(trimmed);
  if (g === null) return 'invalid';
  const isZeroPrefix = (count: number): boolean => {
    for (let i = 0; i < count; i += 1) {
      if (g[i] !== 0) return false;
    }
    return true;
  };
  if (isZeroPrefix(7) && g[7] === 0) return 'reserved'; // ::
  if (isZeroPrefix(7) && g[7] === 1) return 'loopback'; // ::1
  if (
    (isZeroPrefix(5) && g[5] === 0xffff) ||
    (isZeroPrefix(4) && g[4] === 0xffff && g[5] === 0) ||
    isZeroPrefix(6)
  ) {
    return classifyEmbeddedIpv4(g[6]!, g[7]!);
  }
  // NAT64 well-known prefix 64:ff9b::/96 & local-use 64:ff9b:1::/48
  if (g[0] === 0x0064 && g[1] === 0xff9b && g[2] === 0 && g[3] === 0) {
    return classifyEmbeddedIpv4(g[6]!, g[7]!);
  }
  if (g[0] === 0x0064 && g[1] === 0xff9b && g[2] === 0x0001) return 'private';
  // 6to4 (2002::/16)
  if (g[0] === 0x2002) {
    const embedded = classifyEmbeddedIpv4(g[1]!, g[2]!);
    return embedded === 'public' ? 'reserved' : embedded;
  }
  // Teredo (2001:0000::/32)
  if (g[0] === 0x2001 && g[1] === 0x0000) return 'reserved';
  // ULA fc00::/7
  if (g[0]! >= 0xfc00 && g[0]! <= 0xfdff) return 'private';
  // Link-local fe80::/10
  if (g[0]! >= 0xfe80 && g[0]! <= 0xfebf) return 'link-local';
  // Deprecated site-local fec0::/10
  if (g[0]! >= 0xfec0 && g[0]! <= 0xfeff) return 'private';
  // Multicast ff00::/8
  if (g[0]! >= 0xff00) return 'reserved';
  // Documentation 2001:db8::/32
  if (g[0] === 0x2001 && g[1] === 0x0db8) return 'reserved';
  return 'public';
}

export function isLoopbackIp(ip: string): boolean {
  return classifyIpAddress(ip) === 'loopback';
}

export function isPrivateOrReservedIp(ip: string): boolean {
  return classifyIpAddress(ip) !== 'public';
}

export interface ResolvedHostPin {
  readonly hostname: string;
  readonly address: string;
  readonly family: 4 | 6;
  readonly isLoopback: boolean;
}

const INTERNAL_DOMAIN_SUFFIX_RE =
  /\.(?:local|localhost|internal|lan|home|arpa)$/i;

function isLikelyPublicFqdn(host: string): boolean {
  const lower = host.toLowerCase().replace(/\.$/, '');
  return (
    lower.includes('.') &&
    !INTERNAL_DOMAIN_SUFFIX_RE.test(lower) &&
    lower !== 'localhost'
  );
}

/** 解析主机名并执行 SSRF 策略校验 (返回钉选 IP 用于防 DNS Rebinding TOCTOU) */
export async function resolveAndPinHost(options: {
  readonly hostname: string;
  readonly allowLoopback: boolean;
  readonly locale?: SiteGateLocale;
  readonly lookupFn?: (
    hostname: string,
  ) => Promise<
    ReadonlyArray<{ readonly address: string; readonly family: number }>
  >;
}): Promise<ResolvedHostPin> {
  const locale = options.locale ?? 'zh';
  const rawHost = options.hostname.trim().replace(/^\[|\]$/g, '');
  const literalKind = isIP(rawHost);

  let records: ReadonlyArray<{
    readonly address: string;
    readonly family: number;
  }>;
  if (literalKind === 4 || literalKind === 6) {
    records = [{ address: rawHost, family: literalKind }];
  } else {
    const fn =
      options.lookupFn ??
      ((h: string) => dnsLookup(h, { all: true, verbatim: true }));
    try {
      records = await fn(rawHost);
    } catch (error) {
      throw new SiteGateError(
        'TARGET_UNREACHABLE',
        sgT(
          locale,
          `DNS 解析失败 (${rawHost}): ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
          `DNS resolution failed (${rawHost}): ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
        ),
        undefined,
        error,
      );
    }
  }

  if (records.length === 0) {
    throw new SiteGateError(
      'TARGET_UNREACHABLE',
      sgT(
        locale,
        `DNS 未返回任何 IP 地址: ${rawHost}`,
        `DNS returned no addresses for host: ${rawHost}`,
      ),
    );
  }

  const allowFakeIpTunnel = literalKind === 0 && isLikelyPublicFqdn(rawHost);
  let allLoopback = true;
  for (const rec of records) {
    const cls = classifyIpAddress(rec.address);
    if (cls !== 'loopback') allLoopback = false;
    if (cls === 'public') continue;
    if (cls === 'loopback' && options.allowLoopback) continue;
    // 兼容 Clash / Mihomo / Surge / Sing-box TUN Fake-IP 模式 (公网 FQDN 经本机代理映射到 RFC 2544 198.18.0.0/15);
    // 严禁 IP 字面量或内网后缀 (.local/.internal/.lan) 命中该放行条件
    if (cls === 'benchmark' && allowFakeIpTunnel) continue;
    throw new SiteGateError(
      'SSRF_BLOCKED',
      sgT(
        locale,
        `安全拦截 (SSRF): 目标 ${rawHost} 解析到受限地址 ${rec.address} (${cls})`,
        `Security error (SSRF): host ${rawHost} resolved to blocked address ${rec.address} (${cls})`,
      ),
      { hostname: rawHost, address: rec.address, ipClass: cls },
    );
  }

  const chosen = records[0]!;
  return {
    hostname: rawHost,
    address: chosen.address,
    family: chosen.family === 6 ? 6 : 4,
    isLoopback: allLoopback,
  };
}

/** 按真实 DNS 解析结果判定目标 URL 是否全部指向本机回环地址 (用于 `--allow-load` 安全护栏) */
export async function isLoopbackTarget(
  rawUrl: string,
  lookupFn?: (
    hostname: string,
  ) => Promise<
    ReadonlyArray<{ readonly address: string; readonly family: number }>
  >,
): Promise<boolean> {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return false;
  }
  const host = parsed.hostname.replace(/^\[|\]$/g, '');
  const literal = isIP(host);
  if (literal === 4 || literal === 6) return isLoopbackIp(host);
  try {
    const fn =
      lookupFn ?? ((h: string) => dnsLookup(h, { all: true, verbatim: true }));
    const records = await fn(host);
    return records.length > 0 && records.every((r) => isLoopbackIp(r.address));
  } catch {
    return false;
  }
}

/** LIFO 清理栈与收尾期冻结守卫 (防收尾期竞态再派生子进程) */
export class LifecycleGuard {
  private readonly stack: Array<() => Promise<void> | void> = [];
  private shuttingDown = false;

  public isShuttingDown(): boolean {
    return this.shuttingDown;
  }

  public assertNotShuttingDown(locale: SiteGateLocale = 'zh'): void {
    if (this.shuttingDown) {
      throw new SiteGateError(
        'CANCELLED',
        sgT(
          locale,
          '正在收尾清理中, 已冻结新子进程启动',
          'Shutdown in progress; new child process launches are frozen',
        ),
      );
    }
  }

  public register(cleanup: () => Promise<void> | void): () => void {
    this.stack.push(cleanup);
    let removed = false;
    return () => {
      if (removed) return;
      removed = true;
      const idx = this.stack.lastIndexOf(cleanup);
      if (idx !== -1) this.stack.splice(idx, 1);
    };
  }

  public async cleanupAll(): Promise<void> {
    this.shuttingDown = true;
    while (this.stack.length > 0) {
      const fn = this.stack.pop()!;
      try {
        await fn();
      } catch {
        // 确保其余清理项不受单项异常影响
      }
    }
  }
}

/** 将 URL 或主机名转换为跨平台安全的目录名 Slug (兼容 Windows 保留设备名、防路径穿越与碰撞) */
export function toSafeHostSlug(hostOrUrl: string): string {
  let raw = hostOrUrl.trim();
  if (/^https?:\/\//i.test(raw)) {
    try {
      const parsed = new URL(raw);
      raw =
        parsed.port !== ''
          ? `${parsed.hostname}_${parsed.port}`
          : parsed.hostname;
    } catch {
      // 保留原始文本做安全清洗
    }
  } else if (/^[a-z0-9.-]+:\d{1,5}$/i.test(raw)) {
    raw = raw.replace(':', '_');
  }
  const lowered = raw.toLowerCase();
  const sanitized = lowered
    .replace(/[^a-z0-9._-]+/g, '_')
    .replace(/\.{2,}/g, '_')
    .replace(/^[_.-]+|[_.-]+$/g, '');
  let base = sanitized === '' ? 'host' : sanitized;
  if (WINDOWS_RESERVED_NAMES.has(base.split('.')[0] ?? base)) {
    base = `_${base}`;
  }
  const needsHash = base !== lowered || base.length > 80;
  if (needsHash) {
    const hash = createHash('sha256').update(lowered).digest('hex').slice(0, 8);
    const prefix = base.slice(0, 64).replace(/[_.-]+$/, '') || 'host';
    return `${prefix}-${hash}`;
  }
  return base;
}

const HTML_ESCAPE_RE = /[&<>"'`]/g;
const HTML_ESCAPE_MAP: Readonly<Record<string, string>> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
  '`': '&#96;',
};

/** 严格转义 HTML 特殊字符防 XSS (纯安全字符串零替换快路径) */
export function escapeHtml(input: string): string {
  if (!HTML_ESCAPE_RE.test(input)) return input;
  HTML_ESCAPE_RE.lastIndex = 0;
  return input.replace(HTML_ESCAPE_RE, (ch) => HTML_ESCAPE_MAP[ch] ?? ch);
}
