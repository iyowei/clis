/**
 * `artifact` 维度探针: 校验发行产物新鲜度 (mtime >= 最新源码)、macOS 单架构 (lipo) 与零非系统 dylib (otool -L)。
 */
import { existsSync, lstatSync, realpathSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

import {
  findRustWorkspaceRoot,
  safeReadText,
  walkProjectFiles,
} from './detect.ts';
import { msg } from './types.ts';
import type {
  TautArtifactMetric,
  TautDimensionResult,
  TautExecFn,
  TautFinding,
  TautLocale,
  TautStackId,
  TautToolInfo,
} from './types.ts';

const RUST_SOURCE_EXTS = new Set(['.rs', '.swift', '.c', '.h', '.toml']);

/** Cargo 可执行名白名单: 禁止路径分隔符与 `..` 穿越 (防 `[[bin]] name` 越界探测任意文件) */
const SAFE_BIN_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;

const isSafeBinName = (name: string): boolean =>
  SAFE_BIN_NAME_RE.test(name) && !name.includes('..');

export function parseRustBinNames(cargoToml: string): string[] {
  const names: string[] = [];
  const binRe = /\[\[bin\]\][\s\S]*?(?=\n\[|$)/g;
  for (const m of cargoToml.matchAll(binRe)) {
    const nameMatch = /^\s*name\s*=\s*"([^"]+)"/m.exec(m[0]);
    if (
      nameMatch?.[1] &&
      isSafeBinName(nameMatch[1]) &&
      !names.includes(nameMatch[1])
    ) {
      names.push(nameMatch[1]);
    }
  }
  if (names.length === 0) {
    const pkgSec = /\[package\][\s\S]*?(?=\n\[|$)/.exec(cargoToml)?.[0];
    const pkgName = pkgSec
      ? /^\s*name\s*=\s*"([^"]+)"/m.exec(pkgSec)?.[1]
      : undefined;
    if (pkgName && isSafeBinName(pkgName)) names.push(pkgName);
  }
  return names;
}

export function parseOtoolNonSystemDylibs(stdout: string): string[] {
  const nonSystem: string[] = [];
  const lines = stdout.split(/\r?\n/).slice(1);
  for (const raw of lines) {
    const trimmed = raw.trim();
    if (trimmed.length === 0) continue;
    const libPath = trimmed.split(/\s+\(/)[0]?.trim() ?? '';
    if (libPath.length === 0) continue;
    if (
      libPath.startsWith('/System/Library/') ||
      libPath.startsWith('/usr/lib/') ||
      libPath.startsWith('@rpath/libswift')
    ) {
      continue;
    }
    nonSystem.push(libPath);
  }
  return nonSystem;
}

export function parseLipoArch(stdout: string): {
  readonly isNonFat: boolean;
  readonly arch: string;
} {
  const trimmed = stdout.trim();
  const nonFat = /Non-fat file:.*is architecture:\s*(\S+)/i.exec(trimmed);
  if (nonFat?.[1]) {
    return { isNonFat: true, arch: nonFat[1] };
  }
  return { isNonFat: false, arch: trimmed || 'unknown' };
}

function newestSourceMtime(targetDir: string): number {
  const files = walkProjectFiles(targetDir, { extensions: RUST_SOURCE_EXTS });
  let newest = 0;
  for (const f of files) {
    if (f.mtimeMs > newest) newest = f.mtimeMs;
  }
  return newest;
}

function safeRealpath(p: string): string {
  try {
    return (realpathSync.native ?? realpathSync)(p);
  } catch {
    return resolve(p);
  }
}

function checkLocalBinSymlinkDrift(params: {
  readonly userHome: string;
  readonly binName: string;
  readonly exeExt: string;
  readonly releasePath: string;
  readonly locale: TautLocale;
  readonly findings: TautFinding[];
}): void {
  const { userHome, binName, exeExt, releasePath, locale, findings } = params;
  const localBin = join(userHome, '.local', 'bin', `${binName}${exeExt}`);
  if (!existsSync(localBin)) return;
  try {
    if (!lstatSync(localBin).isSymbolicLink()) return;
    const targetReal = safeRealpath(localBin);
    const releaseReal = safeRealpath(releasePath);
    if (targetReal !== releaseReal) {
      findings.push({
        id: `artifact:symlink-drift:${binName}`,
        dimension: 'artifact',
        severity: 'warn',
        rule: 'artifact/symlink-drift',
        file: localBin,
        message: msg(
          locale,
          `本地入口 ${localBin} 指向 ${targetReal}, 与当前仓 release 产物不一致`,
          `Installed entrypoint ${localBin} points to ${targetReal}, differing from workspace release binary`,
        ),
      });
    }
  } catch {
    // 忽略权限异常
  }
}

export function runArtifactProbe(params: {
  readonly targetDir: string;
  readonly detectedStacks: readonly TautStackId[];
  readonly tools: readonly TautToolInfo[];
  readonly locale: TautLocale;
  readonly platform: NodeJS.Platform;
  readonly exec: TautExecFn;
  readonly homeDir?: string;
}): TautDimensionResult {
  const start = Date.now();
  const { detectedStacks, tools, locale, platform, exec } = params;
  const targetDir = resolve(params.targetDir);
  const stackSet = new Set(detectedStacks);
  const findings: TautFinding[] = [];
  const artifacts: TautArtifactMetric[] = [];
  const toolsUsed: string[] = ['taut-artifact-stat'];
  const missingTools: TautToolInfo[] = [];

  if (!stackSet.has('rust')) {
    return {
      dimension: 'artifact',
      status: 'pass',
      durationMs: Date.now() - start,
      toolsUsed,
      missingTools,
      findings,
      artifacts,
    };
  }

  const cargoText = safeReadText(join(targetDir, 'Cargo.toml'));
  if (cargoText === null || /^\s*\[workspace\]/m.test(cargoText)) {
    return {
      dimension: 'artifact',
      status: 'pass',
      durationMs: Date.now() - start,
      toolsUsed,
      missingTools,
      findings,
      artifacts,
    };
  }

  const binNames = parseRustBinNames(cargoText);
  const wsRoot = findRustWorkspaceRoot(targetDir) ?? targetDir;
  const newestSrc = newestSourceMtime(targetDir);
  const byId = new Map(tools.map((t) => [t.id, t]));
  const exeExt = platform === 'win32' ? '.exe' : '';
  const userHome = params.homeDir ?? homedir();

  for (const binName of binNames) {
    const releasePath = join(
      wsRoot,
      'target',
      'release',
      `${binName}${exeExt}`,
    );
    let st;
    try {
      st = statSync(releasePath);
    } catch {
      findings.push({
        id: `artifact:missing:${binName}`,
        dimension: 'artifact',
        severity: 'warn',
        rule: 'artifact/release-missing',
        file: releasePath,
        message: msg(
          locale,
          `未找到 release 产物 (${binName}): ${releasePath}`,
          `Release artifact not found (${binName}): ${releasePath}`,
        ),
        hint: msg(
          locale,
          `请先执行 cargo build --release -p ${binName}`,
          `Run: cargo build --release -p ${binName}`,
        ),
      });
      continue;
    }

    const fresh = st.mtimeMs >= newestSrc;
    if (!fresh) {
      findings.push({
        id: `artifact:stale:${binName}`,
        dimension: 'artifact',
        severity: 'error',
        rule: 'artifact/stale-release',
        file: releasePath,
        message: msg(
          locale,
          `release 产物 "${binName}" 落后于最新源码 (存在陈旧二进制验收风险)`,
          `Release binary "${binName}" is older than latest source files (stale delivery artifact risk)`,
        ),
        hint: msg(
          locale,
          `立即重建: cargo build --release -p ${binName}`,
          `Rebuild now: cargo build --release -p ${binName}`,
        ),
      });
    }

    // 检查 ~/.local/bin/<bin> 软链是否漂移到陈旧副本
    checkLocalBinSymlinkDrift({
      userHome,
      binName,
      exeExt,
      releasePath,
      locale,
      findings,
    });

    let arch: string | undefined;
    let nonSystemDylibs: string[] | undefined;

    if (platform === 'darwin') {
      const lipo = byId.get('lipo');
      if (lipo?.status === 'available' && lipo.command) {
        if (!toolsUsed.includes('lipo')) toolsUsed.push('lipo');
        const res = exec(lipo.command, ['-info', releasePath], {
          cwd: targetDir,
          timeoutMs: 15_000,
        });
        const parsed = parseLipoArch(res.stdout);
        arch = parsed.arch;
        if (!parsed.isNonFat) {
          findings.push({
            id: `artifact:fat:${binName}`,
            dimension: 'artifact',
            severity: 'error',
            rule: 'artifact/macos-fat-binary',
            file: releasePath,
            tool: 'lipo',
            message: msg(
              locale,
              `产物 "${binName}" 非单架构二进制: ${parsed.arch}`,
              `Binary "${binName}" is not a single-arch non-fat executable: ${parsed.arch}`,
            ),
          });
        }
      } else if (lipo?.status === 'missing') {
        missingTools.push(lipo);
      }

      const otool = byId.get('otool');
      if (otool?.status === 'available' && otool.command) {
        if (!toolsUsed.includes('otool')) toolsUsed.push('otool');
        const res = exec(otool.command, ['-L', releasePath], {
          cwd: targetDir,
          timeoutMs: 15_000,
        });
        nonSystemDylibs = parseOtoolNonSystemDylibs(res.stdout);
        if (nonSystemDylibs.length > 0) {
          findings.push({
            id: `artifact:dylib:${binName}`,
            dimension: 'artifact',
            severity: 'error',
            rule: 'artifact/macos-non-system-dylib',
            file: releasePath,
            tool: 'otool',
            message: msg(
              locale,
              `产物 "${binName}" 链接了非系统动态库: ${nonSystemDylibs.join(', ')}`,
              `Binary "${binName}" links non-system dynamic libraries: ${nonSystemDylibs.join(', ')}`,
            ),
          });
        }
      } else if (otool?.status === 'missing') {
        missingTools.push(otool);
      }
    }

    artifacts.push({
      name: binName,
      path: releasePath,
      bytes: st.size,
      mtimeMs: st.mtimeMs,
      newestSourceMtimeMs: newestSrc,
      fresh,
      arch,
      nonSystemDylibs,
    });
  }

  const hasError = findings.some((f) => f.severity === 'error');
  return {
    dimension: 'artifact',
    status: hasError ? 'fail' : 'pass',
    durationMs: Date.now() - start,
    toolsUsed,
    missingTools,
    findings,
    artifacts,
  };
}
