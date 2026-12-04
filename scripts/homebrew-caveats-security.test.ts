/**
 * Homebrew Formula `caveats` 防 Ruby 插值与 Heredoc 逃逸回归测试 (R8-B06)。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';

import {
  computeSha256Hex,
  renderHomebrewFormula,
} from './lib/homebrew-formula-core.ts';

describe('renderHomebrewFormula caveats 单引号 Heredoc 安全守卫 (R8-B06)', () => {
  const sha = computeSha256Hex(new TextEncoder().encode('r8-caveats-tgz'));

  test("caveats 含 Ruby 插值 (#{}/#@/#$) 使用 <<~'EOS' 彻底按字面输出且不执行插值", () => {
    const rb = renderHomebrewFormula({
      formula: 'fan',
      packageName: '@iyowei/fan-cli',
      version: '1.9.0',
      desc: 'desc',
      homepage: 'https://example.com',
      tarballUrl: 'https://example.com/a.tgz',
      sha256: sha,
      license: 'MIT',
      binRel: 'bin/fan.mjs',
      macosOnly: true,
      caveats: 'Literal: #{raise "PWNED"} #@var #$global',
    });
    expect(rb).toContain("<<~'EOS'");

    const probe = spawnSync('ruby', ['--version'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      timeout: 20_000,
    });
    if (probe.error !== undefined || probe.status !== 0) return;

    const evalRes = spawnSync(
      'ruby',
      [
        '-e',
        'class Formula; def self.test(&); end; def self.method_missing(*); end; end; eval($stdin.read); print Fan.new.caveats',
      ],
      {
        input: rb,
        encoding: 'utf8',
        stdio: ['pipe', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(evalRes.status, evalRes.stderr).toBe(0);
    expect(evalRes.stdout.trim()).toBe(
      'Literal: #{raise "PWNED"} #@var #$global',
    );
  }, 30_000);

  test('caveats 含独立 EOS 行或 CR/NUL 控制字符直接拒绝', () => {
    for (const bad of ['line1\n  EOS\nsystem("id")', 'bad\rline', 'bad\0']) {
      expect(() =>
        renderHomebrewFormula({
          formula: 'fan',
          packageName: '@iyowei/fan-cli',
          version: '1.9.0',
          desc: 'desc',
          homepage: 'https://example.com',
          tarballUrl: 'https://example.com/a.tgz',
          sha256: sha,
          license: 'MIT',
          binRel: 'bin/fan.mjs',
          macosOnly: true,
          caveats: bad,
        }),
      ).toThrow(/caveats/);
    }
  });

  test('R9-B06: binRel 含 Shell 元字符或 .. 穿越段时直接拒绝防二次 Shell 注入', () => {
    for (const badBinRel of [
      'bin/$(id).mjs',
      'bin/`id`.mjs',
      'bin/"evil".mjs',
      '../outside.mjs',
      '/abs/path.mjs',
    ]) {
      expect(() =>
        renderHomebrewFormula({
          formula: 'fan',
          packageName: '@iyowei/fan-cli',
          version: '1.9.0',
          desc: 'desc',
          homepage: 'https://example.com',
          tarballUrl: 'https://example.com/a.tgz',
          sha256: sha,
          license: 'MIT',
          binRel: badBinRel,
          macosOnly: true,
        }),
      ).toThrow(/binRel/);
    }
  });
});
