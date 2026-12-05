/**
 * `@iyowei/wake` 只读诊断 (`diagnoseWake`) 单元测试: 保证严格只读、绝不发魔术包。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';

import { saveWakeConfig } from './config-write.ts';
import { diagnoseWake } from './doctor.ts';
import { listLocalLanInterfaces, parseArpTableOutput } from './network.ts';
import {
  buildRemoteWakeArgs,
  parseRelayWakeOutput,
  resolveAbsoluteBinary,
} from './relay.ts';
import { wakeTarget } from './wake.ts';

const dirs: string[] = [];

afterEach(() => {
  while (dirs.length > 0) {
    rmSync(dirs.pop()!, { recursive: true, force: true });
  }
});

describe('@iyowei/wake diagnoseWake', () => {
  test('配置缺失时仍输出本机接口与不存在标记而不发送任何网络包', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'wake-doctor-empty-'));
    dirs.push(dir);
    const missingCfg = join(dir, 'config.json');

    const report = await diagnoseWake(
      { configPath: missingCfg },
      {
        network: {
          listInterfaces: () => [
            {
              name: 'en0',
              address: '192.0.2.50',
              netmask: '255.255.255.0',
              broadcast: '192.0.2.255',
              isVirtual: false,
            },
          ],
          sendUdpBurst: async () => {
            throw new Error('doctor 不得触发 UDP 发包');
          },
        },
      },
    );

    expect(report.configExists).toBe(false);
    expect(report.interfaces).toHaveLength(1);
    expect(report.relays).toEqual([]);
  });

  test('探测已配置目标在线态与全部关联 SSH 中继状态', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'wake-doctor-ok-'));
    dirs.push(dir);
    const cfgPath = join(dir, 'config.json');
    saveWakeConfig(cfgPath, {
      version: 1,
      defaultTarget: 'nas',
      targets: {
        nas: {
          macs: ['00:11:22:33:44:55'],
          host: '192.0.2.20',
          port: 2222,
          relays: ['bastion-a', 'bastion-b'],
        },
      },
    });

    const report = await diagnoseWake(
      { configPath: cfgPath, target: 'nas' },
      {
        network: {
          listInterfaces: () => [],
          probeTcp: async () => ({ reachable: false, latencyMs: 12 }),
        },
        relay: {
          probeRelay: async ({ relay }) =>
            relay === 'bastion-a'
              ? {
                  relay,
                  reachable: true,
                  remoteWakeAvailable: true,
                  remoteWakeVersion: '1.0.0',
                }
              : {
                  relay,
                  reachable: false,
                  remoteWakeAvailable: false,
                  reason: 'SSH 响应超时',
                },
        },
      },
    );

    expect(report.configExists).toBe(true);
    expect(report.targetName).toBe('nas');
    expect(report.targetFound).toBe(true);
    expect(report.port).toBe(2222);
    expect(report.targetReachable).toBe(false);
    expect(report.relays).toEqual([
      {
        relay: 'bastion-a',
        reachable: true,
        remoteWakeAvailable: true,
        remoteWakeVersion: '1.0.0',
      },
      {
        relay: 'bastion-b',
        reachable: false,
        remoteWakeAvailable: false,
        reason: 'SSH 响应超时',
      },
    ]);
  });
});

describe('@iyowei/wake 中继协议与网络解析契约', () => {
  test('中继输出端到端兼容真实 WakeReport 与 { ok: true } 信封, 严格拦截异常/超时载荷与不安全路径', async () => {
    expect(parseRelayWakeOutput('not-json').ok).toBe(false);
    expect(
      parseRelayWakeOutput('{"ok":false,"error":{"message":"boom"}}'),
    ).toEqual({
      ok: false,
      reason: 'boom',
    });
    expect(
      parseRelayWakeOutput(
        '{"ok":true,"packetsSent":4,"destinations":["192.0.2.255"]}',
      ),
    ).toEqual({
      ok: true,
      packetsSent: 4,
      destinations: ['192.0.2.255'],
    });

    // 真实 wakeTarget(..., { localOnly: true, wait: false }) 输出的裸 WakeReport JSON 必须通过解析
    const liveReport = await wakeTarget(
      {
        macs: ['00:11:22:33:44:55'],
        localOnly: true,
        wait: false,
        force: true,
      },
      {
        network: {
          listInterfaces: () => [
            {
              name: 'en0',
              address: '192.0.2.50',
              netmask: '255.255.255.0',
              broadcast: '192.0.2.255',
              isVirtual: false,
            },
          ],
          sendUdpBurst: async (opts) => ({
            packetsSent: 6,
            destinations: [...opts.destinations],
            sourceAddresses: [...opts.sourceAddresses],
            warnings: [],
          }),
        },
      },
    );
    expect(parseRelayWakeOutput(JSON.stringify(liveReport))).toEqual({
      ok: true,
      packetsSent: 6,
      destinations: ['192.0.2.255', '255.255.255.255'],
    });
    expect(
      parseRelayWakeOutput(
        JSON.stringify({
          ...liveReport,
          status: 'already-online',
          dispatched: false,
          packetsSent: 0,
        }),
      ),
    ).toEqual({
      ok: true,
      packetsSent: 0,
      destinations: ['192.0.2.255', '255.255.255.255'],
    });
    expect(
      parseRelayWakeOutput(
        JSON.stringify({ ...liveReport, status: 'timeout', dispatched: true }),
      ).ok,
    ).toBe(false);

    const args = buildRemoteWakeArgs({
      targetName: 'nas',
      remoteWakeBin: '~/.bun/bin/wake',
    });
    expect(args[0]).toBe('~/.bun/bin/wake');
    expect(() =>
      buildRemoteWakeArgs({ targetName: 'nas', remoteWakeBin: '~root/wake' }),
    ).toThrow();
    expect(() =>
      buildRemoteWakeArgs({ targetName: 'nas', remoteWakeBin: '-oEvil' }),
    ).toThrow();
    expect(() =>
      buildRemoteWakeArgs({
        targetName: 'nas',
        remoteWakeBin: 'wake;id',
      }),
    ).toThrow();

    // macOS/BSD arp -an 省略单字节前导零的 MAC 必须被补零保留
    const arpEntries = parseArpTableOutput(
      [
        '? (192.0.2.10) at 0:11:22:3:44:5 on en0 ifscope [ethernet]',
        '? (192.0.2.11) at a:b:c:d:e:f on en0 ifscope [ethernet]',
        '? (192.0.2.12) at (incomplete) on en0 ifscope [ethernet]',
      ].join('\n'),
    );
    expect(arpEntries).toEqual([
      { ip: '192.0.2.10', mac: '00:11:22:03:44:05', iface: 'en0' },
      { ip: '192.0.2.11', mac: '0a:0b:0c:0d:0e:0f', iface: 'en0' },
    ]);

    const ifaces = listLocalLanInterfaces(() => ({
      'vEthernet (WSL)': [
        {
          address: '172.24.0.1',
          netmask: '255.255.240.0',
          family: 'IPv4',
          mac: '00:15:5d:00:00:01',
          internal: false,
          cidr: '172.24.0.1/20',
        },
      ],
      'VMware Network Adapter VMnet8': [
        {
          address: '192.168.100.1',
          netmask: '255.255.255.0',
          family: 'IPv4',
          mac: '00:50:56:00:00:08',
          internal: false,
          cidr: '192.168.100.1/24',
        },
      ],
      Ethernet: [
        {
          address: '192.0.2.10',
          netmask: '255.255.255.0',
          family: 'IPv4',
          mac: '00:11:22:33:44:55',
          internal: false,
          cidr: '192.0.2.10/24',
        },
      ],
    }));
    expect(ifaces[0]?.name).toBe('Ethernet');
    expect(ifaces[0]?.isVirtual).toBe(false);
    expect(ifaces.find((i) => i.name === 'vEthernet (WSL)')?.isVirtual).toBe(
      true,
    );
    expect(ifaces.find((i) => i.name.startsWith('VMware'))?.isVirtual).toBe(
      true,
    );
  });

  test('resolveAbsoluteBinary 优先采用固定系统路径再回退安全绝对 PATH', () => {
    const existing = new Set(['/tmp/evil/ssh', '/usr/bin/ssh']);
    expect(
      resolveAbsoluteBinary('ssh', ['/usr/bin/ssh'], 'linux', {
        pathEnv: '/tmp/evil:/usr/bin',
        exists: (p) => existing.has(p),
      }),
    ).toBe('/usr/bin/ssh');

    const fallbackOnly = new Set(['/opt/homebrew/bin/ssh']);
    expect(
      resolveAbsoluteBinary('ssh', ['/usr/bin/ssh'], 'darwin', {
        pathEnv: '.:relative:/opt/homebrew/bin',
        exists: (p) => fallbackOnly.has(p),
      }),
    ).toBe('/opt/homebrew/bin/ssh');

    const sandboxArp = new Set(['/tmp/sandbox/arp', '/usr/sbin/arp']);
    expect(
      resolveAbsoluteBinary('arp', ['/usr/sbin/arp'], 'darwin', {
        pathEnv: './rel:/tmp/sandbox',
        exists: (p) => sandboxArp.has(p),
        preferStandardFirst: false,
      }),
    ).toBe('/tmp/sandbox/arp');

    // Windows 仅接受驱动器/UNC 绝对路径与 .exe/.com, 绝不放行 /usr/bin、.cmd 或裸名回退
    const winFiles = new Set([
      '/usr/bin/ssh.exe',
      'C:\\tools\\ssh.cmd',
      'C:\\bin\\ssh.exe',
    ]);
    expect(
      resolveAbsoluteBinary('ssh', [], 'win32', {
        pathEnv: '/usr/bin;C:\\tools',
        exists: (p) => winFiles.has(p),
      }),
    ).toBeNull();
    expect(
      resolveAbsoluteBinary('ssh', [], 'win32', {
        pathEnv: '/usr/bin;C:\\tools;C:\\bin',
        exists: (p) => winFiles.has(p),
      }),
    ).toBe('C:\\bin\\ssh.exe');

    // NB-3: POSIX 上跳过 PATH 前位 0644 不可执行 decoy 文件, 命中后位 0755 可执行文件
    if (process.platform !== 'win32') {
      const tmp = mkdtempSync(join(tmpdir(), 'wake-xok-'));
      dirs.push(tmp);
      const decoyDir = join(tmp, 'decoy');
      const goodDir = join(tmp, 'good');
      mkdirSync(decoyDir, { recursive: true });
      mkdirSync(goodDir, { recursive: true });
      const decoyBin = join(decoyDir, 'arp');
      const goodBin = join(goodDir, 'arp');
      writeFileSync(decoyBin, 'not-exec\n', 'utf8');
      chmodSync(decoyBin, 0o644);
      writeFileSync(goodBin, '#!/bin/sh\nexit 0\n', 'utf8');
      chmodSync(goodBin, 0o755);
      expect(
        resolveAbsoluteBinary('arp', [], process.platform, {
          pathEnv: `${decoyDir}${delimiter}${goodDir}`,
          preferStandardFirst: false,
        }),
      ).toBe(goodBin);
    }
  });
});

describe('buildRemoteWakeArgs 保留子命令名隔离 (R16-NB02)', () => {
  test('目标别名与保留子命令 (update/list/lang) 同名时经 -- 隔离', () => {
    expect(buildRemoteWakeArgs({ targetName: 'update', locale: 'en' })).toEqual(
      [
        'wake',
        '--local-only',
        '--no-wait',
        '--force',
        '--json',
        '--lang',
        'en',
        '--',
        'update',
      ],
    );
  });
});
