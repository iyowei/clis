/**
 * `args.ts` 单元测试: 子命令路由、转速参数、`--once` / `--no-save`、`apply`、`persist`、`--fan` / `--watch` / `--json` 与错误拦截。
 */
import { describe, expect, test } from 'bun:test';

import { type CliOptions, parseArgs } from './args.ts';

function expectParsed(
  argv: readonly string[],
  overrides: Partial<CliOptions> = {},
) {
  expect(parseArgs(argv)).toEqual({
    ok: true,
    options: {
      command: 'status',
      speed: undefined,
      persistAction: undefined,
      fanIndex: undefined,
      fixed: false,
      once: false,
      json: false,
      watchSeconds: undefined,
      help: false,
      version: false,
      ...overrides,
    },
  });
}

describe('parseArgs 正常路由', () => {
  test('缺省为 status, 支持 status / max / min / auto / set / apply 与 --fixed', () => {
    expectParsed([]);
    expectParsed(['max', '--fan', '1', '--json'], {
      command: 'max',
      fanIndex: 1,
      json: true,
    });
    expectParsed(['set', '--fan=0', '60%'], {
      command: 'set',
      speed: '60%',
      fanIndex: 0,
    });
    expectParsed(['set', '3000', '--fixed'], {
      command: 'set',
      speed: '3000',
      fixed: true,
    });
    expectParsed(['min', '--fixed'], {
      command: 'min',
      fixed: true,
    });
    expectParsed(['apply'], { command: 'apply' });
  });

  test('支持 --once / --no-save 与 persist [status|install|sync|uninstall]', () => {
    expectParsed(['set', '50%', '--once'], {
      command: 'set',
      speed: '50%',
      once: true,
    });
    expectParsed(['max', '--no-save'], { command: 'max', once: true });
    expectParsed(['persist'], { command: 'persist', persistAction: 'status' });
    expectParsed(['persist', 'install', '--json'], {
      command: 'persist',
      persistAction: 'install',
      json: true,
    });
    expectParsed(['persist', 'sync', '--json'], {
      command: 'persist',
      persistAction: 'sync',
      json: true,
    });
    expectParsed(['persist', 'uninstall'], {
      command: 'persist',
      persistAction: 'uninstall',
    });
  });

  test('支持 -w / --watch 缺省间隔、s 单位后缀与自定义秒数', () => {
    expectParsed(['status', '-w'], { watchSeconds: 1 });
    expectParsed(['status', '-w', '1s'], { watchSeconds: 1 });
    expectParsed(['status', '--watch=0.5s'], { watchSeconds: 0.5 });
    expectParsed(['status', '--watch=0.5'], { watchSeconds: 0.5 });
    expectParsed(['-w', '2'], { watchSeconds: 2 });
  });

  test('支持前置 --lang / --json 透传到 update 与 lang 子命令', () => {
    expect(parseArgs(['update', '--check'])).toEqual({
      ok: true,
      options: {
        command: 'update',
        fixed: false,
        once: false,
        json: false,
        updateArgs: ['--check'],
        help: false,
        version: false,
      },
    });
    expect(parseArgs(['--lang', 'en', 'update', '--check', '--json'])).toEqual({
      ok: true,
      options: {
        command: 'update',
        fixed: false,
        once: false,
        json: true,
        lang: 'en',
        updateArgs: ['--lang', 'en', '--check'],
        help: false,
        version: false,
      },
    });
    expect(parseArgs(['--lang=en', 'lang', '--json'])).toEqual({
      ok: true,
      options: {
        command: 'lang',
        fixed: false,
        once: false,
        json: true,
        lang: 'en',
        langArgs: ['--lang', 'en'],
        help: false,
        version: false,
      },
    });
    expect(parseArgs(['-V']).ok && parseArgs(['-V'])).toMatchObject({
      options: { version: true },
    });
    expect(parseArgs(['-h']).ok && parseArgs(['-h'])).toMatchObject({
      options: { help: true },
    });
    expect(parseArgs(['-h', 'update'])).toMatchObject({
      ok: true,
      options: { command: 'update', updateArgs: ['--help'] },
    });
    expect(parseArgs(['status', 'update', '-h']).ok).toBe(false);
    expect(parseArgs(['--once', 'update', '--help']).ok).toBe(false);
    expect(parseArgs(['update', '--unknown', '--version'])).toMatchObject({
      ok: true,
      options: {
        command: 'update',
        version: false,
        updateArgs: ['--unknown', '--version'],
      },
    });
    expect(parseArgs(['lang', '--version'])).toMatchObject({
      ok: true,
      options: { command: 'lang', version: true },
    });
    expect(parseArgs(['update', '-V'])).toMatchObject({
      ok: true,
      options: { command: 'update', version: true },
    });
    expect(parseArgs(['lang', '--', '--version'])).toMatchObject({
      ok: true,
      options: { command: 'lang', version: false },
    });
    // R4-B08: 子命令后置 --lang 正确吸收, 不破坏 --version 契约亦不误报多余参数
    expect(
      parseArgs(['update', '--version', '--lang', 'en', '--json']),
    ).toMatchObject({
      ok: true,
      options: { command: 'update', version: true, lang: 'en', json: true },
    });
    expect(
      parseArgs(['lang', '--version', '--lang', 'en', '--json']),
    ).toMatchObject({
      ok: true,
      options: { command: 'lang', version: true, lang: 'en', json: true },
    });
    expect(
      parseArgs(['--version', 'update', '--lang', 'en', '--json']),
    ).toMatchObject({
      ok: true,
      options: { command: 'update', version: true, lang: 'en', json: true },
    });
  });
});

describe('parseArgs 错误拦截', () => {
  test('对新手高频误输入给出指向正确子命令的提示', () => {
    const stop = parseArgs(['stop']);
    expect(stop.ok).toBe(false);
    if (!stop.ok) expect(stop.message).toContain('fan auto');

    const full = parseArgs(['full']);
    expect(full.ok).toBe(false);
    if (!full.ok) expect(full.message).toContain('fan max');

    const pct = parseArgs(['60%']);
    expect(pct.ok).toBe(false);
    if (!pct.ok) expect(pct.message).toContain('fan set 60%');

    const enStop = parseArgs(['reset'], 'en');
    expect(enStop.ok).toBe(false);
    if (!enStop.ok) expect(enStop.message).toContain('fan auto');
  });

  test('拒绝缺失转速、未知选项、无效组合 (--once / --fan / --watch / persist) 与非首位置 update', () => {
    expect(parseArgs(['set']).ok).toBe(false);
    expect(parseArgs(['max', '-w']).ok).toBe(false);
    expect(parseArgs(['max', '--fixed']).ok).toBe(false);
    expect(parseArgs(['auto', '--fixed']).ok).toBe(false);
    expect(parseArgs(['status', '--fixed']).ok).toBe(false);
    expect(parseArgs(['status', '--once']).ok).toBe(false);
    expect(parseArgs(['apply', '--no-save']).ok).toBe(false);
    expect(parseArgs(['apply', '--fan', '0']).ok).toBe(false);
    expect(parseArgs(['persist', '--fan', '0']).ok).toBe(false);
    expect(parseArgs(['persist', 'bogus']).ok).toBe(false);
    expect(parseArgs(['--fan', 'abc']).ok).toBe(false);
    expect(parseArgs(['--unknown']).ok).toBe(false);
    expect(parseArgs(['status', 'update']).ok).toBe(false);

    const badWatchZero = parseArgs(['status', '-w', '0']);
    const badWatchEqZero = parseArgs(['status', '--watch=0']);
    const badWatchNeg = parseArgs(['status', '-w', '-1']);
    const badWatchHuge = parseArgs(['status', '-w', '1e20']);
    expect(badWatchZero).toEqual(badWatchEqZero);
    expect(badWatchZero.ok).toBe(false);
    expect(badWatchNeg.ok).toBe(false);
    expect(badWatchHuge.ok).toBe(false);

    // 负数转速参数应作为 speed 交给转速校验, 而非误报未知选项
    expectParsed(['set', '-100'], { command: 'set', speed: '-100' });

    // POSIX -- 结束符将后续参数按位置参数解析, 且 -w / --watch= 非法间隔提示统一
    expectParsed(['set', '--', '3000'], { command: 'set', speed: '3000' });
    expectParsed(['set', '--', '-100'], { command: 'set', speed: '-100' });
    const badWatchShort = parseArgs(['status', '-w', '500ms']);
    const badWatchEq = parseArgs(['status', '--watch=500ms']);
    expect(badWatchShort).toEqual(badWatchEq);
    expect(badWatchShort.ok).toBe(false);
    if (!badWatchShort.ok) {
      expect(badWatchShort.message).toContain('0.1');
    }
    expectParsed(['status', '-w', '--'], {
      command: 'status',
      watchSeconds: 1,
    });
    expect(parseArgs(['status', '-w', '--', 'extra']).ok).toBe(false);
    const badPreWatch = parseArgs(['-w', 'abc']);
    expect(badPreWatch.ok).toBe(false);
    if (!badPreWatch.ok) {
      expect(badPreWatch.message).toContain('0.1');
    }
    const statusWatchUnknownOpt = parseArgs(['status', '-w', '--foo']);
    expect(statusWatchUnknownOpt.ok).toBe(false);
    if (!statusWatchUnknownOpt.ok) {
      expect(statusWatchUnknownOpt.message).toContain('--foo');
      expect(statusWatchUnknownOpt.message).not.toContain('0.1');
    }
    const fanMissingHelp = parseArgs(['status', '--fan', '--help'], 'en');
    expect(fanMissingHelp.ok).toBe(false);
    if (!fanMissingHelp.ok) {
      expect(fanMissingHelp.message).toContain('requires a fan index');
    }
    const fanNegIndex = parseArgs(['status', '--fan', '-1'], 'en');
    expect(fanNegIndex.ok).toBe(false);
    if (!fanNegIndex.ok) {
      expect(fanNegIndex.message).toContain('Invalid fan index: -1');
    }
  });
});
