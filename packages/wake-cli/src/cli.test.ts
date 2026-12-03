/**
 * `@iyowei/wake-cli` 顶层 CLI 编排集成测试 (含双语切换、非交互 init、list、doctor 与超时退出码)。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { runWakeCli } from './cli.ts';

const dirs: string[] = [];

function allocDir(): string {
  const d = mkdtempSync(join(tmpdir(), 'wake-cli-test-'));
  dirs.push(d);
  return d;
}

afterEach(() => {
  while (dirs.length > 0) {
    rmSync(dirs.pop()!, { recursive: true, force: true });
  }
});

describe('wake-cli 顶层命令编排', () => {
  test('完整闭环: init 非交互写入 -> list JSON -> doctor 只读 -> wake 上线与超时退 1', async () => {
    const dir = allocDir();
    const cfgPath = join(dir, 'wake', 'config.json');

    const initOut: string[] = [];
    const initErr: string[] = [];
    const initCode = await runWakeCli(
      [
        'init',
        '--config',
        cfgPath,
        '--name',
        'workstation',
        '--mac',
        '00:11:22:33:44:55',
        '--host',
        '192.0.2.10',
        '--relay',
        'bastion-a',
        '--default',
        '--yes',
        '--lang',
        'en',
      ],
      {
        isInteractive: () => false,
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: (l) => initOut.push(l),
        err: (l) => initErr.push(l),
      },
    );
    expect(initCode, initErr.join('\n')).toBe(0);
    expect(initOut.join('\n')).toContain('Saved target workstation');

    const listOut: string[] = [];
    const listCode = await runWakeCli(
      ['list', '--config', cfgPath, '--json', '--lang', 'zh'],
      {
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: (l) => listOut.push(l),
      },
    );
    expect(listCode).toBe(0);
    const listParsed = JSON.parse(listOut.join('\n')) as {
      defaultTarget: string;
      targets: Record<string, { macs: string[] }>;
    };
    expect(listParsed.defaultTarget).toBe('workstation');
    expect(listParsed.targets.workstation?.macs).toEqual(['00:11:22:33:44:55']);

    const docOut: string[] = [];
    const docCode = await runWakeCli(
      ['doctor', '--config', cfgPath, '--json'],
      {
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: (l) => docOut.push(l),
        deps: {
          network: {
            listInterfaces: () => [],
            probeTcp: async () => ({ reachable: false, latencyMs: 3 }),
            sendUdpBurst: async () => {
              throw new Error('doctor must not send UDP packets');
            },
          },
          relay: {
            probeRelay: async ({ relay }) => ({
              relay,
              reachable: true,
              remoteWakeAvailable: true,
              remoteWakeVersion: '1.0.0',
            }),
          },
        },
      },
    );
    expect(docCode).toBe(0);
    expect(JSON.parse(docOut.join('\n')).relays[0].remoteWakeVersion).toBe(
      '1.0.0',
    );

    const wakeOut: string[] = [];
    const wakeCode = await runWakeCli(
      ['--config', cfgPath, '--json', 'workstation'],
      {
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: (l) => wakeOut.push(l),
        deps: {
          network: {
            probeTcp: async () => ({ reachable: true, latencyMs: 2 }),
          },
        },
      },
    );
    expect(wakeCode).toBe(0);
    expect(JSON.parse(wakeOut.join('\n')).status).toBe('already-online');

    const timeoutOut: string[] = [];
    const timeoutErr: string[] = [];
    let nowMs = 0;
    const timeoutCode = await runWakeCli(
      ['workstation', '--config', cfgPath, '-t', '1', '--lang', 'en'],
      {
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: (l) => timeoutOut.push(l),
        err: (l) => timeoutErr.push(l),
        deps: {
          clock: {
            now: () => nowMs,
            sleep: async () => {
              nowMs += 1_500;
            },
          },
          network: {
            probeTcp: async () => ({ reachable: false, latencyMs: 1 }),
          },
          relay: {
            dispatchViaRelay: async () => ({ ok: true, packetsSent: 2 }),
          },
        },
      },
    );
    expect(timeoutCode).toBe(1);
    expect(timeoutOut.join('\n')).toContain('wait timed out');
    expect(timeoutErr.join('\n')).toContain('before timeout');
  });

  test('lang 与 update --help 及 --version / --help 正常工作', async () => {
    const out: string[] = [];
    expect(await runWakeCli(['-V'], { out: (l) => out.push(l) })).toBe(0);
    expect(out[0]).toMatch(/^\d+\.\d+\.\d+/);

    const helpOut: string[] = [];
    expect(
      await runWakeCli(['--lang', 'en', '--help'], {
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: (l) => helpOut.push(l),
      }),
    ).toBe(0);
    expect(helpOut.join('\n')).toContain('Usage');

    const langErr: string[] = [];
    expect(
      await runWakeCli(['--lang'], {
        err: (l) => langErr.push(l),
      }),
    ).toBe(1);
    expect(langErr.length).toBeGreaterThan(0);

    const updOut: string[] = [];
    expect(
      await runWakeCli(['update', '--help'], {
        out: (l) => updOut.push(l),
      }),
    ).toBe(0);
    expect(updOut.join('\n')).toContain('WAKE');
  });
});

describe('wake-cli 运行期 SIGINT 取消', () => {
  test('wake 等待上线期间收到 SIGINT 立即停等清行并返回退出码 130', async () => {
    const dir = allocDir();
    const cfgPath = join(dir, 'wake', 'config.json');
    expect(
      await runWakeCli(
        [
          'init',
          '--config',
          cfgPath,
          '--name',
          'nas',
          '--mac',
          'aa:bb:cc:dd:ee:ff',
          '--host',
          '192.0.2.99',
          '--yes',
        ],
        {
          isInteractive: () => false,
          colorChannels: () => ({ stdout: false, stderr: false }),
          out: () => {},
          err: () => {},
        },
      ),
    ).toBe(0);

    const out: string[] = [];
    const stderrChunks: string[] = [];
    const code = await runWakeCli(
      ['nas', '--config', cfgPath, '-t', '30', '--lang', 'zh'],
      {
        colorChannels: () => ({ stdout: false, stderr: true }),
        out: (l) => out.push(l),
        stderrWrite: (chunk) => stderrChunks.push(chunk),
        deps: {
          clock: {
            now: () => 0,
            sleep: async () => {
              process.emit('SIGINT', 'SIGINT');
              await new Promise((r) => setTimeout(r, 50));
            },
          },
          network: {
            listInterfaces: () => [],
            sendUdpBurst: async () => ({
              packetsSent: 1,
              destinations: ['255.255.255.255'],
              sourceAddresses: [],
              warnings: [],
            }),
            probeTcp: async () => ({ reachable: false, latencyMs: 1 }),
          },
        },
      },
    );

    expect(code).toBe(130);
    expect(out).toEqual([]);
    const errText = stderrChunks.join('');
    expect(errText).toContain('\r\u001B[2K');
    expect(errText).toContain('已取消等待上线');
  });

  test('--lang en 模式下参数校验、告警与中继失败原因零中文泄漏', async () => {
    const cjkRe = /[\u4e00-\u9fff]/;
    const errMac: string[] = [];
    const codeMac = await runWakeCli(['--lang', 'en', '--mac', 'invalid'], {
      colorChannels: () => ({ stdout: false, stderr: false }),
      out: () => {},
      err: (l) => errMac.push(l),
    });
    expect(codeMac).toBe(1);
    expect(errMac.join('\n')).toContain('Invalid MAC address');
    expect(errMac.join('\n')).not.toMatch(cjkRe);

    const errPort: string[] = [];
    const codePort = await runWakeCli(['--lang', 'en', '--port', '99999'], {
      colorChannels: () => ({ stdout: false, stderr: false }),
      out: () => {},
      err: (l) => errPort.push(l),
    });
    expect(codePort).toBe(1);
    expect(errPort.join('\n')).toContain('Invalid TCP port');
    expect(errPort.join('\n')).not.toMatch(cjkRe);

    const outFallback: string[] = [];
    const codeFallback = await runWakeCli(
      [
        '--lang',
        'en',
        '--mac',
        '00:11:22:33:44:55',
        '--host',
        '192.0.2.50',
        '--relay',
        'bastion-1',
        '--no-wait',
      ],
      {
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: (l) => outFallback.push(l),
        err: () => {},
        deps: {
          network: {
            listInterfaces: () => [],
            probeTcp: async () => ({ reachable: false, latencyMs: 1 }),
            sendUdpBurst: async () => ({
              packetsSent: 1,
              destinations: ['255.255.255.255'],
              sourceAddresses: [],
              warnings: [],
            }),
          },
          relay: {
            dispatchViaRelay: async ({ locale }) => ({
              ok: false,
              reason:
                locale === 'en'
                  ? 'SSH jump host timed out'
                  : 'SSH 中继响应超时',
            }),
          },
        },
      },
    );
    expect(codeFallback).toBe(0);
    const rendered = outFallback.join('\n');
    expect(rendered).toContain('SSH jump host timed out');
    expect(rendered).toContain('fell back to local LAN UDP broadcast');
    expect(rendered).not.toMatch(cjkRe);

    // 统一 --json 契约: --version --json / lang --json / 报错结构化 JSON
    const verJsonOut: string[] = [];
    expect(
      await runWakeCli(['--version', '--json'], {
        version: '0.1.0',
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: (l) => verJsonOut.push(l),
      }),
    ).toBe(0);
    expect(JSON.parse(verJsonOut.join('\n'))).toEqual({
      ok: true,
      version: '0.1.0',
    });

    const errJsonOut: string[] = [];
    expect(
      await runWakeCli(['--lang', 'en', '--mac', 'invalid', '--json'], {
        colorChannels: () => ({ stdout: false, stderr: false }),
        out: () => {},
        err: (l) => errJsonOut.push(l),
      }),
    ).toBe(1);
    expect(JSON.parse(errJsonOut.join('\n'))).toMatchObject({
      ok: false,
      error: { code: 'INVALID_ARGUMENT' },
    });
  });
});
