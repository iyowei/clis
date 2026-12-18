/**
 * rim P1/P2 安全回归: 符号链接写穿拒绝、桥接请求体上限、静态服务软链逃逸拦截。
 */
import { describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Readable } from 'node:stream';

import { MAX_BRIDGE_BODY_BYTES, readIncomingBody } from './http-body.ts';
import { writeTextFile } from './safe-fs.ts';
import { createStaticSiteServer } from './static-server.ts';

describe('rim P1/P2 安全回归', () => {
  test('writeTextFile 拒绝符号链接目标与祖先符号链接写穿', async () => {
    if (process.platform === 'win32') return;
    const dir = mkdtempSync(join(tmpdir(), 'rim-safe-fs-'));
    try {
      const victim = join(dir, 'victim.txt');
      writeFileSync(victim, 'ORIGINAL', 'utf8');
      const link = join(dir, 'target.txt');
      symlinkSync(victim, link);
      await expect(writeTextFile(link, 'PWNED')).rejects.toThrow();
      expect(readFileSync(victim, 'utf8')).toBe('ORIGINAL');

      const realDir = join(dir, 'real');
      mkdirSync(realDir);
      const dirLink = join(dir, 'dir-link');
      symlinkSync(realDir, dirLink);
      await expect(
        writeTextFile(join(dirLink, 'report.html'), '<p>x</p>'),
      ).rejects.toThrow();

      const fresh = join(dir, 'fresh.txt');
      await writeTextFile(fresh, 'hello');
      await writeTextFile(fresh, 'world');
      expect(readFileSync(fresh, 'utf8')).toBe('world');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('readIncomingBody 超 64 MiB 声明直接 413 拒绝且正常小请求通过', async () => {
    const tooBig = Object.assign(Readable.from([Buffer.from('x')]), {
      method: 'POST',
      headers: { 'content-length': String(MAX_BRIDGE_BODY_BYTES + 1) },
    });
    await expect(
      readIncomingBody(
        tooBig as unknown as Parameters<typeof readIncomingBody>[0],
      ),
    ).rejects.toMatchObject({ statusCode: 413 });

    const okReq = Object.assign(Readable.from([Buffer.from('hello')]), {
      method: 'POST',
      headers: {},
    });
    const body = await readIncomingBody(
      okReq as unknown as Parameters<typeof readIncomingBody>[0],
    );
    expect(Buffer.from(body ?? []).toString('utf8')).toBe('hello');
  });

  test('静态服务拒绝根内指向外部的符号链接逃逸', async () => {
    if (process.platform === 'win32') return;
    const dir = mkdtempSync(join(tmpdir(), 'rim-static-sym-'));
    try {
      const root = join(dir, 'site');
      mkdirSync(root, { recursive: true });
      writeFileSync(join(root, 'index.html'), '<h1>ok</h1>', 'utf8');
      const secret = join(dir, 'secret.txt');
      writeFileSync(secret, 'TOP-SECRET', 'utf8');
      symlinkSync(secret, join(root, 'leak.txt'));
      const srv = await createStaticSiteServer({ dir: root });
      try {
        const leakRes = await fetch(`${srv.origin}/leak.txt`);
        expect(leakRes.status).toBe(404);
        const okRes = await fetch(`${srv.origin}/`);
        expect(okRes.status).toBe(200);
        expect(await okRes.text()).toContain('ok');
      } finally {
        await srv.stop();
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
