/**
 * `site-gate doctor` 7 类环境与可选外部适配器体检报告渲染器 (`render-doctor.ts`)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { paintSgr } from '@iyowei/cli-tty';
import type {
  DoctorAdapterStatus,
  SiteGateDoctorReport,
} from '@iyowei/site-gate';

function p(text: string, code: string, color: boolean): string {
  return paintSgr(text, code, color);
}

function renderAdapterLine(
  adapter: DoctorAdapterStatus,
  locale: Locale,
  color: boolean,
): string {
  if (adapter.available) {
    const ver = adapter.version !== null ? ` (${adapter.version})` : '';
    return `  ${p('✓', '1;32', color)} ${adapter.name.padEnd(10)} ${adapter.path}${ver}`;
  }
  return `  ${p('○', '2', color)} ${adapter.name.padEnd(10)} ${t(locale, '未安装 (可选, 缺失优雅 SKIP)', 'missing (optional, graceful SKIP)')}  -> ${adapter.installHint}`;
}

/** 渲染 `site-gate doctor` 全量 7 类工具只读体检报告 */
export function renderDoctorReport(
  doctor: SiteGateDoctorReport,
  options: {
    readonly color: boolean;
    readonly json: boolean;
    readonly locale: Locale;
  },
): string {
  if (options.json) {
    return JSON.stringify({ ok: true, doctor }, null, 2);
  }
  const { color, locale } = options;
  const ok = (yes: boolean): string =>
    yes ? p('✓', '1;32', color) : p('✗', '1;31', color);

  const chromeDetail = doctor.chrome.available
    ? `${doctor.chrome.path}${doctor.chrome.version ? ` (${doctor.chrome.version})` : ''} [${doctor.chrome.source}]`
    : `${t(locale, '未检测到 Chrome / Chromium / Edge', 'Chrome / Chromium / Edge not found')}${doctor.chrome.installHint ? ` -> ${doctor.chrome.installHint}` : ''}`;

  const lines = [
    p('site-gate doctor', '1;36', color),
    `  ${ok(true)} ${t(locale, '运行时', 'Runtime')}: ${doctor.runtime.name} ${doctor.runtime.version} (${doctor.runtime.platform}/${doctor.runtime.arch})`,
    `  ${ok(doctor.lighthouse.available)} Lighthouse: ${doctor.lighthouse.available ? `${doctor.lighthouse.version ?? 'ok'} (${doctor.lighthouse.resolvedPath ?? ''})` : (doctor.lighthouse.error ?? 'missing')}`,
    `  ${ok(doctor.chrome.available)} Chrome: ${chromeDetail}`,
    `  ${ok(doctor.config.valid)} ${t(locale, '配置', 'Config')}: ${doctor.config.path ?? t(locale, '未配置 (走零配置默认模式)', 'none (zero-config defaults)')}${doctor.config.error !== undefined ? ` — ${doctor.config.error}` : ''}`,
    `  ${ok(doctor.defaultBridge.detected)} ${t(locale, '默认桥接', 'Default bridge')}: ${doctor.defaultBridge.mode} (${doctor.defaultBridge.detail})`,
    '',
    p(
      t(
        locale,
        '可选外部适配器 (缺失时由内置实现兜底或优雅 SKIP):',
        'Optional external adapters (built-in fallback or graceful SKIP):',
      ),
      '1;36',
      color,
    ),
    renderAdapterLine(doctor.adapters.testssl, locale, color),
    renderAdapterLine(doctor.adapters.h2load, locale, color),
    renderAdapterLine(doctor.adapters.oha, locale, color),
    renderAdapterLine(doctor.adapters.lychee, locale, color),
    renderAdapterLine(doctor.adapters.axe, locale, color),
  ];
  return lines.join('\n');
}
