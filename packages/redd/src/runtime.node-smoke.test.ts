import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');

describe('Node.js dual-runtime smoke', () => {
  test('built dist/index.js runs computeSizing and generateBundle under Node.js', () => {
    const workDir = mkdtempSync(join(tmpdir(), 'redd-node-smoke-'));
    try {
      const distUrl = pathToFileURL(join(PKG_ROOT, 'dist/index.js')).href;
      const script = `
          import { computeSizing, generateBundle } from ${JSON.stringify(distUrl)};
          const sizing = computeSizing({ cpuCores: 2, memoryGb: 4, diskGb: 40, workload: 'balanced' }, { persistence: 'aof', locale: 'en' });
          const res = generateBundle({
            workDir: ${JSON.stringify(workDir)},
            globalStateDir: ${JSON.stringify(join(workDir, '.xdg-state'))},
            manifest: {
              mode: 'single',
              name: 'node-smoke',
              hardware: { cpuCores: 2, memoryGb: 4, diskGb: 40, workload: 'balanced' },
              persistence: 'aof',
              apps: [{ name: 'app', user: 'appuser' }],
              nodes: [{ os: 'linux', backupDir: '/var/backups/redd' }]
            },
            locale: 'en'
          });
          console.log(JSON.stringify({ maxmemoryMb: sizing.maxmemoryMb, bundleCount: res.bundleDirs.length }));
        `;
      const res = spawnSync('node', ['--input-type=module', '-e', script], {
        cwd: PKG_ROOT,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });
      expect(res.status).toBe(0);
      const parsed = JSON.parse(res.stdout.trim()) as {
        maxmemoryMb: number;
        bundleCount: number;
      };
      expect(parsed.maxmemoryMb).toBe(2867);
      expect(parsed.bundleCount).toBe(1);
    } finally {
      rmSync(workDir, { recursive: true, force: true });
    }
  }, 30_000);
});
