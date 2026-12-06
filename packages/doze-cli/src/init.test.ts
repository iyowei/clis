import { describe, expect, test } from 'bun:test';

import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { loadDozeConfig } from '@iyowei/doze';

import { parseArgs } from './args.ts';
import { type DozeInitIO, runInitCommand } from './init.ts';

function mockIo(
  answers: Array<string | null>,
  confirms: Array<boolean | null>,
): DozeInitIO {
  let ai = 0;
  let ci = 0;
  return {
    color: false,
    async ask() {
      const v = answers[ai] ?? '';
      ai += 1;
      return v;
    },
    async confirm() {
      const v = confirms[ci] ?? true;
      ci += 1;
      return v;
    },
    print() {},
    close() {},
  };
}

describe('@iyowei/doze-cli init 配置向导', () => {
  test('非交互 --name 模式默认复用同名 ssh 目标并支持 --json', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-init-'));
    try {
      const cfgPath = join(tmp, 'config.json');
      const parsed = parseArgs([
        'init',
        '--config',
        cfgPath,
        '--name',
        'win',
        '--os',
        'windows',
        '--default',
        '--json',
      ]);
      expect(parsed.ok).toBe(true);
      if (!parsed.ok) return;

      const out: string[] = [];
      const err: string[] = [];
      const code = await runInitCommand({
        cli: parsed.options,
        locale: 'en',
        color: false,
        interactive: false,
        out: (l) => out.push(l),
        err: (l) => err.push(l),
      });
      expect(code).toBe(0);
      expect(err).toEqual([]);
      const payload = JSON.parse(out.join('\n')) as {
        savedTarget: string;
        defaultTarget: string;
        target: { ssh: string; os?: string };
      };
      expect(payload.savedTarget).toBe('win');
      expect(payload.defaultTarget).toBe('win');
      expect(payload.target.ssh).toBe('win');
      expect(payload.target.os).toBe('windows');
      expect(loadDozeConfig(cfgPath).config.targets.win?.ssh).toBe('win');
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });

  test('非交互缺 --name 时返回退出码 1 与结构化 JSON 错误', async () => {
    const parsed = parseArgs(['init', '--json']);
    expect(parsed.ok).toBe(true);
    if (!parsed.ok) return;
    const err: string[] = [];
    const code = await runInitCommand({
      cli: parsed.options,
      locale: 'en',
      color: false,
      interactive: false,
      out: () => {},
      err: (l) => err.push(l),
    });
    expect(code).toBe(1);
    const body = JSON.parse(err.join('\n')) as {
      ok: boolean;
      error: { code: string };
    };
    expect(body.ok).toBe(false);
    expect(body.error.code).toBe('INVALID_ARGUMENT');
  });

  test('交互向导支持录入、覆盖拒绝与 Ctrl+C 平滑取消', async () => {
    const tmp = mkdtempSync(join(tmpdir(), 'doze-init-tty-'));
    try {
      const cfgPath = join(tmp, 'config.json');
      const parsed = parseArgs(['init', '--config', cfgPath]);
      expect(parsed.ok).toBe(true);
      if (!parsed.ok) return;

      // 1. 正常录入
      const code1 = await runInitCommand({
        cli: parsed.options,
        locale: 'zh',
        color: false,
        interactive: true,
        out: () => {},
        err: () => {},
        io: mockIo(['win', 'admin@192.168.1.50', 'windows'], [true]),
      });
      expect(code1).toBe(0);
      expect(loadDozeConfig(cfgPath).config.targets.win?.ssh).toBe(
        'admin@192.168.1.50',
      );

      // 2. 同名拒绝覆盖
      const code2 = await runInitCommand({
        cli: parsed.options,
        locale: 'zh',
        color: false,
        interactive: true,
        out: () => {},
        err: () => {},
        io: mockIo(['win'], [false]),
      });
      expect(code2).toBe(0);

      // 3. Ctrl+C 取消返回 0
      const code3 = await runInitCommand({
        cli: parsed.options,
        locale: 'zh',
        color: false,
        interactive: true,
        out: () => {},
        err: () => {},
        io: mockIo([null], []),
      });
      expect(code3).toBe(0);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  });
});
