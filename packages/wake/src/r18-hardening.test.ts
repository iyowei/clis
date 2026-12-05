import { describe, expect, test } from 'bun:test';

import {
  checkWakeAncestorsSafe,
  resolveSafeWakeFilePath,
} from './config-path.ts';
import { parseArpTableOutput } from './network.ts';

describe('R18 wake 设备路径守卫与 Linux net-tools ARP 解析', () => {
  test('R18-NB01: 显式配置路径拦截 Win32 设备命名空间前缀 (\\\\.\\ / \\\\?\\ / //?/)', () => {
    for (const bad of [
      '\\\\.\\CON',
      '\\\\?\\C:\\cfg.json',
      '//?/C:/cfg.json',
    ]) {
      expect(() =>
        resolveSafeWakeFilePath(bad, 'win32', 'CONFIG_READ_FAILED', 'en'),
      ).toThrow(/Win32 device namespace/);
      expect(() =>
        checkWakeAncestorsSafe(bad, 'win32', 'CONFIG_READ_FAILED', 'en'),
      ).toThrow(/Win32 device namespace/);
    }
  });

  test('R18-NB10: parseArpTableOutput 兼容 Linux net-tools arp -an ([ether] 与 PERM 标志)', () => {
    const sample = [
      '? (192.168.1.10) at 00:11:22:33:44:55 [ether] on eth0',
      'nas.local (192.168.1.20) at aa:bb:cc:dd:ee:ff [ether] PERM on enp3s0',
      '? (192.168.1.30) at <incomplete> on eth0',
    ].join('\n');
    const parsed = parseArpTableOutput(sample);
    expect(parsed).toEqual([
      { ip: '192.168.1.10', mac: '00:11:22:33:44:55', iface: 'eth0' },
      { ip: '192.168.1.20', mac: 'aa:bb:cc:dd:ee:ff', iface: 'enp3s0' },
    ]);
  });
});
