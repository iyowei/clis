/**
 * `@iyowei/watermark-cli` 子进程 E2E: 经真实启动器 `bin/watermark.mjs` 在 Bun 与 Node.js 两种运行时下
 * 贴图落盘, 并核对像素、JSON 契约、退出码与跨运行时输出一致性。
 */
import { describe, expect, test } from 'bun:test';

import { spawn, spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import sharp from 'sharp';

const PKG_ROOT = resolve(import.meta.dir, '..');
const BIN_ENTRY = join(PKG_ROOT, 'bin', 'watermark.mjs');
const PKG_VERSION = (
  JSON.parse(readFileSync(join(PKG_ROOT, 'package.json'), 'utf8')) as {
    version: string;
  }
).version;

/** 解析真实 node 可执行文件绝对路径 (版本管理器 shim 在隔离 HOME 下不可用, 故预先解析) */
function resolveNode(): string | null {
  const res = spawnSync('node', ['-p', 'process.execPath'], {
    encoding: 'utf8',
    timeout: 20_000,
  });
  const path = res.status === 0 ? res.stdout.trim() : '';
  return path === '' ? null : path;
}

const NODE_PATH = resolveNode();
const HAS_NODE = NODE_PATH !== null;

interface Run {
  status: number | null;
  stdout: string;
  stderr: string;
}

function runWith(
  runtime: string,
  args: readonly string[],
  home: string,
  cwd: string,
): Run {
  const env: Record<string, string | undefined> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (k === 'CLIS_LANG' || k.endsWith('_LANG')) continue;
    env[k] = v;
  }
  const res = spawnSync(runtime, [BIN_ENTRY, ...args], {
    cwd,
    env: {
      ...env,
      HOME: home,
      USERPROFILE: home,
      APPDATA: join(home, 'AppData', 'Roaming'),
      XDG_CONFIG_HOME: join(home, '.config'),
      NO_COLOR: '1',
      TERM: 'dumb',
      LC_ALL: 'C',
      CI_SKIP_UPDATE_CHECK: '1',
    },
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 60_000,
  });
  return {
    status: res.status,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
  };
}

async function fixtures(dir: string): Promise<{ mark: string; paper: string }> {
  const mark = join(dir, 'mark.png');
  const paper = join(dir, 'paper.png');
  writeFileSync(
    mark,
    await sharp({
      create: { width: 20, height: 10, channels: 4, background: '#ff0000' },
    })
      .png()
      .toBuffer(),
  );
  writeFileSync(
    paper,
    await sharp({
      create: { width: 80, height: 40, channels: 3, background: '#ffffff' },
    })
      .png()
      .toBuffer(),
  );
  return { mark, paper };
}

async function pixel(file: string, x: number, y: number): Promise<number[]> {
  const { data, info } = await sharp(file)
    .ensureAlpha()
    .raw()
    .toBuffer({ resolveWithObject: true });
  const i = (y * info.width + x) * 4;
  return [data[i]!, data[i + 1]!, data[i + 2]!, data[i + 3]!];
}

const RUNTIMES: Array<[string, string]> = [['bun', process.execPath]];
if (NODE_PATH !== null) RUNTIMES.push(['node', NODE_PATH]);

describe('@iyowei/watermark-cli 子进程 E2E', () => {
  for (const [label, runtime] of RUNTIMES) {
    test(`[${label}] 版本 / 帮助对称 / 贴图落盘 / JSON / 错误退出码`, async () => {
      const dir = mkdtempSync(join(tmpdir(), 'wm-e2e-'));
      try {
        const { mark, paper } = await fixtures(dir);
        const ver = runWith(runtime, ['-V'], dir, dir);
        expect(ver.status).toBe(0);
        expect(ver.stdout.trim()).toBe(PKG_VERSION);

        const hLong = runWith(runtime, ['--help', '--lang', 'en'], dir, dir);
        const hShort = runWith(runtime, ['-h', '--lang', 'en'], dir, dir);
        expect(hLong.status).toBe(0);
        expect(hLong.stdout).toBe(hShort.stdout);
        expect(/[\u4e00-\u9fff]/.test(hLong.stdout)).toBe(false);

        const out = join(dir, 'out', 'r.png');
        const ok = runWith(
          runtime,
          [mark, paper, '-p', 'top-left', '-g', '5', '-o', out, '--lang', 'en'],
          dir,
          dir,
        );
        expect(ok.status).toBe(0);
        expect(ok.stdout).toContain('80×40 png');
        expect(await pixel(out, 5, 5)).toEqual([255, 0, 0, 255]);
        expect(await pixel(out, 4, 4)).toEqual([255, 255, 255, 255]);

        const js = runWith(
          runtime,
          [mark, paper, '-o', join(dir, 'j.webp'), '--json'],
          dir,
          dir,
        );
        expect(js.status).toBe(0);
        const body = JSON.parse(js.stdout) as {
          ok: boolean;
          format: string;
          placement: { x: number; y: number };
        };
        expect(body).toMatchObject({
          ok: true,
          format: 'webp',
          placement: { x: 52, y: 22 },
        });

        const rel = runWith(runtime, [mark, paper, '--lang', 'en'], dir, dir);
        expect(rel.status).toBe(0);
        expect(
          readFileSync(join(dir, 'output.png')).byteLength,
        ).toBeGreaterThan(0);

        const bad = runWith(
          runtime,
          [mark, join(dir, 'nope.png'), '--json', '--lang', 'en'],
          dir,
          dir,
        );
        expect(bad.status).toBe(1);
        expect(JSON.parse(bad.stderr)).toMatchObject({
          ok: false,
          error: { code: 'INPUT_NOT_FOUND' },
        });
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    }, 120_000);
  }

  test.skipIf(!HAS_NODE)(
    'Bun 与 Node 同参数输出像素一致',
    async () => {
      const dir = mkdtempSync(join(tmpdir(), 'wm-e2e-parity-'));
      try {
        const { mark, paper } = await fixtures(dir);
        const args = ['-s', '0.5', '-O', '0.6', '-p', 'center'];
        const a = join(dir, 'a.png');
        const b = join(dir, 'b.png');
        expect(
          runWith(process.execPath, [mark, paper, ...args, '-o', a], dir, dir)
            .status,
        ).toBe(0);
        expect(
          runWith(NODE_PATH!, [mark, paper, ...args, '-o', b], dir, dir).status,
        ).toBe(0);
        const rawA = await sharp(a).raw().toBuffer();
        const rawB = await sharp(b).raw().toBuffer();
        expect(Buffer.compare(rawA, rawB)).toBe(0);
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    },
    120_000,
  );

  test.skipIf(process.platform === 'win32')(
    '处理中收到 SIGTERM / SIGINT 不残留临时文件',
    async () => {
      const dir = mkdtempSync(join(tmpdir(), 'wm-e2e-sig-'));
      try {
        const mark = join(dir, 'mark.png');
        const paper = join(dir, 'paper.png');
        writeFileSync(
          mark,
          await sharp({
            create: { width: 8, height: 8, channels: 3, background: '#f00' },
          })
            .png()
            .toBuffer(),
        );
        writeFileSync(
          paper,
          await sharp({
            create: {
              width: 6000,
              height: 6000,
              channels: 3,
              background: '#00f',
            },
          })
            .png({ compressionLevel: 0 })
            .toBuffer(),
        );
        const outDir = join(dir, 'out');
        for (const [signal, delay] of [
          ['SIGTERM', 40],
          ['SIGINT', 70],
          ['SIGTERM', 100],
          ['SIGINT', 130],
        ] as const) {
          const child = spawn(
            process.execPath,
            [BIN_ENTRY, mark, paper, '-o', join(outDir, 'big.bmp')],
            { stdio: 'ignore' },
          );
          // 退出监听必须先于等待挂上: 子进程可能在发信号前就已正常结束
          const exited = new Promise((r) => child.once('exit', r));
          await new Promise((r) => setTimeout(r, delay));
          child.kill(signal);
          await exited;
          const left = existsSync(outDir)
            ? readdirSync(outDir).filter((f) => f.endsWith('.wm.tmp'))
            : [];
          expect(left).toEqual([]);
          rmSync(outDir, { recursive: true, force: true });
        }
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    },
    120_000,
  );
});
