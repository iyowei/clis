/**
 * 本地守护 Unix Domain Socket IPC 反向对抗与 fail-closed 安全边界测试 (原生 C 服务端 + 真实 fan-helper ipc-client):
 * - 客户端拒绝符号链接套接字/父目录、普通文件冒充套接字、以及生产模式下非 root 伪造套接字 (且绝不静默降级到 sudo);
 * - 服务端拦截 17 类注入/越界/伪造协议/超大载荷攻击, 零 SMC 写污染且守护存活 (另 11 类 `boostTempC`/`boostFullTempC` 载荷攻击见 `ipc-boost.test.ts`);
 * - 损坏或符号链接 state.json 前置拦截、未授权对端拒连 (含 64 KiB EPIPE 早关)、启动 bind 拒绝篡改普通文件与符号链接。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, symlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { createFanController } from './controller.ts';
import { isFanError } from './errors.ts';
import {
  DUAL_IPC_FANS,
  createIpcTestSandbox,
  resolveNativeTestHarness,
} from './ipc.fixtures.ts';
import { createMacOsDaemonIpc } from './ipc.ts';
import { resolveNativeHelperPath } from './native-helper.ts';

const NATIVE_HARNESS = resolveNativeTestHarness();
const NATIVE_HELPER = resolveNativeHelperPath();
const sandbox = createIpcTestSandbox(NATIVE_HARNESS);

afterEach(() => {
  sandbox.cleanup();
}, 30_000);

describe('本地守护 IPC 客户端 fail-closed 信任边界对抗', () => {
  test.skipIf(NATIVE_HARNESS === null)(
    '拒绝非 root 伪造套接字、符号链接套接字/父目录与普通文件冒充, 且绝不静默回退 sudo',
    () => {
      const dir = sandbox.makeShortTempDir();
      const realSock = join(dir, 'real.sock');
      const statePath = join(dir, 'state.json');
      sandbox.startFakeIpcDaemon({ dir, socketPath: realSock, statePath });

      const isNonRoot =
        typeof process.geteuid === 'function' && process.geteuid() !== 0;
      if (isNonRoot) {
        const prodClient = createMacOsDaemonIpc({
          env: { FAN_SOCKET_PATH: realSock },
          platform: 'darwin',
          helperBin: NATIVE_HELPER,
        });
        expect(prodClient.ping()).toBe(false);
        try {
          prodClient.mutate({
            requests: [{ kind: 'auto', fanIndex: 0 }],
            persist: false,
          });
          throw new Error('Expected PERMISSION_DENIED for non-root socket');
        } catch (err) {
          expect(isFanError(err)).toBe(true);
          if (isFanError(err)) {
            expect(err.code).toBe('PERMISSION_DENIED');
            expect(err.details?.reason).toBe('ipc_untrusted');
          }
        }
      }

      const linkSock = join(dir, 'link.sock');
      symlinkSync(realSock, linkSock);
      let fallbackTouched = false;
      const untrustedClient = createMacOsDaemonIpc({
        socketPath: linkSock,
        platform: 'darwin',
        helperBin: NATIVE_HELPER,
        requireRootSocket: false,
      });
      const fan = createFanController({
        transport: {
          readFans: () => DUAL_IPC_FANS.map((f) => ({ ...f })),
          applyWrites() {
            fallbackTouched = true;
            return DUAL_IPC_FANS.map((f) => ({ ...f }));
          },
          isMacsFanControlRunning: () => false,
        },
        daemonIpc: untrustedClient,
        ensureDaemon: false,
        platform: 'darwin',
      });
      try {
        fan.auto({ persist: false });
        throw new Error('Expected PERMISSION_DENIED on symlink socket');
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('PERMISSION_DENIED');
          expect(err.details?.reason).toBe('ipc_untrusted');
        }
      }
      expect(fallbackTouched).toBe(false);

      const linkDir = join(dir, 'dir-link');
      symlinkSync(dir, linkDir);
      const regularFile = join(dir, 'not-a-socket.sock');
      writeFileSync(regularFile, 'evil', 'utf8');
      for (const badPath of [join(linkDir, 'real.sock'), regularFile]) {
        const client = createMacOsDaemonIpc({
          socketPath: badPath,
          platform: 'darwin',
          helperBin: NATIVE_HELPER,
          requireRootSocket: false,
        });
        try {
          client.mutate({
            requests: [{ kind: 'auto', fanIndex: 0 }],
            persist: false,
          });
          throw new Error(`Expected ipc_untrusted for ${badPath}`);
        } catch (err) {
          expect(isFanError(err)).toBe(true);
          if (isFanError(err)) {
            expect(err.code).toBe('PERMISSION_DENIED');
            expect(err.details?.reason).toBe('ipc_untrusted');
          }
        }
      }
    },
    30_000,
  );
});

describe('本地守护 IPC 服务端白名单、状态与对端认证对抗', () => {
  test.skipIf(NATIVE_HARNESS === null)(
    '拒绝 17 类注入/越界/伪造/超大载荷攻击, 零 SMC 写污染且守护持续存活',
    () => {
      const dir = sandbox.makeShortTempDir();
      const socketPath = join(dir, 'fan.sock');
      const statePath = join(dir, 'state.json');
      const daemon = sandbox.startFakeIpcDaemon({ dir, socketPath, statePath });

      const attacks: Array<{ name: string; raw: string; expectCode?: string }> =
        [
          {
            name: '未知 op (exec)',
            raw: `${JSON.stringify({ v: 1, op: 'exec', cmd: 'id' })}\n`,
          },
          {
            name: '布尔协议版本 v=true',
            raw: `${JSON.stringify({ v: true, op: 'ping' })}\n`,
          },
          {
            name: '顶层注入 statePath',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'auto', fanIndex: 0 }],
              persist: false,
              statePath: '/etc/passwd',
            })}\n`,
          },
          {
            name: '请求项注入原始 SMC 键名',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [
                { kind: 'manual', fanIndex: 0, targetRpm: 3000, key: 'BCLM' },
              ],
              persist: false,
            })}\n`,
          },
          {
            name: '越界风扇号 99',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'auto', fanIndex: 99 }],
              persist: false,
            })}\n`,
            expectCode: 'INVALID_FAN_INDEX',
          },
          {
            name: '布尔风扇号 fanIndex=true',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'auto', fanIndex: true }],
              persist: false,
            })}\n`,
            expectCode: 'INVALID_FAN_INDEX',
          },
          {
            name: '重复风扇号 [0, 0]',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [
                { kind: 'auto', fanIndex: 0 },
                { kind: 'auto', fanIndex: 0 },
              ],
              persist: false,
            })}\n`,
          },
          {
            name: '超低越界 RPM (100 < 1350)',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 100 }],
              persist: false,
            })}\n`,
            expectCode: 'INVALID_SPEED',
          },
          {
            name: '超高越界 RPM (99999 > 6250)',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 99999 }],
              persist: false,
            })}\n`,
            expectCode: 'INVALID_SPEED',
          },
          {
            name: 'requests 与 updates 模式不一致',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'auto', fanIndex: 0 }],
              persist: true,
              updates: { '0': { mode: 'manual', kind: 'percent', value: 50 } },
            })}\n`,
          },
          {
            name: 'persist=false 夹带 updates',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'auto', fanIndex: 0 }],
              persist: false,
              updates: { '0': { mode: 'auto' } },
            })}\n`,
          },
          {
            name: 'updates 键含前导空格 (" 0")',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'auto', fanIndex: 0 }],
              persist: true,
              updates: { ' 0': { mode: 'auto' } },
            })}\n`,
          },
          {
            name: 'updates 键含前导零 ("00")',
            raw: `${JSON.stringify({
              v: 1,
              op: 'mutate',
              requests: [{ kind: 'auto', fanIndex: 0 }],
              persist: true,
              updates: { '00': { mode: 'auto' } },
            })}\n`,
          },
          {
            name: 'JSON 字符串注入 \\u0000',
            raw: '{"v":1,"op":"ping\\u0000extra"}\n',
          },
          { name: '非法 JSON 截断帧', raw: '{not-valid-json\n' },
          { name: '空帧', raw: '__EMPTY__' },
          {
            name: '超大载荷 (> 16 KiB) 反 DoS',
            raw: `${'A'.repeat(65_536)}\n`,
          },
        ];

      for (const atk of attacks) {
        const resp = sandbox.sendRawSocketPayload(socketPath, atk.raw);
        expect(resp.ok, `Attack "${atk.name}" must fail`).toBe(false);
        if (atk.expectCode !== undefined) {
          expect(resp.code, `Attack "${atk.name}" error code`).toBe(
            atk.expectCode,
          );
        }
      }
      expect(daemon.readTrace().writes).toBe(0);

      const client = createMacOsDaemonIpc({
        socketPath,
        platform: 'darwin',
        helperBin: NATIVE_HELPER,
        requireRootSocket: false,
      });
      expect(client.ping()).toBe(true);
    },
    30_000,
  );
});

describe('本地守护 IPC 状态防护、对端认证与套接字绑定守卫', () => {
  test.skipIf(NATIVE_HARNESS === null)(
    '损坏或软链 state.json 前置拒写、未授权对端拦截、bind 拒绝破坏普通文件与符号链接',
    () => {
      const dir = sandbox.makeShortTempDir();
      const socketPath = join(dir, 'fan.sock');
      const statePath = join(dir, 'state.json');
      const daemon = sandbox.startFakeIpcDaemon({ dir, socketPath, statePath });
      writeFileSync(statePath, '{corrupted json', 'utf8');
      const payload = `${JSON.stringify({
        v: 1,
        op: 'mutate',
        requests: [{ kind: 'manual', fanIndex: 0, targetRpm: 3000 }],
        persist: true,
        updates: { '0': { mode: 'manual', kind: 'rpm', value: 3000 } },
      })}\n`;
      const corruptResp = sandbox.sendRawSocketPayload(socketPath, payload);
      expect(corruptResp.ok).toBe(false);
      expect(corruptResp.code).toBe('STATE_CORRUPT');
      expect(daemon.readTrace().writes).toBe(0);

      const symDir = sandbox.makeShortTempDir();
      const decoyPath = join(symDir, 'decoy.txt');
      const symStatePath = join(symDir, 'state.json');
      writeFileSync(decoyPath, 'DO_NOT_OVERWRITE', 'utf8');
      symlinkSync(decoyPath, symStatePath);
      const symSock = join(symDir, 'fan.sock');
      const symDaemon = sandbox.startFakeIpcDaemon({
        dir: symDir,
        socketPath: symSock,
        statePath: symStatePath,
      });
      const symResp = sandbox.sendRawSocketPayload(symSock, payload);
      expect(symResp.ok).toBe(false);
      expect(symResp.code).toBe('STATE_CORRUPT');
      expect(symDaemon.readTrace().writes).toBe(0);
      expect(readFileSync(decoyPath, 'utf8')).toBe('DO_NOT_OVERWRITE');

      const unauthDir = sandbox.makeShortTempDir();
      const unauthSock = join(unauthDir, 'fan.sock');
      const unauthDaemon = sandbox.startFakeIpcDaemon({
        dir: unauthDir,
        socketPath: unauthSock,
        statePath: join(unauthDir, 'state.json'),
        rejectPeer: true,
      });
      const unauthClient = createMacOsDaemonIpc({
        socketPath: unauthSock,
        platform: 'darwin',
        helperBin: NATIVE_HELPER,
        requireRootSocket: false,
      });
      try {
        unauthClient.mutate({
          requests: [{ kind: 'auto', fanIndex: 0 }],
          persist: false,
        });
        throw new Error('Expected PERMISSION_DENIED from unauthorized peer');
      } catch (err) {
        expect(isFanError(err)).toBe(true);
        if (isFanError(err)) {
          expect(err.code).toBe('PERMISSION_DENIED');
          expect(err.details?.reason).toBe('ipc_unauthorized');
        }
      }
      expect(unauthDaemon.readTrace().writes).toBe(0);

      // 服务端早关导致 client send 遇 EPIPE 时仍完整读取 PERMISSION_DENIED 回执
      const epipeProbe = spawnSync(
        NATIVE_HELPER,
        ['ipc-client', unauthSock, 'X'.repeat(65_536), '2000', '0'],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(epipeProbe.status).toBe(0);
      const epipeParsed = JSON.parse(epipeProbe.stdout.trim()) as Record<
        string,
        unknown
      >;
      expect(epipeParsed.ok).toBe(false);
      expect(epipeParsed.code).toBe('PERMISSION_DENIED');
      expect(epipeParsed.reason).toBe('ipc_unauthorized');

      const bindDir = sandbox.makeShortTempDir();
      const guardFile = join(bindDir, 'precious.sock');
      writeFileSync(guardFile, 'KEEP_ME', 'utf8');
      const guardLink = join(bindDir, 'link.sock');
      symlinkSync(guardFile, guardLink);
      const res = spawnSync(
        NATIVE_HARNESS!,
        ['bind-guard', guardFile, guardLink],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(res.status, res.stderr).toBe(0);
      expect(res.stdout.trim()).toBe('GUARD_OK');
      expect(existsSync(guardFile)).toBe(true);
      expect(readFileSync(guardFile, 'utf8')).toBe('KEEP_ME');

      const dirTarget = join(bindDir, 'real-target');
      const dirMidLink = join(bindDir, 'mid-link');
      symlinkSync(dirTarget, dirMidLink);
      const dirLeafLink = join(bindDir, 'leaf-link');
      symlinkSync(dirTarget, dirLeafLink);
      const dirRes = spawnSync(
        NATIVE_HARNESS!,
        [
          'dir-guard',
          join(dirMidLink, 'nested', 'child'),
          dirLeafLink,
          join(bindDir, 'safe-ok', 'nested'),
        ],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(dirRes.status, dirRes.stderr).toBe(0);
      expect(dirRes.stdout.trim()).toBe('DIR_GUARD_OK');
      expect(existsSync(join(dirTarget, 'nested'))).toBe(false);
      expect(existsSync(join(bindDir, 'safe-ok', 'nested'))).toBe(true);

      const hardenDir = sandbox.makeShortTempDir();
      const hardenRes = spawnSync(
        NATIVE_HARNESS!,
        ['hardening-guards', hardenDir],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 20_000,
        },
      );
      expect(hardenRes.status, hardenRes.stderr).toBe(0);
      expect(hardenRes.stdout).toContain('已回滚硬件风扇状态');
      expect(hardenRes.stdout).toContain('HARDENING_OK');
    },
    30_000,
  );
});
