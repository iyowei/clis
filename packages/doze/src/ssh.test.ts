import { describe, expect, test } from 'bun:test';

import { createServer } from 'node:net';

import { probeTcpPort } from './network.ts';
import { resolveAbsoluteBinary, resolveWindowsSystemRoot } from './ssh.ts';

describe('@iyowei/doze SSH 路径解析与底层 TCP 探测', () => {
  test('resolveAbsoluteBinary 仅接受绝对路径并跳过相对 PATH (防 Windows cwd 劫持)', () => {
    const existing = new Set([
      '/custom/bin/ssh',
      'C:\\Windows\\System32\\OpenSSH\\ssh.exe',
      'D:\\Tools\\ssh.exe',
    ]);
    expect(
      resolveAbsoluteBinary('ssh', ['/usr/bin/ssh'], 'linux', {
        pathEnv: '.:./bin:/custom/bin',
        exists: (p) => existing.has(p),
      }),
    ).toBe('/custom/bin/ssh');

    expect(
      resolveAbsoluteBinary('ssh', ['/usr/bin/ssh'], 'linux', {
        pathEnv: '.:relative/dir',
        exists: () => true,
        preferStandardFirst: false,
      }),
    ).toBe('/usr/bin/ssh');

    expect(
      resolveAbsoluteBinary(
        'ssh',
        ['C:\\Windows\\System32\\OpenSSH\\ssh.exe'],
        'win32',
        {
          pathEnv: '.;D:\\Tools',
          exists: (p) => existing.has(p),
          preferStandardFirst: true,
        },
      ),
    ).toBe('C:\\Windows\\System32\\OpenSSH\\ssh.exe');

    expect(
      resolveAbsoluteBinary('ssh', [], 'win32', {
        pathEnv: 'D:\\OnlyCmd',
        exists: (p) => p.endsWith('.cmd'),
      }),
    ).toBeNull();
  });

  test('resolveWindowsSystemRoot 校验盘符绝对路径并在缺失时回退 C:\\Windows', () => {
    expect(resolveWindowsSystemRoot({ SystemRoot: 'D:\\Win' })).toBe('D:\\Win');
    expect(resolveWindowsSystemRoot({ WINDIR: 'E:\\Windows' })).toBe(
      'E:\\Windows',
    );
    expect(resolveWindowsSystemRoot({ SystemRoot: 'relative\\path' })).toBe(
      'C:\\Windows',
    );
    expect(resolveWindowsSystemRoot({})).toBe('C:\\Windows');
  });

  test('probeTcpPort 准确识别本地监听端口可达、关闭端口不可达与 AbortSignal', async () => {
    const server = createServer();
    await new Promise<void>((resolve) =>
      server.listen(0, '127.0.0.1', () => resolve()),
    );
    const addr = server.address();
    if (addr === null || typeof addr === 'string') {
      server.close();
      throw new Error('Failed to bind ephemeral TCP port');
    }
    const { port } = addr;
    try {
      const ok = await probeTcpPort('127.0.0.1', port, 2_000);
      expect(ok.reachable).toBe(true);
      expect(ok.latencyMs).toBeGreaterThanOrEqual(0);

      const ac = new AbortController();
      ac.abort();
      const aborted = await probeTcpPort('127.0.0.1', port, 2_000, ac.signal);
      expect(aborted.reachable).toBe(false);
      expect(aborted.reason).toBe('aborted');
    } finally {
      await new Promise<void>((resolve) => server.close(() => resolve()));
    }

    const closed = await probeTcpPort('127.0.0.1', port, 1_500);
    expect(closed.reachable).toBe(false);
  });
});
