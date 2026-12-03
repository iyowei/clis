/**
 * `@iyowei/wake` 原生双语 (`locale: 'en'` / 缺省 `'zh'`) 契约测试:
 * 验证所有校验器、配置读写、网络发包、SSH 中继、唤醒编排与只读诊断在 `locale: 'en'` 下零中文泄漏。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  removeWakeTarget,
  saveWakeConfig,
  upsertWakeTarget,
} from './config-write.ts';
import {
  loadWakeConfig,
  resolveTargetFromConfig,
  validateWakeConfig,
} from './config.ts';
import { diagnoseWake } from './doctor.ts';
import { isWakeError, throwIfAborted } from './errors.ts';
import {
  buildMagicPacket,
  normalizeMac,
  normalizeMacList,
  validateBroadcastIpv4,
  validatePort,
  validateSafeHost,
  validateSafeRelay,
  validateTargetName,
} from './magic.ts';
import { sendUdpMagicBurst } from './network.ts';
import { buildRemoteWakeArgs, parseRelayWakeOutput } from './relay.ts';
import { wakeTarget } from './wake.ts';

const CJK_RE = /[\u4e00-\u9fff]/;
const dirs: string[] = [];

function allocDir(): string {
  const dir = mkdtempSync(join(tmpdir(), 'wake-locale-test-'));
  dirs.push(dir);
  return dir;
}

afterEach(() => {
  while (dirs.length > 0) {
    rmSync(dirs.pop()!, { recursive: true, force: true });
  }
});

function catchWakeMessage(fn: () => unknown): string {
  try {
    fn();
  } catch (error) {
    expect(isWakeError(error)).toBe(true);
    return (error as Error).message;
  }
  expect.unreachable('Expected WakeError to be thrown');
}

async function catchAsyncWakeMessage(
  fn: () => Promise<unknown>,
): Promise<string> {
  try {
    await fn();
  } catch (error) {
    expect(isWakeError(error)).toBe(true);
    return (error as Error).message;
  }
  expect.unreachable('Expected async WakeError to be thrown');
}

describe('@iyowei/wake locale: en 零中文泄漏契约', () => {
  test('所有纯函数校验器在 locale: en 返回英文错误且默认保持中文向后兼容', () => {
    const enMessages = [
      catchWakeMessage(() => normalizeMac('', 'en')),
      catchWakeMessage(() => normalizeMac('invalid', 'en')),
      catchWakeMessage(() => normalizeMacList([], 'en')),
      catchWakeMessage(() => buildMagicPacket('invalid', 'en')),
      catchWakeMessage(() => validateTargetName('-bad', 'en')),
      catchWakeMessage(() => validateSafeHost('', 'en')),
      catchWakeMessage(() => validateSafeHost('a;b', 'en')),
      catchWakeMessage(() => validateBroadcastIpv4('not-ip', 'en')),
      catchWakeMessage(() => validateSafeRelay('', 'en')),
      catchWakeMessage(() => validateSafeRelay('bad relay', 'en')),
      catchWakeMessage(() => validatePort(70_000, 22, 'en')),
    ];
    for (const msg of enMessages) {
      expect(msg.length).toBeGreaterThan(0);
      expect(msg).not.toMatch(CJK_RE);
    }

    // 缺省 locale 默认中文 (向后兼容)
    expect(catchWakeMessage(() => normalizeMac(''))).toMatch(CJK_RE);
    expect(catchWakeMessage(() => validatePort(70_000))).toMatch(CJK_RE);
  });

  test('配置校验、加载、目标解析与原子写入在 locale: en 全部返回无中文英文错误', () => {
    const dir = allocDir();
    const missingPath = join(dir, 'missing.json');
    const badJsonPath = join(dir, 'bad.json');
    writeFileSync(badJsonPath, '{broken', 'utf8');
    const validPath = join(dir, 'config.json');
    saveWakeConfig(
      validPath,
      {
        version: 1,
        targets: {
          a: { macs: ['00:11:22:33:44:55'] },
          b: { macs: ['00:11:22:33:44:66'] },
        },
      },
      { locale: 'en' },
    );

    const enMessages = [
      catchWakeMessage(() => validateWakeConfig(null, 'en')),
      catchWakeMessage(() =>
        validateWakeConfig({ version: 2, targets: {} }, 'en'),
      ),
      catchWakeMessage(() => validateWakeConfig({ version: 1 }, 'en')),
      catchWakeMessage(() =>
        validateWakeConfig({ version: 1, targets: { a: 'x' } }, 'en'),
      ),
      catchWakeMessage(() =>
        validateWakeConfig({ version: 1, targets: { a: { macs: [] } } }, 'en'),
      ),
      catchWakeMessage(() =>
        validateWakeConfig({ version: 1, targets: { a: { macs: [1] } } }, 'en'),
      ),
      catchWakeMessage(() =>
        validateWakeConfig(
          {
            version: 1,
            targets: { a: { macs: ['00:11:22:33:44:55'], host: 1 } },
          },
          'en',
        ),
      ),
      catchWakeMessage(() =>
        validateWakeConfig(
          {
            version: 1,
            targets: { a: { macs: ['00:11:22:33:44:55'], broadcast: 'x' } },
          },
          'en',
        ),
      ),
      catchWakeMessage(() =>
        validateWakeConfig(
          {
            version: 1,
            targets: { a: { macs: ['00:11:22:33:44:55'], relays: [1] } },
          },
          'en',
        ),
      ),
      catchWakeMessage(() =>
        validateWakeConfig(
          {
            version: 1,
            targets: { a: { macs: ['00:11:22:33:44:55'], waitTimeoutMs: 'x' } },
          },
          'en',
        ),
      ),
      catchWakeMessage(() =>
        validateWakeConfig(
          {
            version: 1,
            targets: { a: { macs: ['00:11:22:33:44:55'], waitTimeoutMs: 100 } },
          },
          'en',
        ),
      ),
      catchWakeMessage(() =>
        validateWakeConfig(
          {
            version: 1,
            targets: {
              a: { macs: ['00:11:22:33:44:55'], remoteWakeBin: '../x' },
            },
          },
          'en',
        ),
      ),
      catchWakeMessage(() =>
        validateWakeConfig(
          {
            version: 1,
            targets: { a: { macs: ['00:11:22:33:44:55'], note: 9 } },
          },
          'en',
        ),
      ),
      catchWakeMessage(() =>
        validateWakeConfig({ version: 1, defaultTarget: 1, targets: {} }, 'en'),
      ),
      catchWakeMessage(() =>
        validateWakeConfig(
          { version: 1, defaultTarget: 'ghost', targets: {} },
          'en',
        ),
      ),
      catchWakeMessage(() => loadWakeConfig(missingPath, 'en')),
      catchWakeMessage(() => loadWakeConfig(badJsonPath, 'en')),
      catchWakeMessage(() =>
        resolveTargetFromConfig({ version: 1, targets: {} }, 'ghost', 'en'),
      ),
      catchWakeMessage(() =>
        resolveTargetFromConfig(
          { version: 1, targets: { a: { macs: ['00:11:22:33:44:55'] } } },
          'ghost',
          'en',
        ),
      ),
      catchWakeMessage(() =>
        resolveTargetFromConfig({ version: 1, targets: {} }, undefined, 'en'),
      ),
      catchWakeMessage(() =>
        resolveTargetFromConfig(
          {
            version: 1,
            targets: {
              a: { macs: ['00:11:22:33:44:55'] },
              b: { macs: ['00:11:22:33:44:66'] },
            },
          },
          undefined,
          'en',
        ),
      ),
      catchWakeMessage(() =>
        upsertWakeTarget(
          validPath,
          'a',
          { macs: ['00:11:22:33:44:55'] },
          { overwrite: false, locale: 'en' },
        ),
      ),
      catchWakeMessage(() =>
        removeWakeTarget(missingPath, 'a', { locale: 'en' }),
      ),
      catchWakeMessage(() =>
        removeWakeTarget(validPath, 'ghost', { locale: 'en' }),
      ),
    ];

    if (process.platform !== 'win32') {
      const linkPath = join(dir, 'link.json');
      symlinkSync(validPath, linkPath);
      enMessages.push(
        catchWakeMessage(() => loadWakeConfig(linkPath, 'en')),
        catchWakeMessage(() =>
          saveWakeConfig(
            linkPath,
            { version: 1, targets: { a: { macs: ['00:11:22:33:44:55'] } } },
            { locale: 'en' },
          ),
        ),
      );
    }

    for (const msg of enMessages) {
      expect(msg.length).toBeGreaterThan(0);
      expect(msg).not.toMatch(CJK_RE);
    }
  });
});

describe('@iyowei/wake 编排、中继与诊断 locale: en 零中文泄漏', () => {
  test('wakeTarget / diagnoseWake / relay / network 在 locale: en 输出原生英文告警、错误与中继原因', async () => {
    const dir = allocDir();
    const missingCfg = join(dir, 'absent.json');
    const badCfg = join(dir, 'broken.json');
    writeFileSync(badCfg, '{oops', 'utf8');

    const ctrl = new AbortController();
    ctrl.abort();
    expect(catchWakeMessage(() => throwIfAborted(ctrl.signal, 'en'))).toBe(
      'Operation cancelled',
    );

    const udpErr = await catchAsyncWakeMessage(() =>
      sendUdpMagicBurst({
        macs: ['00:11:22:33:44:55'],
        destinations: [],
        sourceAddresses: [],
        repeatPerDestination: 1,
        rounds: 1,
        roundIntervalMs: 0,
        locale: 'en',
      }),
    );
    expect(udpErr).not.toMatch(CJK_RE);

    const remoteArgs = buildRemoteWakeArgs({ targetName: 'nas', locale: 'en' });
    expect(remoteArgs).toContain('--lang');
    expect(remoteArgs).toContain('en');
    expect(
      catchWakeMessage(() => buildRemoteWakeArgs({ locale: 'en' })),
    ).not.toMatch(CJK_RE);
    expect(
      catchWakeMessage(() =>
        buildRemoteWakeArgs({
          targetName: 'nas',
          remoteWakeBin: '../bad',
          locale: 'en',
        }),
      ),
    ).not.toMatch(CJK_RE);

    for (const badStdout of ['not-json', '', '[]', '{"status":"timeout"}']) {
      const parsed = parseRelayWakeOutput(badStdout, 'en');
      expect(parsed.ok).toBe(false);
      expect(parsed.reason).toBeDefined();
      expect(parsed.reason!).not.toMatch(CJK_RE);
    }

    const absentErr = await catchAsyncWakeMessage(() =>
      wakeTarget({ configPath: missingCfg, locale: 'en' }),
    );
    expect(absentErr).not.toMatch(CJK_RE);

    const noFallbackErr = await catchAsyncWakeMessage(() =>
      wakeTarget(
        {
          macs: ['00:11:22:33:44:55'],
          relays: ['bastion-a'],
          noLocalFallback: true,
          wait: false,
          locale: 'en',
        },
        {
          relay: {
            dispatchViaRelay: async ({ locale }) => {
              expect(locale).toBe('en');
              return { ok: false };
            },
          },
        },
      ),
    );
    expect(noFallbackErr).toContain('failed');
    expect(noFallbackErr).not.toMatch(CJK_RE);

    const noLocalMacErr = await catchAsyncWakeMessage(() =>
      wakeTarget(
        {
          configPath: missingCfg,
          target: 'remote-only',
          relays: ['bastion-a'],
          wait: false,
          locale: 'en',
        },
        {
          relay: {
            dispatchViaRelay: async () => ({
              ok: false,
              reason: 'SSH jump host timed out',
            }),
          },
        },
      ),
    );
    expect(noLocalMacErr).not.toMatch(CJK_RE);

    let capturedRemoteArgs: readonly string[] = [];
    const fallbackReport = await wakeTarget(
      {
        macs: ['00:11:22:33:44:55'],
        host: '192.0.2.50',
        relays: ['bastion-a'],
        wait: false,
        locale: 'en',
      },
      {
        network: {
          listInterfaces: () => [],
          probeTcp: async () => ({ reachable: false, latencyMs: 1 }),
          sendUdpBurst: async ({ locale }) => {
            expect(locale).toBe('en');
            return {
              packetsSent: 1,
              destinations: ['192.0.2.50', '255.255.255.255'],
              sourceAddresses: [],
              warnings: ['default -> 255.255.255.255:9: EACCES'],
            };
          },
        },
        relay: {
          dispatchViaRelay: async ({ remoteArgs, locale }) => {
            capturedRemoteArgs = remoteArgs;
            expect(locale).toBe('en');
            return { ok: false, reason: 'SSH jump host timed out' };
          },
        },
      },
    );
    expect(capturedRemoteArgs).toContain('--lang');
    expect(fallbackReport.warnings.map((w) => w.code)).toEqual([
      'RELAY_FALLBACK',
      'LOCAL_SUBNET_MISMATCH',
      'UDP_SEND_PARTIAL',
    ]);
    for (const warning of fallbackReport.warnings) {
      expect(warning.message).not.toMatch(CJK_RE);
    }
    for (const attempt of fallbackReport.relayAttempts) {
      expect(attempt.reason ?? '').not.toMatch(CJK_RE);
    }

    const badDoctor = await diagnoseWake(
      { configPath: badCfg, locale: 'en' },
      { network: { listInterfaces: () => [] } },
    );
    expect(badDoctor.configError).toBeDefined();
    expect(badDoctor.configError!).not.toMatch(CJK_RE);

    const validCfg = join(dir, 'doctor-valid.json');
    saveWakeConfig(validCfg, {
      version: 1,
      targets: { nas: { macs: ['00:11:22:33:44:55'], relays: ['bastion-a'] } },
    });
    let probedLocale: string | undefined;
    const missingTargetDoctor = await diagnoseWake(
      { configPath: validCfg, target: 'ghost', locale: 'en' },
      {
        network: { listInterfaces: () => [] },
        relay: {
          probeRelay: async ({ relay, locale }) => {
            probedLocale = locale;
            return {
              relay,
              reachable: false,
              remoteWakeAvailable: false,
              reason: 'SSH jump host timed out',
            };
          },
        },
      },
    );
    expect(probedLocale).toBe('en');
    expect(missingTargetDoctor.configError).toBeDefined();
    expect(missingTargetDoctor.configError!).not.toMatch(CJK_RE);
    expect(missingTargetDoctor.relays[0]?.reason ?? '').not.toMatch(CJK_RE);
  });
});
