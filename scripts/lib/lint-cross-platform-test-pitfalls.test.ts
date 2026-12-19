import { describe, expect, test } from 'bun:test';

import { scanSourceForCrossPlatformIssues } from '../lint-cross-platform.ts';

describe('lint-cross-platform 测试确定性红线', () => {
  test('拦截测试固定小整数 --runtime-pid、#!/bin/sh 裸 shift、mkdtemp 真路径硬编码 POSIX_STYLE', () => {
    const r = (f: string, src: string): string[] =>
      scanSourceForCrossPlatformIssues(f, src).map((x) => x.rule);
    const badPid = [
      "test('runtime', async () => {",
      "  expect(await runCli(['--only', 'runtime', '--runtime-pid', '123', '--json'])).toBe(1);",
      '}, 30_000);',
    ].join('\n');
    expect(r('src/cli.test.ts', badPid)).toEqual(['test-runtime-fixed-pid']);
    const safePid = [
      "test('runtime', async () => {",
      "  expect(await runCli(['--only', 'runtime', '--runtime-pid', '2147483647', '--json'])).toBe(1);",
      '}, 30_000);',
    ].join('\n');
    expect(r('src/cli.test.ts', safePid)).toEqual([]);

    const buggyShift = [
      'const script =',
      '  \'#!/bin/sh\\nwhile [ $# -gt 0 ] && [ "$1" != PUBSUB ]; do shift; done; shift\\nif [ "$1" = CHANNELS ]; then cat x; fi\\n\';',
    ].join('\n');
    expect(r('src/top.test.ts', buggyShift)).toEqual(['test-sh-naked-shift']);
    const guardedShift = [
      'const script =',
      '  \'#!/bin/sh\\nwhile [ $# -gt 0 ] && [ "$1" != PUBSUB ]; do shift; done\\nif [ $# -gt 0 ]; then shift; fi\\nif [ "${1:-}" = NUMSUB ]; then shift; echo ok; fi\\n\';',
    ].join('\n');
    expect(r('src/top.test.ts', guardedShift)).toEqual([]);
    const numericShift = [
      'const script = \'#!/bin/sh\\nshift 2\\nprintf "%s" "$1"\\n\';',
    ].join('\n');
    expect(r('src/du.test.ts', numericShift)).toEqual([]);
    const bashShift = [
      'const script =',
      "  '#!/usr/bin/env bash\\nwhile [ $# -gt 0 ]; do shift; done; shift\\n';",
    ].join('\n');
    expect(r('src/podman.test.ts', bashShift)).toEqual([]);

    const badPosixStyle = [
      "test('nested', async () => {",
      "  const root = await mkdtemp(join(tmpdir(), 'demo-'));",
      "  await removeTargets([join(root, 'a')], {",
      '    style: POSIX_STYLE,',
      '  });',
      '});',
    ].join('\n');
    expect(r('src/delete.test.ts', badPosixStyle)).toEqual([
      'test-temp-path-posix-style',
    ]);
    const safePosixStyle = [
      "test('nested', async () => {",
      "  const root = await mkdtemp(join(tmpdir(), 'demo-'));",
      "  await removeTargets([join(root, 'a')], {",
      '    style: nativeStyle(),',
      '  });',
      '});',
    ].join('\n');
    expect(r('src/delete.test.ts', safePosixStyle)).toEqual([]);
    const purePosixStyle = [
      "test('pure', () => {",
      "  const root = mkdtempSync(join(tmpdir(), 'demo-'));",
      "  classifyTarget('/Users/demo/.bun/cache/node_modules', {",
      "    home: '/Users/demo',",
      '    style: POSIX_STYLE,',
      '  });',
      '});',
    ].join('\n');
    expect(r('src/locale.test.ts', purePosixStyle)).toEqual([]);
  });
});
