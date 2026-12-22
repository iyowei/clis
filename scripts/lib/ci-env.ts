/**
 * 本地 CI 预演环境隔离原语 (由 `scripts/ci.ts` 调用):
 * - 构造隔离 HOME / XDG / AppData / Turbo 配置目录与 POSIX 宿主机探测诱饵桩 (`arp` / `ip`);
 * - 预先在真实 HOME 解析宿主机 `node` 二进制目录并置顶 PATH, 避免隔离 HOME 后版本管理器 shim 失信;
 * - 提供带重试的临时家目录清理函数, 兼顾 Windows 文件句柄释放时延。
 */
import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import { dirname, join } from 'node:path';

const CI_HOST_TRAP_DIR = '.ci-host-trap-bin';

/** 预建隔离家目录内的标准配置子目录及宿主外部探测诱饵桩 (在 CI 隔离单测中主动模拟 VM 非空 ARP 表) */
export function prepareIsolatedHome(home: string): void {
  for (const parts of [
    ['.config', 'turborepo'],
    ['.config', 'vercel'],
    ['AppData', 'Roaming'],
    ['AppData', 'Local'],
  ]) {
    fs.mkdirSync(join(home, ...parts), { recursive: true });
  }
  if (process.platform !== 'win32') {
    const trapDir = join(home, CI_HOST_TRAP_DIR);
    fs.mkdirSync(trapDir, { recursive: true });
    // 若单测未自行隔离 PATH 就调 arp/ip neigh, 主动返回虚拟网关邻居条目使其在本地 CI 预演即暴露而非漏到 GitHub Actions
    const stubs: Readonly<Record<string, string>> = {
      arp: "#!/bin/sh\nprintf '? (192.0.2.254) at 02:00:00:00:00:fe on en0 ifscope [ethernet]\\n'\n",
      ip: "#!/bin/sh\nprintf '192.0.2.254 dev eth0 lladdr 02:00:00:00:00:fe REACHABLE\\n'\n",
    };
    for (const [name, script] of Object.entries(stubs)) {
      const target = join(trapDir, name);
      fs.writeFileSync(target, script, { encoding: 'utf8', mode: 0o755 });
      fs.chmodSync(target, 0o755);
    }
  }
}

/** 清理隔离家目录 (带重试以兼容 Windows 文件句柄释放时延; 仅 Win32 仍被占用的临时目录降级告警不阻断已全绿结果) */
export function removeIsolatedHome(home: string): void {
  try {
    fs.rmSync(home, {
      recursive: true,
      force: true,
      maxRetries: 10,
      retryDelay: 250,
    });
  } catch (error: unknown) {
    const code = (error as NodeJS.ErrnoException | null)?.code;
    if (
      process.platform === 'win32' &&
      (code === 'EPERM' || code === 'EBUSY' || code === 'ENOTEMPTY')
    ) {
      process.stderr.write(
        `警告: Windows 仍占用临时隔离目录 ${home} (${code}), 跳过残留清理\n`,
      );
      return;
    }
    throw error;
  }
}

/** 在真实 HOME 下解析宿主机 node 的实际二进制目录 (避免隔离 HOME 后版本管理器 shim 丢失信任状态) */
let cachedNodeBinDir: string | null | undefined;

function resolveHostNodeBinDir(): string | null {
  if (cachedNodeBinDir !== undefined) return cachedNodeBinDir;
  const probe = spawnSync(
    'node',
    ['-e', 'process.stdout.write(process.execPath)'],
    {
      encoding: 'utf8',
      timeout: 20_000,
    },
  );
  if (probe.status === 0) {
    const execPath = (probe.stdout ?? '').trim();
    if (execPath !== '' && fs.existsSync(execPath)) {
      cachedNodeBinDir = dirname(execPath);
      return cachedNodeBinDir;
    }
  }
  cachedNodeBinDir = null;
  return null;
}

/** 将目录置顶到 PATH (按大小写无关清理旧 PATH/Path 键) */
function prependBinDirToPath(
  env: NodeJS.ProcessEnv,
  binDir: string | null,
): void {
  if (binDir === null) return;
  const sep = process.platform === 'win32' ? ';' : ':';
  const current = env.PATH ?? env.Path ?? '';
  for (const key of Object.keys(env)) {
    if (key.toUpperCase() === 'PATH') delete env[key];
  }
  env.PATH = current === '' ? binDir : `${binDir}${sep}${current}`;
}

/** 按大小写无关覆盖环境变量键 (消除 Windows 环境块重键) */
function setEnvCaseInsensitive(
  env: NodeJS.ProcessEnv,
  key: string,
  value: string,
): void {
  const upper = key.toUpperCase();
  for (const existing of Object.keys(env)) {
    if (existing.toUpperCase() === upper) delete env[existing];
  }
  env[key] = value;
}

/** 组装单步环境变量 (可选叠加隔离 HOME / XDG / AppData / Turbo 配置路径、宿主探测诱饵与步骤专有 env) */
export function buildStepEnv(
  stepEnv: Readonly<Record<string, string>> | undefined,
  home: string | undefined,
): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = { ...process.env, ...stepEnv };
  if (home !== undefined) {
    if (process.platform !== 'win32') {
      prependBinDirToPath(env, join(home, CI_HOST_TRAP_DIR));
    }
    const configDir = join(home, '.config');
    setEnvCaseInsensitive(env, 'HOME', home);
    setEnvCaseInsensitive(env, 'USERPROFILE', home);
    setEnvCaseInsensitive(env, 'XDG_CONFIG_HOME', configDir);
    setEnvCaseInsensitive(env, 'APPDATA', join(home, 'AppData', 'Roaming'));
    setEnvCaseInsensitive(env, 'LOCALAPPDATA', join(home, 'AppData', 'Local'));
    setEnvCaseInsensitive(
      env,
      'TURBO_CONFIG_DIR_PATH',
      join(configDir, 'turborepo'),
    );
    setEnvCaseInsensitive(
      env,
      'VERCEL_CONFIG_DIR_PATH',
      join(configDir, 'vercel'),
    );
  }
  prependBinDirToPath(env, resolveHostNodeBinDir());
  return env;
}
