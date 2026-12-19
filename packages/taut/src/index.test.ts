/**
 * `@iyowei/taut` 核心引擎单测: 技术栈探测、第三方编排、0 拷贝静态探针、产物新鲜度与基线 diff。
 */
import { describe, expect, test } from 'bun:test';

import {
  mkdirSync,
  mkdtempSync,
  rmSync,
  utimesSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { safeReadText } from './detect.ts';
import {
  type TautExecFn,
  detectStacks,
  diagnoseTaut,
  parseCargoClippyJson,
  parseLipoArch,
  parseOtoolNonSystemDylibs,
  parseOxlintJson,
  parseRustBinNames,
  runTaut,
  scanRustUnusedFeaturesAndDefaults,
} from './index.ts';

function makeTempDir(): string {
  return mkdtempSync(join(tmpdir(), 'taut-test-'));
}

describe('@iyowei/taut core probes', () => {
  test('parseRustBinNames 拒绝路径穿越与非法可执行名', () => {
    const evil = [
      '[[bin]]',
      'name = "../../../../etc/passwd"',
      '[[bin]]',
      'name = "-rf"',
      '[[bin]]',
      'name = ".."',
    ].join('\n');
    expect(parseRustBinNames(evil)).toEqual([]);

    const mixed = [
      '[[bin]]',
      'name = "snap"',
      '[[bin]]',
      'name = "../escape"',
    ].join('\n');
    expect(parseRustBinNames(mixed)).toEqual(['snap']);

    const evilPkg = '[package]\nname = "../evil"\n';
    expect(parseRustBinNames(evilPkg)).toEqual([]);
  });

  test('detectStacks 精准识别 rust / swift / macos-native / ts-bun', () => {
    const rustDir = makeTempDir();
    try {
      writeFileSync(
        join(rustDir, 'Cargo.toml'),
        '[package]\nname = "demo"\n[dependencies]\nobjc2 = "0.6"\n',
      );
      mkdirSync(join(rustDir, 'macos'), { recursive: true });
      writeFileSync(join(rustDir, 'macos', 'UI.swift'), 'import SwiftUI\n');
      const stacks = detectStacks(rustDir, 'darwin');
      expect(stacks).toContain('rust');
      expect(stacks).toContain('swift');
      expect(stacks).toContain('macos-native');
    } finally {
      rmSync(rustDir, { recursive: true, force: true });
    }

    const webDir = makeTempDir();
    try {
      writeFileSync(
        join(webDir, 'package.json'),
        JSON.stringify({ name: 'web', packageManager: 'bun@1.3.0' }),
      );
      const stacks = detectStacks(webDir, 'linux');
      expect(stacks).toContain('ts-bun');
      expect(stacks).toContain('ts-node');
      expect(stacks).not.toContain('macos-native');
    } finally {
      rmSync(webDir, { recursive: true, force: true });
    }
  });

  test('copy 探针检出 CALayer 泄漏、无条件兜底依赖与支持 taut-ignore 豁免', () => {
    const dir = makeTempDir();
    try {
      writeFileSync(
        join(dir, 'Cargo.toml'),
        '[package]\nname = "demo"\n[dependencies]\nobjc2 = "0.6"\nxcap = "0.10"\n',
      );
      mkdirSync(join(dir, 'src'), { recursive: true });
      writeFileSync(
        join(dir, 'src', 'bad.rs'),
        [
          'pub fn cleanup(layer: &CALayer) {',
          '  layer.removeFromSuperlayer();',
          '}',
          'pub fn clean_ignored(layer: &CALayer) {',
          '  // taut-ignore: copy/rust-calayer-contents-leak',
          '  layer.removeFromSuperlayer();',
          '}',
          'pub fn sse(ev: &Event) {',
          '  let frame = format!("event: edge\\ndata: {}\\n\\n", ev.data_json());',
          '}',
          'pub fn copy_body(cached: &Cached) {',
          '  let body = cached.json.as_str().to_owned();',
          '}',
          'pub fn ignored_copy(cached: &Cached) {',
          '  // taut-ignore: copy/rust-body-buffer-copy',
          '  let body = cached.json.as_str().to_owned();',
          '}',
        ].join('\n'),
      );
      const report = runTaut({
        targetDir: dir,
        only: ['copy'],
        locale: 'en',
        platform: 'darwin',
      });
      expect(report.passed).toBe(false);
      expect(report.exitCode).toBe(1);
      const findings = report.dimensions[0]!.findings;
      const rules = findings.map((f) => f.rule);
      expect(rules).toContain('copy/rust-calayer-contents-leak');
      expect(rules).toContain('copy/rust-ungated-fallback-dep');
      expect(rules).toContain('copy/rust-format-json-frame');
      expect(rules).toContain('copy/rust-body-buffer-copy');
      expect(
        findings.filter((f) => f.rule === 'copy/rust-calayer-contents-leak')
          .length,
      ).toBe(1);
      expect(
        findings.filter((f) => f.rule === 'copy/rust-body-buffer-copy').length,
      ).toBe(1);
      expect(/[\u4E00-\u9FFF]/.test(JSON.stringify(report))).toBe(false);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);

  test('artifact 探针检出陈旧 release 二进制与 macOS lipo/otool 纯净度', () => {
    const dir = makeTempDir();
    try {
      writeFileSync(join(dir, 'Cargo.toml'), '[package]\nname = "demo"\n');
      mkdirSync(join(dir, 'src'), { recursive: true });
      const srcFile = join(dir, 'src', 'main.rs');
      writeFileSync(srcFile, 'fn main() {}\n');

      const relDir = join(dir, 'target', 'release');
      mkdirSync(relDir, { recursive: true });
      const binFile = join(relDir, 'demo');
      writeFileSync(binFile, 'binary-placeholder');

      const nowSec = Math.floor(Date.now() / 1000);
      utimesSync(binFile, nowSec - 60, nowSec - 60);
      utimesSync(srcFile, nowSec, nowSec);

      const mockExec: TautExecFn = (cmd, args) => {
        if (cmd === 'lipo' && args[0] === '-info') {
          return {
            status: 0,
            stdout: 'Non-fat file: demo is architecture: arm64\n',
            stderr: '',
          };
        }
        if (cmd === 'otool' && args[0] === '-L') {
          return {
            status: 0,
            stdout:
              'demo:\n\t/System/Library/Frameworks/Foundation.framework/Foundation (compatibility version 300.0.0)\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n',
            stderr: '',
          };
        }
        return { status: 0, stdout: 'ok\n', stderr: '' };
      };

      const report = runTaut({
        targetDir: dir,
        only: ['artifact'],
        locale: 'en',
        platform: 'darwin',
        exec: mockExec,
        homeDir: dir,
      });
      expect(report.passed).toBe(false);
      expect(report.exitCode).toBe(1);
      expect(
        report.dimensions[0]!.findings.some(
          (f) => f.rule === 'artifact/stale-release',
        ),
      ).toBe(true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);
});

describe('@iyowei/taut dead & safety guards', () => {
  test('strict 模式下缺少必需第三方工具返回退出码 3 且不静默报绿', () => {
    const dir = makeTempDir();
    try {
      writeFileSync(join(dir, 'Cargo.toml'), '[package]\nname = "demo"\n');
      const missingExec: TautExecFn = () => ({
        status: null,
        stdout: '',
        stderr: '',
        errorCode: 'ENOENT',
      });
      const doctor = diagnoseTaut({
        targetDir: dir,
        platform: 'linux',
        exec: missingExec,
      });
      expect(doctor.missingCount).toBeGreaterThan(0);

      const report = runTaut({
        targetDir: dir,
        only: ['dead'],
        strict: true,
        locale: 'en',
        platform: 'linux',
        exec: missingExec,
      });
      expect(report.passed).toBe(false);
      expect(report.exitCode).toBe(3);
      expect(report.dimensions[0]!.status).toBe('skipped');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);

  test('纯解析工具函数覆盖 Rust bin / lipo / otool 边界', () => {
    expect(
      parseRustBinNames('[package]\nname = "snap"\n[[bin]]\nname = "snap"\n'),
    ).toEqual(['snap']);
    expect(parseLipoArch('Non-fat file: snap is architecture: arm64')).toEqual({
      isNonFat: true,
      arch: 'arm64',
    });
    expect(
      parseOtoolNonSystemDylibs(
        'bin:\n\t/usr/lib/libSystem.B.dylib (1)\n\t@rpath/libswift_Concurrency.dylib (1)\n\t/opt/homebrew/lib/libfoo.dylib (1)\n',
      ),
    ).toEqual(['/opt/homebrew/lib/libfoo.dylib']);
  });

  test('dead 探针捕获 deprecated API 与未引用 Cargo feature / default-features 膨胀', () => {
    const clippyLine = JSON.stringify({
      reason: 'compiler-message',
      message: {
        level: 'warning',
        message: 'use of deprecated method `setOneShot`',
        code: { code: 'deprecated' },
        spans: [
          { file_name: 'src/pal/macos.rs', line_start: 42, is_primary: true },
        ],
      },
    });
    const clippyFindings = parseCargoClippyJson(clippyLine, 'en');
    expect(clippyFindings.map((f) => f.rule)).toEqual(['dead/rust-deprecated']);

    const oxlintFindings = parseOxlintJson(
      JSON.stringify({
        diagnostics: [
          {
            code: 'typescript-eslint(no-deprecated)',
            message: 'legacyFn is deprecated',
            severity: 'warning',
            filename: 'src/app.ts',
            labels: [{ span: { line: 12 } }],
          },
        ],
      }),
      'en',
    );
    expect(oxlintFindings.map((f) => f.rule)).toEqual(['dead/ts-deprecated']);

    const dir = makeTempDir();
    try {
      writeFileSync(
        join(dir, 'Cargo.toml'),
        [
          '[package]',
          'name = "demo"',
          '[dependencies]',
          'image = "0.25"',
          'objc2-app-kit = { version = "0.3", features = ["NSWindow", "NSBox", "NSSwitch"] }',
        ].join('\n'),
      );
      mkdirSync(join(dir, 'src'), { recursive: true });
      writeFileSync(
        join(dir, 'src', 'main.rs'),
        'use objc2_app_kit::NSWindow;\nfn save() { let _ = ImageFormat::Png; }\n',
      );
      const findings = scanRustUnusedFeaturesAndDefaults(dir, 'en');
      const rules = findings.map((f) => f.rule);
      expect(rules).toContain('dead/rust-unused-feature');
      expect(rules).toContain('dead/rust-default-features-bloat');
      expect(findings.some((f) => f.id.includes(':NSBox'))).toBe(true);
      expect(findings.some((f) => f.id.includes(':NSSwitch'))).toBe(true);
      expect(findings.some((f) => f.id.includes(':NSWindow'))).toBe(false);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test('--diff 基线超 16 MiB 拦截且第三方命令传参规范化防旗标注入', () => {
    const dir = makeTempDir();
    try {
      writeFileSync(join(dir, 'package.json'), JSON.stringify({ name: 't' }));
      const hugeBaseline = join(dir, 'huge.json');
      writeFileSync(hugeBaseline, ' '.repeat(16 * 1024 * 1024 + 64));
      expect(() =>
        runTaut({
          targetDir: dir,
          only: ['copy'],
          diffPath: hugeBaseline,
          locale: 'en',
        }),
      ).toThrow(/16 MiB/);

      const capturedArgs: Array<readonly string[]> = [];
      const mockExec: TautExecFn = (cmd, args) => {
        if (cmd.includes('oxlint') && args[0] === '--format') {
          capturedArgs.push(args);
          return { status: 0, stdout: '{"diagnostics":[]}', stderr: '' };
        }
        return { status: 0, stdout: '1.0.0\n', stderr: '' };
      };
      runTaut({
        targetDir: dir,
        only: ['dead'],
        locale: 'en',
        platform: 'linux',
        exec: mockExec,
      });
      expect(capturedArgs.length).toBe(1);
      expect(capturedArgs[0]).toContain('--');
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);

  test('safeReadText 拦截超过 4 MiB 的超大文本文件并返回 null', () => {
    const dir = makeTempDir();
    try {
      const small = join(dir, 'small.txt');
      const huge = join(dir, 'huge.txt');
      writeFileSync(small, 'ok');
      writeFileSync(huge, 'x'.repeat(4 * 1024 * 1024 + 16));
      expect(safeReadText(small)).toBe('ok');
      expect(safeReadText(huge)).toBeNull();
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe('@iyowei/taut probeTools dimension scoping', () => {
  test('probeTools 仅探测 selectedDims 所需维度工具', () => {
    const dir = makeTempDir();
    try {
      writeFileSync(
        join(dir, 'Cargo.toml'),
        '[package]\nname = "demo"\n[dependencies]\nobjc2 = "0.6"\n',
      );
      writeFileSync(
        join(dir, 'package.json'),
        JSON.stringify({ name: 'demo' }),
      );
      writeFileSync(join(dir, 'bun.lock'), '{}');
      const probed: string[] = [];
      const exec: TautExecFn = (cmd, args) => {
        const isProbe =
          args.includes('--version') ||
          args.includes('-help') ||
          args.includes('--help') ||
          args[0] === 'version';
        if (isProbe) probed.push(`${cmd} ${args.join(' ')}`);
        return {
          status: isProbe ? 0 : 1,
          stdout: isProbe ? '1.0.0\n' : '',
          stderr: '',
        };
      };
      runTaut({
        targetDir: dir,
        only: ['artifact'],
        platform: 'darwin',
        locale: 'en',
        exec,
      });
      expect(probed.some((c) => c.includes('lipo'))).toBe(true);
      expect(probed.some((c) => c.includes('otool'))).toBe(true);
      expect(probed.some((c) => c.includes('knip'))).toBe(false);
      expect(probed.some((c) => c.includes('oxlint'))).toBe(false);
      expect(probed.some((c) => c.includes('cargo-machete'))).toBe(false);
      probed.length = 0;
      runTaut({
        targetDir: dir,
        only: ['dead'],
        platform: 'darwin',
        locale: 'en',
        exec,
      });
      expect(probed.some((c) => c.includes('lipo'))).toBe(false);
      expect(probed.some((c) => c.includes('otool'))).toBe(false);
      expect(probed.some((c) => c.includes('cargo-machete'))).toBe(true);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }, 30_000);
});
