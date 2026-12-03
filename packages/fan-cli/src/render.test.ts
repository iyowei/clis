/**
 * `render.ts` 单元测试: 着色与降级纯文本一致性、64 列等宽仪表对齐、auto 隐藏残留目标值、持久化与守护提示及 JSON 输出。
 */
import { describe, expect, test } from 'bun:test';

import {
  FanError,
  type FanStatusReport,
  type PersistDaemonStatus,
  formatSystemErrorDetail,
} from '@iyowei/fan';

import {
  formatCliErrorBlock,
  formatCliErrorLine,
  formatDaemonElevateNotice,
  localizeFanError,
  resolveFanErrorHint,
} from './cli-errors.ts';
import {
  BAR_BLOCK,
  displayWidth,
  renderPersistStatus,
  renderReport,
  renderWatchLine,
} from './render.ts';

const SAMPLE_REPORT: FanStatusReport = {
  fans: [
    {
      index: 0,
      actualRpm: 6250,
      targetRpm: 6250,
      minRpm: 1350,
      maxRpm: 6250,
      mode: 'manual',
      percent: 100,
    },
    {
      index: 1,
      actualRpm: 5992,
      targetRpm: 6000,
      minRpm: 1350,
      maxRpm: 6750,
      mode: 'auto',
      percent: 86,
    },
  ],
  macsFanControlRunning: true,
  warnings: [
    {
      code: 'MACS_FAN_CONTROL_RUNNING',
      message: 'Macs Fan Control running',
    },
  ],
};

const ANSI_CSI_RE = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*m`, 'g');

function stripAnsi(text: string): string {
  return text.replace(ANSI_CSI_RE, '');
}

describe('renderReport & renderPersistStatus & renderWatchLine', () => {
  test('color=false 零 ANSI、与 stripAnsi(color=true) 逐字等价且仪表列宽对齐 66 列', () => {
    const plain = renderReport(SAMPLE_REPORT, {
      color: false,
      json: false,
      title: '风扇状态',
    });
    const colored = renderReport(SAMPLE_REPORT, {
      color: true,
      json: false,
      title: '风扇状态',
    });

    expect(plain).not.toContain('\u001B');
    expect(plain).toContain(`${BAR_BLOCK} FAN`);
    expect(plain).toContain('手动 6250 RPM');
    expect(plain).toContain('◼◼◼◼◼◼◼◼◼◼◼◼');
    // auto 模式下显示「自动温控」, 不再打印残留的旧 targetRpm=6000 误导用户
    expect(plain).toContain('自动温控');
    expect(plain).not.toContain('手动 6000 RPM');
    expect(plain).toContain('Macs Fan Control running');
    expect(stripAnsi(colored)).toBe(plain);

    // 刚从 0 RPM 设定手动目标尚未破零起转时显示「起转中」与「目标 XXXX RPM」, 爬升途中显示「提速 XXXX RPM」
    const starting = renderReport(
      {
        fans: [
          {
            index: 0,
            actualRpm: 0,
            targetRpm: 2820,
            minRpm: 1350,
            maxRpm: 6250,
            mode: 'manual',
            percent: 0,
          },
          {
            index: 1,
            actualRpm: 1600,
            targetRpm: 2970,
            minRpm: 1350,
            maxRpm: 6750,
            mode: 'manual',
            percent: 4.6,
          },
          {
            index: 2,
            actualRpm: 6859,
            targetRpm: 6800,
            minRpm: 2317,
            maxRpm: 6800,
            mode: 'manual',
            percent: 100,
          },
        ],
        macsFanControlRunning: false,
        warnings: [],
      },
      { color: false, json: false, title: '已设定手动转速' },
    );
    expect(starting).toContain('起转中');
    expect(starting).toContain('目标 2820 RPM');
    expect(starting).toContain('▪▪▪▪▪▪▪▪▪▪▪▪');
    expect(starting).toContain('提速 2970 RPM');
    // 满速 100% 电机惯性微过冲 (6859 > 6800) 时应稳态显示「手动 6800 RPM」而非「降速 6800 RPM」
    expect(starting).toContain('手动 6800 RPM');
    expect(starting).not.toContain('降速 6800 RPM');
    for (const line of starting
      .split('\n')
      .filter((l) => l.startsWith('  Fan '))) {
      expect(displayWidth(line)).toBe(66);
    }

    // 标题行与每条 Fan 行的总显示宽度均严格等于 66 列 (2 缩进 + 64 面板宽), 零横线且绝不断行
    const bodyLines = plain
      .split('\n')
      .filter((l) => l.includes(`${BAR_BLOCK} FAN`) || l.startsWith('  Fan '));
    expect(bodyLines.length).toBe(3);
    for (const line of bodyLines) {
      expect(displayWidth(line)).toBe(66);
    }
  });

  test('展示 didPersist 手动/自动回执、守护同步与 --once 临时生效提示', () => {
    const saved = renderReport(
      {
        ...SAMPLE_REPORT,
        didPersist: true,
        daemonAction: 'updated',
        persisted: {
          version: 1,
          updatedAt: '2026-11-25T00:00:00.000Z',
          fans: { '0': { mode: 'manual', kind: 'percent', value: 30 } },
        },
      },
      { color: false, json: false },
    );
    expect(saved).toContain('已记住预设 (30%) · 合盖停转 / 唤醒恢复');
    expect(saved).toContain('已同步更新后台守护 (com.iyowei.fan)');
    for (const line of saved.split('\n')) {
      expect(displayWidth(line)).toBeLessThanOrEqual(72);
    }

    const savedMixed = renderReport(
      {
        ...SAMPLE_REPORT,
        didPersist: true,
        persisted: {
          version: 1,
          updatedAt: '2026-11-25T00:00:00.000Z',
          fans: {
            '0': { mode: 'manual', kind: 'percent', value: 60 },
            '1': { mode: 'auto' },
          },
        },
      },
      { color: false, json: false },
    );
    expect(savedMixed).toContain('已记住预设 (Fan 0: 60% · Fan 1: 自动)');

    const savedAuto = renderReport(
      {
        ...SAMPLE_REPORT,
        didPersist: true,
        persisted: {
          version: 1,
          updatedAt: '2026-11-25T00:00:00.000Z',
          fans: { '0': { mode: 'auto' }, '1': { mode: 'auto' } },
        },
      },
      { color: false, json: false },
    );
    expect(savedAuto).toContain('已保存为系统自动温控');
    expect(savedAuto).not.toContain('F0 auto');

    const once = renderReport(
      { ...SAMPLE_REPORT, didPersist: false },
      { color: false, json: false },
    );
    expect(once).toContain('仅本次生效 (--once)');
  });
});

describe('renderPersistStatus、告警本地化与 watch 行', () => {
  test('renderPersistStatus 支持纯文本、着色等价与 JSON', () => {
    const status: PersistDaemonStatus = {
      installed: true,
      running: true,
      label: 'com.iyowei.fan',
      plistPath: '/Library/LaunchDaemons/com.iyowei.fan.plist',
      daemonScriptPath: '/Library/Application Support/iyowei-fan/fan-daemon.py',
      statePath: '/Library/Application Support/iyowei-fan/state.json',
      logPath: '/var/log/iyowei-fan.log',
      state: {
        version: 1,
        updatedAt: '2026-11-25T00:00:00.000Z',
        fans: { '0': { mode: 'manual', kind: 'percent', value: 30 } },
      },
    };
    const plain = renderPersistStatus(status, { color: false, json: false });
    const colored = renderPersistStatus(status, { color: true, json: false });
    expect(stripAnsi(colored)).toBe(plain);
    expect(plain).toContain('已安装 · 运行中');
    expect(plain).toContain('30%');
    expect(
      JSON.parse(renderPersistStatus(status, { color: false, json: true })),
    ).toEqual(status);

    const corruptStatus: PersistDaemonStatus = {
      ...status,
      state: null,
      stateError:
        '持久化状态文件损坏: /Library/Application Support/iyowei-fan/state.json',
    };
    const corruptZh = renderPersistStatus(corruptStatus, {
      color: false,
      json: false,
      locale: 'zh',
    });
    const corruptEn = renderPersistStatus(corruptStatus, {
      color: false,
      json: false,
      locale: 'en',
    });
    expect(corruptZh).toContain('状态文件损坏/不可读');
    expect(corruptZh).toContain('状态文件异常');
    expect(corruptEn).toContain('Corrupted / unreadable');
    expect(corruptEn).toContain('State file error');

    const withIpc: PersistDaemonStatus = {
      ...status,
      socketPath: '/Library/Application Support/iyowei-fan/fan.sock',
      ipcReady: true,
    };
    const ipcZhPlain = renderPersistStatus(withIpc, {
      color: false,
      json: false,
      locale: 'zh',
    });
    const ipcZhColor = renderPersistStatus(withIpc, {
      color: true,
      json: false,
      locale: 'zh',
    });
    expect(stripAnsi(ipcZhColor)).toBe(ipcZhPlain);
    expect(ipcZhPlain).toContain('本地通道');
    expect(ipcZhPlain).toContain('就绪 (免 sudo 写入)');
    expect(ipcZhPlain).toContain('fan.sock');

    const ipcEnPlain = renderPersistStatus(
      { ...withIpc, ipcReady: false },
      { color: false, json: false, locale: 'en' },
    );
    expect(ipcEnPlain).toContain('Local IPC');
    expect(ipcEnPlain).toContain('Inactive');
  });

  test('STATE_CORRUPT 与 EXTERNAL_AUTO_OVERRIDE 告警支持中英文渲染且列宽受控', () => {
    const withCorruptZh = {
      ...SAMPLE_REPORT,
      warnings: [
        {
          code: 'STATE_CORRUPT' as const,
          message: '持久化状态文件损坏 (非合法 JSON)',
        },
        {
          code: 'EXTERNAL_AUTO_OVERRIDE' as const,
          message: '手动转速已被切回自动温控 (请检查合盖状态或其他温控软件)',
        },
      ],
    };
    const withCorruptEn = {
      ...SAMPLE_REPORT,
      warnings: [
        {
          code: 'STATE_CORRUPT' as const,
          message: 'Persisted state file is corrupted (invalid JSON)',
        },
        {
          code: 'EXTERNAL_AUTO_OVERRIDE' as const,
          message: 'Manual speed was reverted to auto (check lid or fan apps)',
        },
      ],
    };
    const zhOut = renderReport(withCorruptZh, {
      color: false,
      json: false,
      locale: 'zh',
    });
    const enOut = renderReport(withCorruptEn, {
      color: false,
      json: false,
      locale: 'en',
    });
    expect(zhOut).toContain('持久化状态文件损坏');
    expect(zhOut).toContain('手动转速已被切回自动温控');
    expect(enOut).toContain('Persisted state file is corrupted');
    expect(enOut).toContain('Manual speed was reverted to auto');
    expect(enOut).not.toMatch(/[\u4e00-\u9fff]/);
    for (const line of zhOut.split('\n')) {
      expect(displayWidth(line)).toBeLessThanOrEqual(72);
    }
  });

  test('json 模式输出合法 JSON, watch 行格式正确、展示温度且着色降级一致', () => {
    const withTemp = { ...SAMPLE_REPORT, hotspotTempC: 48.2 };
    const jsonOut = renderReport(withTemp, { color: false, json: true });
    expect(JSON.parse(jsonOut)).toEqual(withTemp);

    const panelZh = renderReport(withTemp, {
      color: false,
      json: false,
      locale: 'zh',
    });
    const panelZhColor = renderReport(withTemp, {
      color: true,
      json: false,
      locale: 'zh',
    });
    const panelEn = renderReport(withTemp, {
      color: false,
      json: false,
      locale: 'en',
    });
    const panelEnColor = renderReport(withTemp, {
      color: true,
      json: false,
      locale: 'en',
    });
    expect(stripAnsi(panelZhColor)).toBe(panelZh);
    expect(stripAnsi(panelEnColor)).toBe(panelEn);
    // 温度收进页眉右侧, 底部回执区不再混入核心温度行
    expect(panelZh).toContain('核心 48.2°C · AppleSMC');
    expect(panelZh).not.toContain('核心温度');
    expect(panelEn).toContain('SoC 48.2°C · AppleSMC');
    expect(panelEn).not.toContain('SoC Temp');
    // 三档温区着色 (<65 绿 32 / 65-82 黄 33 / >=82 红 1;31)
    expect(panelZhColor).toContain('\u001B[32m48.2°C\u001B[0m');
    expect(
      renderReport(
        { ...SAMPLE_REPORT, hotspotTempC: 72.5 },
        { color: true, json: false, locale: 'zh' },
      ),
    ).toContain('\u001B[33m72.5°C\u001B[0m');
    expect(
      renderReport(
        { ...SAMPLE_REPORT, hotspotTempC: 88.0 },
        { color: true, json: false, locale: 'zh' },
      ),
    ).toContain('\u001B[1;31m88.0°C\u001B[0m');
    // 附带温度页眉不破坏原有 66 列 (中) / 69 列 (英) 标题和 Fan 行对齐
    for (const line of panelZh
      .split('\n')
      .filter(
        (l) => l.includes(`${BAR_BLOCK} FAN`) || l.startsWith('  Fan '),
      )) {
      expect(displayWidth(line)).toBe(66);
    }
    for (const line of panelEn
      .split('\n')
      .filter(
        (l) => l.includes(`${BAR_BLOCK} FAN`) || l.startsWith('  Fan '),
      )) {
      expect(displayWidth(line)).toBe(69);
    }

    const wPlain = renderWatchLine(withTemp, '13:45:00', false);
    const wColor = renderWatchLine(withTemp, '13:45:00', true);
    expect(stripAnsi(wColor)).toBe(wPlain);
    expect(wPlain).toContain('13:45:00');
    expect(wPlain).toContain('F0 6250 RPM');
    expect(wPlain).toContain('手动 6250');
    expect(wPlain).toContain('(自动)');
    expect(wPlain).toContain('48°C');
  });
});

describe('formatCliErrorBlock 与守护迁移渲染', () => {
  test('formatCliErrorLine / formatCliErrorBlock / 守护迁移与 DAEMON_SYNC_FAILED 优雅渲染', () => {
    expect(formatCliErrorLine('参数无效', true)).toBe(
      '  \u001B[1;31m✗\u001B[0m 参数无效',
    );
    expect(formatCliErrorLine('参数无效', false)).toBe('参数无效');
    expect(
      stripAnsi(formatCliErrorBlock('同步失败', true, '运行 fan persist sync')),
    ).toBe('\n  ✗ 同步失败\n    → 运行 fan persist sync\n');
    expect(formatDaemonElevateNotice('migrate-legacy', 'zh', false)).toContain(
      '迁移至原生服务',
    );
    expect(formatDaemonElevateNotice('migrate-legacy', 'en', false)).toContain(
      'Upgrading legacy Python daemon',
    );

    const detailZh = formatSystemErrorDetail(
      'Bootstrap failed: 5: Input/output error',
      'zh',
    );
    const detailEn = formatSystemErrorDetail(
      'Bootstrap failed: 5: Input/output error',
      'en',
    );
    const migrated = renderReport(
      {
        ...SAMPLE_REPORT,
        daemonAction: 'updated',
        daemonMigratedFromLegacy: true,
        warnings: [
          {
            code: 'DAEMON_SYNC_FAILED',
            message: `后台守护暂未完成版本同步 (${detailZh})`,
            detail: detailZh,
          },
        ],
      },
      { color: false, json: false, locale: 'zh' },
    );
    expect(migrated).toContain('已无损迁移后台守护至原生服务');
    expect(migrated).toContain('错误码 5');
    expect(migrated).toContain('→ 运行 fan persist sync 重新同步');

    const err5Zh = new FanError(
      'DAEMON_FAILED',
      `硬件与持久化配置已更新, 但后台守护同步失败: ${detailZh}`,
      { details: { reason: 'daemon_sync_failed', detail: detailZh } },
    );
    const err5En = new FanError(
      'DAEMON_FAILED',
      `Hardware & saved state updated, but background daemon sync failed: ${detailEn}`,
      { details: { reason: 'daemon_sync_failed', detail: detailEn } },
    );
    expect(localizeFanError(err5Zh, 'zh')).toContain('错误码 5');
    expect(localizeFanError(err5En, 'en')).toContain('code 5');
    expect(localizeFanError(err5En, 'en')).not.toMatch(/[\u4e00-\u9fff]/);
    expect(resolveFanErrorHint(err5Zh, 'zh')).toContain('fan persist sync');
    expect(resolveFanErrorHint(err5En, 'en')).toContain('fan persist sync');
  });
});
