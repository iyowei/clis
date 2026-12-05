import { describe, expect, test } from 'bun:test';

import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const PKG_ROOT = resolve(import.meta.dir, '..');
const LIB_TS = join(PKG_ROOT, 'template', 'podman', 'lib.ts');
const BACKUP_TS = join(PKG_ROOT, 'template', 'podman', 'backup.ts');
const DRILL_TS = join(PKG_ROOT, 'template', 'podman', 'drill.ts');
const IS_WIN = process.platform === 'win32';

describe('R21 codd Podman 信号 LIFO 清理栈与竞态防线', () => {
  test('R21-B08: backup.ts 与 drill.ts 接入 registerSignalCleanup 统一清理栈', () => {
    const backupSrc = readFileSync(BACKUP_TS, 'utf8');
    const drillSrc = readFileSync(DRILL_TS, 'utf8');
    expect(backupSrc).toContain('registerSignalCleanup');
    expect(backupSrc).toContain('rmSync(partial, { force: true })');
    expect(drillSrc).toContain('registerSignalCleanup');
    expect(drillSrc).toContain("sandboxProc!.once('exit'");
  });

  test.skipIf(IS_WIN)(
    'R21-B08: 嵌套 withTempToolConfig 与 .partial 钩子收到 SIGTERM 时按 LIFO 全部清理零残留',
    async () => {
      const workDir = mkdtempSync(join(tmpdir(), 'codd-r21-sig-'));
      const partialPath = join(workDir, 'mongo-app.archive.gz.partial');
      const libUrl = pathToFileURL(LIB_TS).href;

      const script = `
        import { writeFileSync, rmSync } from 'node:fs';
        import { dirname } from 'node:path';
        import { registerSignalCleanup, withTempToolConfig } from ${JSON.stringify(libUrl)};

        await withTempToolConfig('r21-outer', 'uri: outer\\n', async (outerFile) => {
          await withTempToolConfig('r21-inner', 'uri: inner\\n', async (innerFile) => {
            const partial = ${JSON.stringify(partialPath)};
            writeFileSync(partial, 'partial-bytes', 'utf8');
            const unreg = registerSignalCleanup(() => {
              rmSync(partial, { force: true });
            });
            try {
              console.log(JSON.stringify({
                outerDir: dirname(outerFile),
                innerDir: dirname(innerFile),
                partial,
              }));
              await new Promise((r) => setTimeout(r, 15000));
            } finally {
              unreg();
            }
          });
        });
      `;

      const state: {
        info: { outerDir: string; innerDir: string; partial: string } | null;
      } = { info: null };
      try {
        const exitCode = await new Promise<number | null>(
          (resolveExit, rej) => {
            const child = spawn(process.execPath, ['-e', script], {
              cwd: workDir,
              stdio: ['ignore', 'pipe', 'pipe'],
            });
            let buf = '';
            let killed = false;
            child.stdout?.on('data', (chunk: Buffer) => {
              buf += chunk.toString('utf8');
              const nl = buf.indexOf('\n');
              if (!killed && nl !== -1) {
                state.info = JSON.parse(buf.slice(0, nl)) as {
                  outerDir: string;
                  innerDir: string;
                  partial: string;
                };
                killed = true;
                child.kill('SIGTERM');
              }
            });
            child.once('error', rej);
            child.once('close', (code) => resolveExit(code));
          },
        );

        expect(exitCode).toBe(143);
        expect(state.info).not.toBeNull();
        expect(existsSync(state.info!.partial)).toBe(false);
        expect(existsSync(state.info!.innerDir)).toBe(false);
        expect(existsSync(state.info!.outerDir)).toBe(false);
      } finally {
        if (state.info !== null) {
          if (dirname(state.info.innerDir) === tmpdir()) {
            rmSync(state.info.innerDir, { recursive: true, force: true });
          }
          if (dirname(state.info.outerDir) === tmpdir()) {
            rmSync(state.info.outerDir, { recursive: true, force: true });
          }
        }
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    20_000,
  );
});
