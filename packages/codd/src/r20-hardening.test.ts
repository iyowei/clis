/**
 * R20 安全与异常状态机加固回归 (`R20-B06`):
 * - Podman 模板 `lib.ts` `withTempToolConfig` 在 `SIGTERM` 中断时同步清理含明文凭据的临时目录并按 143 退出;
 * - Podman 模板 `drill.ts` 注册 `SIGINT`/`SIGTERM` 清理沙箱 `mongod` 与目录, `stopSandboxMongod` 捕获 `SIGTERM` 异常且 `SIGKILL` 后短等 `exit`。
 */
import { describe, expect, test } from 'bun:test';

import { spawn } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

const TEMPLATE_DIR = join(import.meta.dir, '..', 'template', 'podman');

describe('R20 codd Podman 模板信号清理与沙箱停止加固', () => {
  test('R20-B06: drill.ts 与 lib.ts 具备可解绑 SIGINT/SIGTERM 清理与 SIGKILL 后退出等待', () => {
    const libSrc = readFileSync(join(TEMPLATE_DIR, 'lib.ts'), 'utf8');
    const drillSrc = readFileSync(join(TEMPLATE_DIR, 'drill.ts'), 'utf8');

    expect(libSrc).toContain('terminateActiveChildren');
    expect(libSrc).toContain("process.once('SIGINT'");
    expect(libSrc).toContain("process.once('SIGTERM'");
    expect(libSrc).toContain("process.off('SIGINT'");
    expect(libSrc).toContain("process.off('SIGTERM'");
    expect(libSrc).toContain('rmSync(dir, { recursive: true, force: true })');

    expect(drillSrc).toContain('cleanupSandboxOnSignal');
    expect(drillSrc).toContain("process.once('SIGINT'");
    expect(drillSrc).toContain("process.once('SIGTERM'");
    expect(drillSrc).toContain("process.off('SIGINT'");
    expect(drillSrc).toContain("process.off('SIGTERM'");
    expect(drillSrc).toContain('killTimer = setTimeout(done, 1000)');
    expect(drillSrc).toContain("try {\n      if (!proc.kill('SIGTERM'))");
  });

  test('R20-B06 (动态实证): withTempToolConfig 收到 SIGTERM 时立即同步删除凭据目录并以 143 退出', async () => {
    if (process.platform === 'win32') return;
    const libPath = join(TEMPLATE_DIR, 'lib.ts');
    const script = [
      `import { withTempToolConfig } from ${JSON.stringify(libPath)};`,
      'await withTempToolConfig("codd-r20-sigterm", "uri: mongodb://root:secret@mongo:27117/?authSource=admin\\n", async (confFile) => {',
      '  process.stdout.write(confFile + "\\n");',
      '  await new Promise((r) => setTimeout(r, 15_000));',
      '});',
    ].join('\n');

    const child = spawn(process.execPath, ['-e', script], {
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    let confFile = '';
    const ready = new Promise<string>((resolve, reject) => {
      const timer = setTimeout(() => {
        child.kill('SIGKILL');
        reject(new Error('timeout waiting for confFile'));
      }, 10_000);
      child.stdout?.setEncoding('utf8');
      child.stdout?.on('data', (chunk: string) => {
        confFile += chunk;
        const idx = confFile.indexOf('\n');
        if (idx !== -1) {
          clearTimeout(timer);
          resolve(confFile.slice(0, idx).trim());
        }
      });
      child.once('error', (err) => {
        clearTimeout(timer);
        reject(err);
      });
    });

    const createdConf = await ready;
    const createdDir = dirname(createdConf);
    expect(existsSync(createdConf)).toBe(true);

    const exitCode = await new Promise<number | null>((resolve, reject) => {
      const timer = setTimeout(() => {
        child.kill('SIGKILL');
        reject(new Error('timeout waiting for SIGTERM exit'));
      }, 10_000);
      child.once('exit', (code) => {
        clearTimeout(timer);
        resolve(code);
      });
      child.kill('SIGTERM');
    });

    expect(exitCode).toBe(143);
    expect(existsSync(createdConf)).toBe(false);
    expect(existsSync(createdDir)).toBe(false);
  }, 30_000);
});
