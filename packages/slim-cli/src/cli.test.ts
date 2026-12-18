import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import sharp from 'sharp';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const BIN = join(PKG_ROOT, 'bin', 'slim.mjs');

function makeEnv(home: string): Record<string, string | undefined> {
  return {
    ...process.env,
    HOME: home,
    USERPROFILE: home,
    APPDATA: join(home, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(home, 'AppData', 'Local'),
    XDG_CONFIG_HOME: join(home, '.config'),
    NO_COLOR: '1',
    TERM: 'dumb',
    LC_ALL: 'C',
    CI_SKIP_UPDATE_CHECK: '1',
  };
}

function runBin(args: readonly string[], home: string) {
  return spawnSync(process.execPath, [BIN, ...args], {
    cwd: PKG_ROOT,
    env: makeEnv(home),
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: 60_000,
  });
}

describe('@iyowei/slim-cli E2E', () => {
  test('缺路径参数返回非零与结构化 JSON 错误，--help / --version 符合契约', () => {
    const home = mkdtempSync(join(tmpdir(), 'slim-cli-test-'));
    try {
      const missing = runBin(['--json', '--lang', 'en'], home);
      expect(missing.status).toBe(1);
      const errPayload = JSON.parse(missing.stderr) as {
        ok: boolean;
        error: { code: string; message: string };
      };
      expect(errPayload.ok).toBe(false);
      expect(errPayload.error.code).toBe('INVALID_ARGUMENT');

      const ver = runBin(['--version', '--json'], home);
      expect(ver.status).toBe(0);
      const verPayload = JSON.parse(ver.stdout) as {
        ok: boolean;
        version: string;
      };
      expect(verPayload.ok).toBe(true);
      expect(verPayload.version.length).toBeGreaterThan(0);

      const helpEn = runBin(['--help', '--lang', 'en'], home);
      expect(helpEn.status).toBe(0);
      expect(helpEn.stderr).toBe('');
      expect(helpEn.stdout).toContain('--variants');
      expect(helpEn.stdout).toContain('--verify');
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  }, 60_000);

  test('端到端无损压缩 PNG + 生成三阶变体 + 像素逐比特核验并输出 JSON', async () => {
    const work = mkdtempSync(join(tmpdir(), 'slim-cli-e2e-'));
    try {
      const inputPng = join(work, 'badge.png');
      const outDir = join(work, 'out');
      const pngBuf = await sharp({
        create: {
          width: 96,
          height: 96,
          channels: 4,
          background: { r: 24, g: 119, b: 242, alpha: 0.85 },
        },
      })
        .png({ compressionLevel: 1 })
        .toBuffer();
      writeFileSync(inputPng, pngBuf);

      const res = runBin(
        [
          inputPng,
          '-o',
          outDir,
          '--variants',
          '--verify',
          '--json',
          '--lang',
          'en',
        ],
        work,
      );
      expect(res.stderr).toBe('');
      expect(res.status).toBe(0);
      const payload = JSON.parse(res.stdout) as {
        ok: boolean;
        mode: string;
        summary: {
          scanned: number;
          optimized: number;
          written: number;
          verified: boolean;
          savedBytes: number;
        };
      };
      expect(payload.ok).toBe(true);
      expect(payload.mode).toBe('lossless');
      expect(payload.summary.scanned).toBe(1);
      expect(payload.summary.optimized).toBe(1);
      expect(payload.summary.written).toBe(1);
      expect(payload.summary.verified).toBe(true);
      expect(payload.summary.savedBytes).toBeGreaterThan(0);
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  }, 60_000);

  test.skipIf(!existsSync(join(PKG_ROOT, 'dist', 'cli.js')))(
    'dist/cli.js 对原生图像库仅动态按需导入, 冷路径不静态加载',
    () => {
      const bundle = readFileSync(join(PKG_ROOT, 'dist', 'cli.js'), 'utf8');
      expect(bundle).toContain('import("sharp")');
      expect(bundle).toContain('import("@napi-rs/image")');
      expect(bundle).not.toMatch(/from\s*["']sharp["']/);
      expect(bundle).not.toMatch(/from\s*["']@napi-rs\/image["']/);
    },
  );
});
