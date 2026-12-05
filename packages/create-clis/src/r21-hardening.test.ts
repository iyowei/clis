import { describe, expect, test } from 'bun:test';

import { buildBatchInvocation } from './generate-hooks.ts';

describe('R21 create-clis Windows .cmd 整行防注入与 ComSpec 校验', () => {
  test('R21-B06: 拒收含 %+[&|<>^()] 的 batchPath 及跨参数组合', () => {
    expect(() =>
      buildBatchInvocation('C:\\100%&calc\\bun.cmd', ['install']),
    ).toThrow();
    expect(() =>
      buildBatchInvocation('C:\\100%dev\\bun.cmd', ['foo&calc']),
    ).toThrow();
    expect(() =>
      buildBatchInvocation('C:\\Tools & Utils\\bun.cmd', ['%PATH%']),
    ).toThrow();
    expect(() =>
      buildBatchInvocation('C:\\tools\\bun.cmd', ['100%', 'a|b']),
    ).toThrow();
  });

  test('R21-B06: ComSpec 优先信任 SystemRoot\\System32\\cmd.exe, 拒收非 cmd.exe 或含 .. 的 ComSpec', () => {
    expect(
      buildBatchInvocation('C:\\tools\\bun.cmd', ['install'], {
        SystemRoot: 'C:\\Windows',
        ComSpec: 'C:\\evil\\powershell.exe',
      }).command,
    ).toBe('C:\\Windows\\System32\\cmd.exe');

    expect(
      buildBatchInvocation('C:\\tools\\bun.cmd', ['install'], {
        ComSpec: 'C:\\evil\\powershell.exe',
      }).command,
    ).toBe('C:\\Windows\\System32\\cmd.exe');

    expect(
      buildBatchInvocation('C:\\tools\\bun.cmd', ['install'], {
        ComSpec: 'C:\\Windows\\..\\evil\\cmd.exe',
      }).command,
    ).toBe('C:\\Windows\\System32\\cmd.exe');

    expect(
      buildBatchInvocation('C:\\tools\\bun.cmd', ['install'], {
        ComSpec: 'D:\\Win\\System32\\cmd.exe',
      }).command,
    ).toBe('D:\\Win\\System32\\cmd.exe');
  });
});
