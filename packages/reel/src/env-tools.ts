/**
 * 跨平台可执行文件路径解析 (`vhs` / `ffmpeg` / `ffprobe`) 与宿主机 `doctor` 环境体检。
 * 严禁向 `spawnSync` 传递无路径分隔符的裸可执行文件名 (防 Windows CreateProcessW cwd 劫持)。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, statSync } from 'node:fs';
import { delimiter, isAbsolute, join } from 'node:path';

import { loc } from './errors.ts';
import type {
  ExecOptions,
  ExecResult,
  ReelDeps,
  ReelDoctorReport,
  ReelLocale,
  ToolCheckEntry,
} from './types.ts';

function isExecutableFile(absPath: string): boolean {
  try {
    return existsSync(absPath) && statSync(absPath).isFile();
  } catch {
    return false;
  }
}

/** 从 PATH 与常见安装目录解析外部命令的绝对路径 (不触发 cwd 解析) */
export function resolveExecutableOnPath(
  name: string,
  env: NodeJS.ProcessEnv = process.env,
  platform: NodeJS.Platform = process.platform,
): string | null {
  if (!name || name.includes('/') || name.includes('\\')) {
    return isAbsolute(name) && isExecutableFile(name) ? name : null;
  }

  const rawPath =
    platform === 'win32'
      ? (env.Path ?? env.PATH ?? '').trim()
      : (env.PATH ?? '').trim();

  const searchDirs = rawPath
    .split(delimiter)
    .map((entry) => entry.trim().replace(/^"+|"+$/g, ''))
    .filter((entry) => entry.length > 0 && isAbsolute(entry));

  // macOS Homebrew 常见路径保底 (部分非登录 shell PATH 缺失)
  if (platform === 'darwin') {
    for (const fallback of ['/opt/homebrew/bin', '/usr/local/bin']) {
      if (!searchDirs.includes(fallback)) searchDirs.push(fallback);
    }
  }

  const exts =
    platform === 'win32'
      ? (env.PATHEXT?.trim() || '.EXE;.CMD;.BAT;.COM')
          .split(';')
          .map((e) => e.trim())
          .filter(Boolean)
      : [''];

  for (const dir of searchDirs) {
    if (platform === 'win32') {
      for (const ext of exts) {
        const candidate = join(dir, `${name}${ext.toLowerCase()}`);
        if (isExecutableFile(candidate)) return candidate;
        const upperCandidate = join(dir, `${name}${ext.toUpperCase()}`);
        if (isExecutableFile(upperCandidate)) return upperCandidate;
      }
    } else {
      const candidate = join(dir, name);
      if (isExecutableFile(candidate)) return candidate;
    }
  }
  return null;
}

/** 使用已解析的绝对路径安全执行子进程 */
export function defaultExecAbsolute(
  binPath: string,
  args: readonly string[],
  opts: ExecOptions,
): ExecResult {
  const res = spawnSync(binPath, [...args], {
    cwd: opts.cwd,
    env: opts.env,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: opts.timeoutMs ?? 120_000,
    windowsHide: true,
  });
  return {
    status: res.status,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
    ...(res.error ? { error: res.error.message } : {}),
  };
}

function parseVersionLine(
  tool: 'vhs' | 'ffmpeg' | 'ffprobe',
  stdout: string,
  stderr: string,
): string | null {
  const combined = `${stdout}\n${stderr}`.trim();
  if (!combined) return null;
  const firstLine = combined.split(/\r?\n/)[0]?.trim() ?? '';
  if (tool === 'vhs') {
    const m = /vhs\s+version\s+([^\s(]+)/i.exec(firstLine);
    return m ? m[1]! : firstLine;
  }
  const m = /(?:ffmpeg|ffprobe)\s+version\s+([^\s]+)/i.exec(firstLine);
  return m ? m[1]! : firstLine;
}

function inspectTool(
  name: 'vhs' | 'ffmpeg' | 'ffprobe',
  required: boolean,
  cwd: string,
  resolveBin: (cmd: string) => string | null,
  exec: (
    binPath: string,
    args: readonly string[],
    opts: ExecOptions,
  ) => ExecResult,
  env: NodeJS.ProcessEnv,
): ToolCheckEntry {
  const binPath = resolveBin(name);
  if (!binPath) {
    return { name, required, found: false, path: null, version: null };
  }
  const versionFlag = name === 'vhs' ? '--version' : '-version';
  const res = exec(binPath, [versionFlag], { cwd, env, timeoutMs: 15_000 });
  const version =
    res.status === 0 ? parseVersionLine(name, res.stdout, res.stderr) : null;
  return {
    name,
    required,
    found: true,
    path: binPath,
    version,
  };
}

export function diagnoseReel(
  opts: { readonly cwd?: string; readonly locale?: ReelLocale } = {},
  deps: ReelDeps = {},
): ReelDoctorReport {
  const platform = deps.platform ?? process.platform;
  const env = deps.env ?? process.env;
  const cwd = opts.cwd ?? process.cwd();
  const resolveBin =
    deps.resolveBin ?? ((name) => resolveExecutableOnPath(name, env, platform));
  const exec = deps.exec ?? defaultExecAbsolute;

  const vhs = inspectTool('vhs', true, cwd, resolveBin, exec, env);
  const ffmpeg = inspectTool('ffmpeg', true, cwd, resolveBin, exec, env);
  const ffprobe = inspectTool('ffprobe', false, cwd, resolveBin, exec, env);

  const missingRequired: ('vhs' | 'ffmpeg')[] = [];
  if (!vhs.found) missingRequired.push('vhs');
  if (!ffmpeg.found) missingRequired.push('ffmpeg');

  const hints: string[] = [];
  if (missingRequired.length > 0) {
    if (platform === 'darwin') {
      hints.push(
        loc(
          opts.locale,
          `请使用 Homebrew 安装缺失依赖: brew install ${missingRequired.join(' ')}`,
          `Install missing dependencies with Homebrew: brew install ${missingRequired.join(' ')}`,
        ),
      );
    } else if (platform === 'win32') {
      hints.push(
        loc(
          opts.locale,
          `请安装缺失依赖 (${missingRequired.join(', ')}) 并确保位于 PATH 中 (如 scoop install ${missingRequired.join(' ')})`,
          `Install missing dependencies (${missingRequired.join(', ')}) and ensure they are on PATH (e.g. scoop install ${missingRequired.join(' ')})`,
        ),
      );
    } else {
      hints.push(
        loc(
          opts.locale,
          `请通过系统包管理器安装缺失依赖 (${missingRequired.join(', ')}) 并确保位于 PATH 中`,
          `Install missing dependencies (${missingRequired.join(', ')}) via your package manager and ensure they are on PATH`,
        ),
      );
    }
  } else if (!ffprobe.found) {
    hints.push(
      loc(
        opts.locale,
        '未检测到 ffprobe (可选): 视频仍可正常渲染, 但无法回填精确封装时长与编码元数据',
        'ffprobe not found (optional): rendering still works, but output duration/codec metadata will be omitted',
      ),
    );
  }

  return {
    ok: missingRequired.length === 0,
    platform,
    tools: { vhs, ffmpeg, ffprobe },
    missingRequired,
    hints,
  };
}
