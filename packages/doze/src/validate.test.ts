import { describe, expect, test } from 'bun:test';

import { sanitizeLine } from './display.ts';
import { isDozeError } from './errors.ts';
import {
  validateDelayMs,
  validateOsPreference,
  validatePort,
  validateSafeHost,
  validateSafeSshTarget,
  validateTargetName,
} from './validate.ts';

describe('@iyowei/doze 输入校验与输出净化', () => {
  test('validateTargetName 接受合法别名并拒绝空白或特殊符号', () => {
    expect(validateTargetName('  win-01.lan ')).toBe('win-01.lan');
    expect(() => validateTargetName('')).toThrow();
    expect(() => validateTargetName('-evil')).toThrow();
    expect(() => validateTargetName('a b')).toThrow();
    expect(() => validateTargetName('a'.repeat(65))).toThrow();
  });

  test('validateSafeSshTarget 接受别名与 user@host, 拦截前导横线与注入字符', () => {
    expect(validateSafeSshTarget('win')).toBe('win');
    expect(validateSafeSshTarget('admin@192.168.1.50')).toBe(
      'admin@192.168.1.50',
    );
    for (const bad of [
      '',
      '-oProxyCommand=id',
      'user@-host',
      '@host',
      'user@',
      'a@b@c',
      'win;id',
      'win$(id)',
      'win\nid',
      'win host',
    ]) {
      expect(() => validateSafeSshTarget(bad)).toThrow();
    }
    try {
      validateSafeSshTarget('-bad', 'en');
    } catch (err) {
      expect(isDozeError(err)).toBe(true);
      if (isDozeError(err)) {
        expect(err.code).toBe('INVALID_SSH_TARGET');
        expect(/[\u4e00-\u9fff]/.test(err.message)).toBe(false);
      }
    }
  });

  test('validateSafeHost 与 validatePort 守住网络端点边界', () => {
    expect(validateSafeHost('192.168.1.10')).toBe('192.168.1.10');
    expect(() => validateSafeHost('-oProxy=1')).toThrow();
    expect(() => validateSafeHost('host;rm')).toThrow();
    expect(validatePort(undefined, 22)).toBe(22);
    expect(validatePort('2222', 22)).toBe(2222);
    expect(() => validatePort(0)).toThrow();
    expect(() => validatePort(70000)).toThrow();
    expect(() => validatePort('abc')).toThrow();
  });

  test('validateOsPreference 规范化主流系统与常见简写', () => {
    expect(validateOsPreference('auto')).toBe('auto');
    expect(validateOsPreference('Windows')).toBe('windows');
    expect(validateOsPreference('win')).toBe('windows');
    expect(validateOsPreference('win32')).toBe('windows');
    expect(validateOsPreference('linux')).toBe('linux');
    expect(validateOsPreference('mac')).toBe('macos');
    expect(validateOsPreference('darwin')).toBe('macos');
    expect(() => validateOsPreference('freebsd')).toThrow();
  });

  test('validateDelayMs 限制在 0..600000 毫秒', () => {
    expect(validateDelayMs(0)).toBe(0);
    expect(validateDelayMs(1500.4)).toBe(1500);
    expect(validateDelayMs(600_000)).toBe(600_000);
    expect(() => validateDelayMs(-1)).toThrow();
    expect(() => validateDelayMs(600_001)).toThrow();
    expect(() => validateDelayMs(Number.NaN)).toThrow();
  });

  test('sanitizeLine 剥离 ANSI / OSC 与控制字符并截断超长行', () => {
    const raw = '\u001b[31merr\u001b[0m\u001b]0;title\u0007\nline2';
    expect(sanitizeLine(raw)).toBe('err line2');
    expect(sanitizeLine('x'.repeat(200), 20)).toBe(`${'x'.repeat(19)}…`);
  });
});
