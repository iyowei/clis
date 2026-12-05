/**
 * `@iyowei/fan` 原生 macOS Universal Mach-O 助手 (`arm64 + x86_64`) 编译与防漂移校验脚本:
 * - 编译模式 (`bun packages/fan/scripts/build-native.ts`, 需 macOS + Apple clang):
 *   以 `-std=c11 -O2 -Wall -Wextra -Werror -mmacosx-version-min=12.0 -arch arm64 -arch x86_64` 编译全部 C 源码,
 *   执行 `strip -x`、`chmod 0755`、双架构 ad-hoc `codesign --force --sign -` + `--verify --strict`、
 *   校验 `lipo -info` 双架构与 `fan-helper self-test`, 并写入 `native/bin/fan-helper.meta.json` (含源码与产物 SHA-256);
 * - 校验模式 (`bun packages/fan/scripts/build-native.ts --verify`, 跨平台 Linux/Windows/macOS 零外部工具):
 *   核对 `native/*.{c,h}` 聚合 SHA-256 与 `native/bin/fan-helper` SHA-256 严格匹配 `fan-helper.meta.json`,
 *   杜绝修改 C 源码后漏重编导致二进制滞后漂移。
 */
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';

export const FAN_PKG_ROOT = join(import.meta.dir, '..');
export const NATIVE_DIR = join(FAN_PKG_ROOT, 'native');
export const NATIVE_BIN_DIR = join(NATIVE_DIR, 'bin');
export const NATIVE_HELPER_BIN = join(NATIVE_BIN_DIR, 'fan-helper');
export const NATIVE_HELPER_META = join(NATIVE_BIN_DIR, 'fan-helper.meta.json');

export interface NativeHelperMeta {
  schemaVersion: 1;
  arches: readonly string[];
  sourceFiles: readonly string[];
  sourceSha256: string;
  binarySha256: string;
  binaryBytes: number;
}

export function listNativeSources(nativeDir: string = NATIVE_DIR): string[] {
  return readdirSync(nativeDir)
    .filter((name) => name.endsWith('.c') || name.endsWith('.h'))
    .sort();
}

export function computeNativeSourceSha256(nativeDir: string = NATIVE_DIR): {
  files: string[];
  sha256: string;
} {
  const files = listNativeSources(nativeDir);
  const hash = createHash('sha256');
  for (const name of files) {
    // 归一化 CRLF -> LF, 确保 Windows git checkout 下源码摘要与 macOS/Linux 一致
    const text = readFileSync(join(nativeDir, name), 'utf8').replaceAll(
      '\r\n',
      '\n',
    );
    hash.update(`FILE:${name}\n`);
    hash.update(text, 'utf8');
    hash.update('\n');
  }
  return { files, sha256: hash.digest('hex') };
}

export function computeFileSha256(filePath: string): {
  sha256: string;
  bytes: number;
} {
  const buf = readFileSync(filePath);
  return {
    sha256: createHash('sha256').update(buf).digest('hex'),
    bytes: buf.length,
  };
}

export function verifyNativeHelperIntegrity(
  nativeDir: string = NATIVE_DIR,
): { ok: true; meta: NativeHelperMeta } | { ok: false; reason: string } {
  const binPath = join(nativeDir, 'bin', 'fan-helper');
  const metaPath = join(nativeDir, 'bin', 'fan-helper.meta.json');
  if (!existsSync(binPath)) {
    return {
      ok: false,
      reason: `缺失预编译原生助手 ${binPath}, 请在 macOS 上运行 bun packages/fan/scripts/build-native.ts`,
    };
  }
  if (!existsSync(metaPath)) {
    return {
      ok: false,
      reason: `缺失原生助手校验清单 ${metaPath}, 请在 macOS 上运行 bun packages/fan/scripts/build-native.ts`,
    };
  }
  let meta: NativeHelperMeta;
  try {
    meta = JSON.parse(readFileSync(metaPath, 'utf8')) as NativeHelperMeta;
  } catch (error) {
    return {
      ok: false,
      reason: `fan-helper.meta.json 解析失败: ${(error as Error).message}`,
    };
  }
  const src = computeNativeSourceSha256(nativeDir);
  if (meta.sourceSha256 !== src.sha256) {
    return {
      ok: false,
      reason: `native/*.{c,h} 源码已变动 (实际 ${src.sha256.slice(0, 12)} != 清单 ${String(meta.sourceSha256).slice(0, 12)}), 请在 macOS 上重新运行 bun packages/fan/scripts/build-native.ts`,
    };
  }
  const bin = computeFileSha256(binPath);
  if (meta.binarySha256 !== bin.sha256 || meta.binaryBytes !== bin.bytes) {
    return {
      ok: false,
      reason: `native/bin/fan-helper 二进制摘要与清单不一致 (实际 ${bin.sha256.slice(0, 12)} != 清单 ${String(meta.binarySha256).slice(0, 12)})`,
    };
  }
  return { ok: true, meta };
}

function buildNativeHelper(): void {
  if (process.platform !== 'darwin') {
    process.stderr.write(
      '编译 fan-helper 需要 macOS Apple clang + IOKit/CoreFoundation SDK; 非 macOS 请使用 --verify 校验既有产物\n',
    );
    process.exit(1);
  }
  mkdirSync(NATIVE_BIN_DIR, { recursive: true });
  const cFiles = listNativeSources(NATIVE_DIR)
    .filter((f) => f.endsWith('.c'))
    .map((f) => join(NATIVE_DIR, f));

  const cc = spawnSync(
    'clang',
    [
      '-std=c11',
      '-O2',
      '-Wall',
      '-Wextra',
      '-Werror',
      '-mmacosx-version-min=12.0',
      '-arch',
      'arm64',
      '-arch',
      'x86_64',
      ...cFiles,
      '-framework',
      'IOKit',
      '-framework',
      'CoreFoundation',
      '-lpthread',
      '-o',
      NATIVE_HELPER_BIN,
    ],
    { stdio: 'inherit', timeout: 60_000 },
  );
  if (cc.error !== undefined || cc.status !== 0) {
    process.stderr.write(
      `clang 编译 fan-helper 失败: ${cc.error?.message ?? `exit ${String(cc.status)}`}\n`,
    );
    process.exit(cc.status ?? 1);
  }

  const stripped = spawnSync('strip', ['-x', NATIVE_HELPER_BIN], {
    stdio: 'inherit',
    timeout: 30_000,
  });
  if (stripped.error !== undefined || stripped.status !== 0) {
    process.stderr.write('strip -x 失败\n');
    process.exit(stripped.status ?? 1);
  }
  chmodSync(NATIVE_HELPER_BIN, 0o755);

  // 对 arm64 + x86_64 两个切片统一做 ad-hoc 签名并验签, 防止 strip 破坏签名或 x86_64 未签名
  const signed = spawnSync(
    'codesign',
    ['--force', '--sign', '-', NATIVE_HELPER_BIN],
    {
      stdio: 'inherit',
      timeout: 30_000,
    },
  );
  if (signed.error !== undefined || signed.status !== 0) {
    process.stderr.write('codesign ad-hoc 签名失败\n');
    process.exit(signed.status ?? 1);
  }
  const verifiedSign = spawnSync(
    'codesign',
    ['--verify', '--strict', NATIVE_HELPER_BIN],
    {
      stdio: 'inherit',
      timeout: 20_000,
    },
  );
  if (verifiedSign.error !== undefined || verifiedSign.status !== 0) {
    process.stderr.write('codesign --verify 校验失败\n');
    process.exit(verifiedSign.status ?? 1);
  }

  const lipo = spawnSync('lipo', ['-info', NATIVE_HELPER_BIN], {
    encoding: 'utf8',
    timeout: 20_000,
  });
  const lipoOut = (lipo.stdout ?? '').trim();
  if (
    lipo.status !== 0 ||
    !lipoOut.includes('arm64') ||
    !lipoOut.includes('x86_64')
  ) {
    process.stderr.write(`lipo 双架构校验失败: ${lipoOut}\n`);
    process.exit(1);
  }

  const selfTest = spawnSync(NATIVE_HELPER_BIN, ['self-test'], {
    encoding: 'utf8',
    timeout: 20_000,
  });
  if (selfTest.status !== 0) {
    process.stderr.write(
      `fan-helper self-test 失败:\n${selfTest.stderr ?? ''}\n`,
    );
    process.exit(selfTest.status ?? 1);
  }

  const src = computeNativeSourceSha256(NATIVE_DIR);
  const bin = computeFileSha256(NATIVE_HELPER_BIN);
  const meta: NativeHelperMeta = {
    schemaVersion: 1,
    arches: ['arm64', 'x86_64'],
    sourceFiles: src.files,
    sourceSha256: src.sha256,
    binarySha256: bin.sha256,
    binaryBytes: bin.bytes,
  };
  writeFileSync(NATIVE_HELPER_META, `${JSON.stringify(meta, null, 2)}\n`);
  process.stdout.write(
    `fan-helper 编译并自测通过 ✓ (${(bin.bytes / 1024).toFixed(1)} KiB · ${lipoOut})\n`,
  );
}

if (import.meta.main) {
  if (process.argv.includes('--verify')) {
    const verdict = verifyNativeHelperIntegrity();
    if (!verdict.ok) {
      process.stderr.write(`${verdict.reason}\n`);
      process.exit(1);
    }
    process.stdout.write(
      `fan-helper 完整性校验通过 ✓ (${(verdict.meta.binaryBytes / 1024).toFixed(1)} KiB · sha256=${verdict.meta.binarySha256.slice(0, 12)})\n`,
    );
  } else {
    buildNativeHelper();
  }
}
