/**
 * R22 `@iyowei/codd` Podman 信号清理栈 `finally`/`main()` 抢跑竞态回归 (`R22-B01`):
 * - `main()` 内运行 `withTempToolConfig` + `run()` 派生子进程，收 `SIGTERM` 须退 `143` 且 0 残留 `tool.yml`；
 * - `.partial` 钩子 + `run()` 收 `SIGTERM` 须退 `143` 且 0 残留 `.partial`；
 * - `drill` 异步沙箱停机钩子 + 沙箱子进程 + `run()` 收 `SIGTERM` 须退 `143`、沙箱进程彻底终止且沙箱目录清理干净；
 * - 异步 150ms LIFO 钩子 + `run()` 在 `main()` 内收 `SIGTERM` 须等待异步清理完整落盘并以 `143` 退出，绝不被 `main().catch()` 抢跑 `exit(1)` 腰斩。
 */
import { describe, expect, test } from 'bun:test';

import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const PKG_ROOT = resolve(import.meta.dir, '..');
const LIB_TS = join(PKG_ROOT, 'template', 'podman', 'lib.ts');
const IS_WIN = process.platform === 'win32';

interface ProbeResult<T> {
  exitCode: number | null;
  stderr: string;
  info: T | null;
}

async function runSigtermProbe<T>(
  workDir: string,
  script: string,
): Promise<ProbeResult<T>> {
  return await new Promise<ProbeResult<T>>((resolveExit, rej) => {
    const child = spawn(process.execPath, ['-e', script], {
      cwd: workDir,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    let stdoutBuf = '';
    let stderrBuf = '';
    let info: T | null = null;
    let signaled = false;
    child.stderr?.on('data', (chunk: Buffer) => {
      stderrBuf += chunk.toString('utf8');
    });
    child.stdout?.on('data', (chunk: Buffer) => {
      stdoutBuf += chunk.toString('utf8');
      const nl = stdoutBuf.indexOf('\n');
      if (!signaled && nl !== -1) {
        info = JSON.parse(stdoutBuf.slice(0, nl)) as T;
        signaled = true;
        child.kill('SIGTERM');
      }
    });
    child.once('error', rej);
    child.once('close', (code) =>
      resolveExit({ exitCode: code, stderr: stderrBuf, info }),
    );
  });
}

function isPidAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

describe('R22 codd Podman 信号清理栈防 finally/main 抢跑竞态 (R22-B01)', () => {
  test.skipIf(IS_WIN)(
    'R22-B01: main() + withTempToolConfig + run() 收 SIGTERM 必清 tool.yml 且以 143 退出',
    async () => {
      const workDir = mkdtempSync(join(tmpdir(), 'codd-r22-tool-'));
      const libUrl = pathToFileURL(LIB_TS).href;
      const script = `
        import { dirname } from 'node:path';
        import { main, run, withTempToolConfig } from ${JSON.stringify(libUrl)};

        main(async () => {
          await withTempToolConfig('r22-restore', 'uri: mongodb://root:s3cr3t@127.0.0.1:27017\\n', async (confFile) => {
            console.log(JSON.stringify({ confDir: dirname(confFile), confFile }));
            await run(process.execPath, ['-e', 'setTimeout(() => {}, 30000)']);
          });
        });
      `;
      let info: { confDir: string; confFile: string } | null = null;
      try {
        const res = await runSigtermProbe<{
          confDir: string;
          confFile: string;
        }>(workDir, script);
        info = res.info;
        expect(res.exitCode).toBe(143);
        expect(res.stderr).toBe('');
        expect(info).not.toBeNull();
        expect(existsSync(info!.confFile)).toBe(false);
        expect(existsSync(info!.confDir)).toBe(false);
      } finally {
        if (info !== null && dirname(info.confDir) === tmpdir()) {
          rmSync(info.confDir, { recursive: true, force: true });
        }
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    20_000,
  );

  test.skipIf(IS_WIN)(
    'R22-B01: main() + .partial + 异步 LIFO 清理钩子 + run() 收 SIGTERM 完整收尾且不抢跑 exit(1)',
    async () => {
      const workDir = mkdtempSync(join(tmpdir(), 'codd-r22-async-'));
      const partialFile = join(workDir, 'mongo-app.archive.gz.partial');
      const markerFile = join(workDir, 'async-cleanup-done.txt');
      const libUrl = pathToFileURL(LIB_TS).href;
      const script = `
        import { rmSync, writeFileSync } from 'node:fs';
        import { main, registerSignalCleanup, run } from ${JSON.stringify(libUrl)};

        main(async () => {
          const partial = ${JSON.stringify(partialFile)};
          const marker = ${JSON.stringify(markerFile)};
          writeFileSync(partial, 'partial-stream', 'utf8');
          const unregAsync = registerSignalCleanup(async () => {
            await new Promise((r) => setTimeout(r, 150));
            writeFileSync(marker, 'COMPLETED', 'utf8');
          });
          const unregPartial = registerSignalCleanup(() => {
            rmSync(partial, { force: true });
          });
          try {
            console.log(JSON.stringify({ ready: true }));
            await run(process.execPath, ['-e', 'setTimeout(() => {}, 30000)']);
          } finally {
            unregPartial();
            unregAsync();
          }
        });
      `;
      try {
        const res = await runSigtermProbe<{ ready: boolean }>(workDir, script);
        expect(res.exitCode).toBe(143);
        expect(res.stderr).toBe('');
        expect(existsSync(partialFile)).toBe(false);
        expect(existsSync(markerFile)).toBe(true);
        expect(readFileSync(markerFile, 'utf8')).toBe('COMPLETED');
      } finally {
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    20_000,
  );

  test.skipIf(IS_WIN)(
    'R22-B01: drill 沙箱子进程 + 沙箱目录清理钩子 + run() 收 SIGTERM 无孤儿进程且删净沙箱',
    async () => {
      const workDir = mkdtempSync(join(tmpdir(), 'codd-r22-drill-'));
      const sandboxDir = join(workDir, 'sandbox-data');
      const libUrl = pathToFileURL(LIB_TS).href;
      const script = `
        import { spawn } from 'node:child_process';
        import { mkdirSync, rmSync } from 'node:fs';
        import { main, registerSignalCleanup, run } from ${JSON.stringify(libUrl)};

        main(async () => {
          const sdir = ${JSON.stringify(sandboxDir)};
          mkdirSync(sdir, { recursive: true });
          const sandboxProc = spawn(process.execPath, ['-e', 'setTimeout(() => {}, 30000)'], {
            stdio: 'ignore',
          });
          const stopSandbox = async () => {
            if (sandboxProc.exitCode === null && sandboxProc.signalCode === null) {
              sandboxProc.kill('SIGTERM');
              await Promise.race([
                new Promise((r) => sandboxProc.once('exit', r)),
                new Promise((r) => setTimeout(r, 300)),
              ]);
              if (sandboxProc.exitCode === null && sandboxProc.signalCode === null) {
                sandboxProc.kill('SIGKILL');
              }
            }
            rmSync(sdir, { recursive: true, force: true });
          };
          const unreg = registerSignalCleanup(stopSandbox);
          try {
            console.log(JSON.stringify({ sandboxPid: sandboxProc.pid }));
            await run(process.execPath, ['-e', 'setTimeout(() => {}, 30000)']);
          } finally {
            unreg();
            await stopSandbox();
          }
        });
      `;
      let sandboxPid: number | null = null;
      try {
        const res = await runSigtermProbe<{ sandboxPid: number }>(
          workDir,
          script,
        );
        sandboxPid = res.info?.sandboxPid ?? null;
        expect(res.exitCode).toBe(143);
        expect(res.stderr).toBe('');
        expect(sandboxPid).not.toBeNull();
        expect(isPidAlive(sandboxPid!)).toBe(false);
        expect(existsSync(sandboxDir)).toBe(false);
      } finally {
        if (sandboxPid !== null && isPidAlive(sandboxPid)) {
          try {
            process.kill(sandboxPid, 'SIGKILL');
          } catch {
            // 忽略已退出进程
          }
        }
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    20_000,
  );

  test.skipIf(IS_WIN)(
    'R23-B03: 异步信号收尾窗口内主流程尝试再调 withTempToolConfig/run 必须被冻结, 0 孤儿与 0 明文凭据泄漏',
    async () => {
      const workDir = mkdtempSync(join(tmpdir(), 'codd-r23-freeze-'));
      const leakMarker = join(workDir, 'leaked.txt');
      const libUrl = pathToFileURL(LIB_TS).href;
      const script = `
        import { writeFileSync } from 'node:fs';
        import { main, registerSignalCleanup, run, withTempToolConfig } from ${JSON.stringify(libUrl)};

        main(async () => {
          const leak = ${JSON.stringify(leakMarker)};
          const unreg = registerSignalCleanup(async () => {
            await new Promise((r) => setTimeout(r, 150));
          });
          try {
            console.log(JSON.stringify({ ready: true }));
            await new Promise((r) => setTimeout(r, 40));
            await withTempToolConfig('r23-leak', 'uri: secret\\n', async (conf) => {
              writeFileSync(leak, conf, 'utf8');
              await run(process.execPath, ['-e', 'setTimeout(() => {}, 30000)']);
            });
          } finally {
            unreg();
          }
        });
      `;
      try {
        const res = await runSigtermProbe<{ ready: boolean }>(workDir, script);
        expect(res.exitCode).toBe(143);
        expect(res.stderr).toBe('');
        expect(existsSync(leakMarker)).toBe(false);
      } finally {
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    20_000,
  );
});
