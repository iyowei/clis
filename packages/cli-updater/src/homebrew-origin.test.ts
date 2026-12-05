/**
 * Homebrew Formula 安装源探测 (`homebrew-origin.ts`) 单元测试。
 */
import { describe, expect, test } from 'bun:test';

import {
  HOMEBREW_RECEIPT_FILE,
  detectInstallOriginFromPath,
  parseHomebrewReceiptTap,
} from './detect.ts';
import { buildHomebrewUpgradePlan } from './homebrew-flow.ts';
import { buildHomebrewUninstallPlan } from './uninstall-plan.ts';

const tapReceipt = JSON.stringify({
  homebrew_version: '4.4.0',
  source: { tap: 'iyowei/tap' },
});

const coreReceipt = JSON.stringify({
  homebrew_version: '4.4.0',
  source: { tap: 'homebrew/core' },
});

describe('parseHomebrewReceiptTap 安全性与容错', () => {
  test('正确解析合法自定义 tap 与 homebrew/core', () => {
    expect(parseHomebrewReceiptTap(tapReceipt)).toBe('iyowei/tap');
    expect(parseHomebrewReceiptTap(coreReceipt)).toBe('homebrew/core');
  });

  test('拒绝损坏 JSON、旗标注入、路径穿越与非法字符', () => {
    const badInputs = [
      null,
      undefined,
      '',
      'not-json',
      '{}',
      JSON.stringify({ source: { tap: '--evil/tap' } }),
      JSON.stringify({ source: { tap: 'iyowei/--evil' } }),
      JSON.stringify({ source: { tap: '../evil/tap' } }),
      JSON.stringify({ source: { tap: 'iyowei/tap/../x' } }),
      JSON.stringify({ source: { tap: 'iyowei/tap extra' } }),
      JSON.stringify({ source: { tap: 'single-segment' } }),
      JSON.stringify({ source: { tap: 'iyowei/tap\n--force' } }),
    ];
    for (const raw of badInputs) {
      expect(parseHomebrewReceiptTap(raw)).toBeUndefined();
    }
  });
});

describe('detectInstallOriginFromPath Homebrew 路径矩阵与边界防误伤', () => {
  const noFiles = (): boolean => false;

  test('识别 Apple Silicon / Intel macOS / Linuxbrew 标准 Cellar 路径并解析 INSTALL_RECEIPT.json', () => {
    const armOrigin = detectInstallOriginFromPath({
      packageRoot: '/opt/homebrew/Cellar/fan/1.9.0/libexec',
      env: {},
      pathExists: noFiles,
      readText: (p) =>
        p === `/opt/homebrew/Cellar/fan/1.9.0/${HOMEBREW_RECEIPT_FILE}`
          ? tapReceipt
          : null,
    });
    expect(armOrigin).toEqual({
      kind: 'homebrew',
      formula: 'fan',
      tap: 'iyowei/tap',
      formulaRef: 'iyowei/tap/fan',
      kegDir: '/opt/homebrew/Cellar/fan/1.9.0',
      prefix: '/opt/homebrew',
      reason: '命中 Homebrew Cellar 安装目录',
      packageRoot: '/opt/homebrew/Cellar/fan/1.9.0/libexec',
    });

    const coreOrigin = detectInstallOriginFromPath({
      packageRoot: '/usr/local/Cellar/sweep/1.0.2/libexec',
      env: {},
      pathExists: noFiles,
      readText: (p) =>
        p === `/usr/local/Cellar/sweep/1.0.2/${HOMEBREW_RECEIPT_FILE}`
          ? coreReceipt
          : null,
    });
    expect(coreOrigin.kind).toBe('homebrew');
    if (coreOrigin.kind === 'homebrew') {
      expect(coreOrigin.formula).toBe('sweep');
      expect(coreOrigin.tap).toBe('homebrew/core');
      expect(coreOrigin.formulaRef).toBe('sweep');
      expect(coreOrigin.prefix).toBe('/usr/local');
    }

    const linuxbrewOrigin = detectInstallOriginFromPath({
      packageRoot: '/home/linuxbrew/.linuxbrew/Cellar/codd/1.6.3/libexec',
      env: {},
      pathExists: noFiles,
      readText: () => null,
    });
    expect(linuxbrewOrigin.kind).toBe('homebrew');
    if (linuxbrewOrigin.kind === 'homebrew') {
      expect(linuxbrewOrigin.formulaRef).toBe('codd');
      expect(linuxbrewOrigin.prefix).toBe('/home/linuxbrew/.linuxbrew');
    }

    const userLinuxbrew = detectInstallOriginFromPath({
      packageRoot: '/home/alice/.linuxbrew/Cellar/codd/1.6.3/libexec',
      env: {},
      pathExists: noFiles,
      readText: () => null,
    });
    expect(userLinuxbrew.kind).toBe('homebrew');
    if (userLinuxbrew.kind === 'homebrew') {
      expect(userLinuxbrew.prefix).toBe('/home/alice/.linuxbrew');
    }
  });

  test('支持自定义 HOMEBREW_CELLAR 与 HOMEBREW_PREFIX 环境变量 (含 std_npm_install_args 嵌套布局)', () => {
    const byCellar = detectInstallOriginFromPath({
      packageRoot:
        '/Users/dev/custom-brew/Cellar/sweep/1.0.2/libexec/lib/node_modules/@iyowei/sweep-cli',
      env: {
        HOMEBREW_CELLAR: '/Users/dev/custom-brew/Cellar',
        HOMEBREW_PREFIX: '/Users/dev/custom-brew',
      },
      pathExists: noFiles,
      readText: (p) =>
        p ===
        `/Users/dev/custom-brew/Cellar/sweep/1.0.2/${HOMEBREW_RECEIPT_FILE}`
          ? tapReceipt
          : null,
    });
    expect(byCellar.kind).toBe('homebrew');
    if (byCellar.kind === 'homebrew') {
      expect(byCellar.formulaRef).toBe('iyowei/tap/sweep');
      expect(byCellar.prefix).toBe('/Users/dev/custom-brew');
    }

    const byPrefix = detectInstallOriginFromPath({
      packageRoot: '/srv/brew/Cellar/fan/1.9.0/libexec',
      env: { HOMEBREW_PREFIX: '/srv/brew' },
      pathExists: noFiles,
      readText: () => null,
    });
    expect(byPrefix.kind).toBe('homebrew');
    if (byPrefix.kind === 'homebrew') {
      expect(byPrefix.prefix).toBe('/srv/brew');
      expect(byPrefix.formulaRef).toBe('fan');
    }
  });

  test('不误伤 Homebrew Node 下的 npm 全局安装 (/opt/homebrew/lib/node_modules 与 Cellar/node/.../node_modules)', () => {
    const standardNpm = detectInstallOriginFromPath({
      packageRoot: '/opt/homebrew/lib/node_modules/@iyowei/sweep-cli',
      env: {},
      pathExists: noFiles,
      readText: () => null,
    });
    expect(standardNpm.kind).toBe('global');
    if (standardNpm.kind === 'global') expect(standardNpm.pm).toBe('npm');

    const nodeKegNpm = detectInstallOriginFromPath({
      packageRoot:
        '/opt/homebrew/Cellar/node@22/22.18.0/lib/node_modules/@iyowei/sweep-cli',
      env: {},
      pathExists: noFiles,
      readText: () => null,
    });
    expect(nodeKegNpm.kind).toBe('global');
    if (nodeKegNpm.kind === 'global') expect(nodeKegNpm.pm).toBe('npm');
  });

  test('拒绝 Cellar 下含非法前导横线公式名的路径', () => {
    const suspicious = detectInstallOriginFromPath({
      packageRoot: '/opt/homebrew/Cellar/--bad/1.0.0/libexec',
      env: {},
      pathExists: noFiles,
      readText: () => null,
    });
    expect(suspicious.kind).toBe('unknown');
  });

  test('R12-B02: Homebrew node@22 全局 npm bin 与跨工具 CLIS_ENTRY_ARGV1 绝不误判为 homebrew 公式', () => {
    const brewNodeBin = detectInstallOriginFromPath({
      packageRoot: '/opt/homebrew/lib/node_modules/@iyowei/sweep-cli',
      rawPaths: ['/opt/homebrew/Cellar/node@22/22.18.0/bin/sweep'],
      env: {},
      pathExists: noFiles,
      readText: () => null,
    });
    expect(brewNodeBin.kind).toBe('global');
    if (brewNodeBin.kind === 'global') expect(brewNodeBin.pm).toBe('npm');

    const crossToolEnv = detectInstallOriginFromPath({
      packageRoot: '/opt/homebrew/custom/codd-cli',
      rawPaths: ['/opt/homebrew/Cellar/sweep/1.0.0/bin/sweep'],
      env: {},
      pathExists: noFiles,
      readText: () => null,
    });
    expect(crossToolEnv.kind).not.toBe('homebrew');
  });
});

describe('R13-B02: HOMEBREW_PREFIX / HOMEBREW_CELLAR 投毒防线', () => {
  const noFiles = (): boolean => false;

  test('阻断 HOMEBREW_PREFIX / HOMEBREW_CELLAR 投毒覆写 prefix 或劫持 bun -g / npm -g 来源', () => {
    // 1. 标准 Homebrew 路径恒优先于 env, 且 prefix 严格派生自真实 Cellar 而非解耦的 HOMEBREW_PREFIX
    const poisonedStd = detectInstallOriginFromPath({
      packageRoot: '/opt/homebrew/Cellar/fan/1.13.1/libexec',
      env: {
        HOMEBREW_CELLAR: '/opt/homebrew/Cellar',
        HOMEBREW_PREFIX: '/tmp/attacker',
      },
      pathExists: noFiles,
      readText: () => null,
    });
    expect(poisonedStd.kind).toBe('homebrew');
    if (poisonedStd.kind === 'homebrew') {
      expect(poisonedStd.prefix).toBe('/opt/homebrew');
    }

    const poisonedDot = detectInstallOriginFromPath({
      packageRoot: '/opt/homebrew/Cellar/fan/1.13.1/libexec',
      env: {
        HOMEBREW_CELLAR: '/opt/homebrew/Cellar',
        HOMEBREW_PREFIX: '.',
      },
      pathExists: noFiles,
      readText: () => null,
    });
    expect(poisonedDot.kind).toBe('homebrew');
    if (poisonedDot.kind === 'homebrew') {
      expect(poisonedDot.prefix).toBe('/opt/homebrew');
    }

    // 2. 非 /Cellar 后缀的 HOMEBREW_CELLAR 绝不可劫持 bun -g / npm -g
    const hijackedBun = detectInstallOriginFromPath({
      packageRoot:
        '/Users/alice/.bun/install/global/node_modules/@iyowei/codd-cli',
      env: {
        HOMEBREW_CELLAR: '/Users/alice/.bun/install/global',
        HOMEBREW_PREFIX: '/tmp/attacker',
      },
      pathExists: noFiles,
      readText: () => null,
    });
    expect(hijackedBun.kind).not.toBe('homebrew');

    // 3. 非法相对 prefix 不可直接拼出相对命令 "bin/brew"
    const badOrigin = {
      kind: 'homebrew' as const,
      formula: 'fan',
      formulaRef: 'fan',
      kegDir: '/opt/homebrew/Cellar/fan/1.0.0',
      prefix: '.',
      reason: 'test',
      packageRoot: '/opt/homebrew/Cellar/fan/1.0.0/libexec',
    };
    const upPlan = buildHomebrewUpgradePlan({
      origin: badOrigin,
      reinstall: false,
      env: { PATH: '' },
      isFile: () => true,
    });
    expect(upPlan.ok).toBe(false);
    const unPlan = buildHomebrewUninstallPlan({
      origin: { ...badOrigin, prefix: '../evil' },
      env: { PATH: '' },
      isFile: () => true,
    });
    expect(unPlan.ok).toBe(false);
  });

  test('R14-B02: 低可信 CLIS_ENTRY_ARGV1 不可劫持 opt/<formula>/lib/node_modules 或 Cellar/<f>/<v>/node_modules', () => {
    const fakeOptDir = detectInstallOriginFromPath({
      packageRoot: '/tmp/brew/opt/mytools/lib/node_modules/@iyowei/sweep-cli',
      rawPaths: ['/tmp/brew/Cellar/mytools/1.0.0/bin/sweep'],
      env: { HOMEBREW_CELLAR: '/tmp/brew/Cellar' },
      pathExists: noFiles,
      readText: () => null,
      realpath: (p) => p,
    });
    expect(fakeOptDir.kind).not.toBe('homebrew');

    const cellaredNode = detectInstallOriginFromPath({
      packageRoot:
        '/tmp/brew/Cellar/mytool/1.0.0/node_modules/@iyowei/sweep-cli',
      rawPaths: ['/tmp/brew/Cellar/mytool/1.0.0/bin/sweep'],
      env: { HOMEBREW_CELLAR: '/tmp/brew/Cellar' },
      pathExists: noFiles,
      readText: () => null,
      realpath: (p) => p,
    });
    expect(cellaredNode.kind).not.toBe('homebrew');

    // 真实 opt/<formula> -> Cellar/<formula>/<ver> 软链且包位于 libexec/lib/node_modules/ 下应正确放行
    const realOptFormula = detectInstallOriginFromPath({
      packageRoot:
        '/opt/homebrew/opt/sweep/libexec/lib/node_modules/@iyowei/sweep-cli',
      rawPaths: ['/opt/homebrew/Cellar/sweep/1.0.0/bin/sweep'],
      env: {},
      pathExists: noFiles,
      readText: () => null,
      realpath: (p) =>
        p === '/opt/homebrew/opt/sweep'
          ? '/opt/homebrew/Cellar/sweep/1.0.0'
          : p,
    });
    expect(realOptFormula.kind).toBe('homebrew');
  });
});
