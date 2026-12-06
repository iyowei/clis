import { describe, expect, test } from 'bun:test';

import { parseArgs, resolveDozeValueFlags } from './args.ts';

describe('@iyowei/doze-cli 参数解析', () => {
  test('支持免配置 SSH 目标、user@host 与常用选项', () => {
    const r1 = parseArgs(['win', '--hibernate', '--delay', '5', '--no-wait']);
    expect(r1.ok).toBe(true);
    if (r1.ok) {
      expect(r1.options.command).toBe('doze');
      expect(r1.options.target).toBe('win');
      expect(r1.options.hibernate).toBe(true);
      expect(r1.options.delayMs).toBe(5_000);
      expect(r1.options.wait).toBe(false);
    }

    const r2 = parseArgs([
      'admin@192.168.1.50',
      '-o',
      'win',
      '-t',
      '45',
      '--ssh-timeout=15',
      '--dry-run',
      '--json',
    ]);
    expect(r2.ok).toBe(true);
    if (r2.ok) {
      expect(r2.options.target).toBe('admin@192.168.1.50');
      expect(r2.options.os).toBe('windows');
      expect(r2.options.waitTimeoutMs).toBe(45_000);
      expect(r2.options.sshTimeoutMs).toBe(15_000);
      expect(r2.options.dryRun).toBe(true);
      expect(r2.options.json).toBe(true);
    }
  });

  test('支持 list / doctor / init / lang / update / uninstall 与 -- 消歧', () => {
    const rList = parseArgs(['list', '--json']);
    expect(rList.ok && rList.options.command === 'list').toBe(true);

    const rDoc = parseArgs(['doctor', 'win', '--os', 'windows']);
    expect(
      rDoc.ok &&
        rDoc.options.command === 'doctor' &&
        rDoc.options.target === 'win',
    ).toBe(true);

    const rInit = parseArgs([
      'init',
      '--name',
      'win',
      '--ssh',
      'admin@192.168.1.50',
      '--os',
      'windows',
      '--default',
      '-y',
    ]);
    expect(rInit.ok).toBe(true);
    if (rInit.ok) {
      expect(rInit.options.command).toBe('init');
      expect(rInit.options.name).toBe('win');
      expect(rInit.options.ssh).toBe('admin@192.168.1.50');
      expect(rInit.options.setDefault).toBe(true);
      expect(rInit.options.yes).toBe(true);
    }

    const rDash = parseArgs(['--', 'list']);
    expect(
      rDash.ok &&
        rDash.options.command === 'doze' &&
        rDash.options.target === 'list',
    ).toBe(true);

    const rLang = parseArgs(['--json', 'lang', 'en']);
    expect(
      rLang.ok && rLang.options.command === 'lang' && rLang.options.json,
    ).toBe(true);
  });

  test('拦截未知旗标、非法范围与子命令互斥参数', () => {
    expect(parseArgs(['--unknown']).ok).toBe(false);
    expect(parseArgs(['win', '--delay', '999']).ok).toBe(false);
    expect(parseArgs(['win', '--timeout', '0']).ok).toBe(false);
    expect(parseArgs(['win', '--ssh-timeout', '1']).ok).toBe(false);
    expect(parseArgs(['win', '--dry-run=1']).ok).toBe(false);
    expect(parseArgs(['list', 'win']).ok).toBe(false);
    expect(parseArgs(['list', '--hibernate', '--version']).ok).toBe(false);
    expect(parseArgs(['doctor', '--hibernate']).ok).toBe(false);
    expect(parseArgs(['doctor', '--hibernate', '--help']).ok).toBe(false);
    expect(parseArgs(['win', '--name', 'foo']).ok).toBe(false);
    expect(parseArgs(['init', '--dry-run']).ok).toBe(false);
    expect(resolveDozeValueFlags(['--os', 'win']).has('--os')).toBe(true);
  });
});
