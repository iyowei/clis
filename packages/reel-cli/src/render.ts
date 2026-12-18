/**
 * `@iyowei/reel-cli` 人类友好终端渲染视图 (`doctor` / `themes` / `dry-run` / `render`)。
 */
import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import { paintSgr } from '@iyowei/cli-tty';
import {
  BUILTIN_THEMES,
  RESOLUTION_PRESETS,
  type ReelDoctorReport,
  type RenderReelResult,
} from '@iyowei/reel';

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

export function renderDoctorView(
  report: ReelDoctorReport,
  color: boolean,
  locale: Locale,
): string {
  const okMark = paintSgr('✓', '1;32', color);
  const failMark = paintSgr('✗', '1;31', color);
  const warnMark = paintSgr('!', '1;33', color);
  const dim = (s: string) => paintSgr(s, '2', color);
  const bold = (s: string) => paintSgr(s, '1', color);

  const lines: string[] = [
    '',
    `  ${bold(t(locale, 'REEL 环境体检', 'REEL Environment Check'))} ${dim(`(${report.platform})`)}`,
    '',
  ];

  const entries = [
    report.tools.vhs,
    report.tools.ffmpeg,
    report.tools.ffprobe,
  ] as const;

  const pickStatusIcon = (found: boolean, required: boolean): string => {
    if (found) return okMark;
    return required ? failMark : warnMark;
  };

  for (const item of entries) {
    const icon = pickStatusIcon(item.found, item.required);
    const role = item.required
      ? t(locale, '必需', 'required')
      : t(locale, '可选', 'optional');
    const ver = item.version ? `v${item.version}` : '';
    const detail = item.found
      ? `${ver ? `${ver} · ` : ''}${sanitizeCliText(item.path ?? '')}`
      : t(locale, '未找到', 'not found');
    lines.push(
      `    ${icon} ${bold(item.name.padEnd(8))} ${dim(`[${role}]`)}  ${detail}`,
    );
  }

  if (report.hints.length > 0) {
    lines.push('');
    for (const hint of report.hints) {
      lines.push(`    ${warnMark} ${sanitizeCliText(hint)}`);
    }
  } else {
    lines.push(
      '',
      `    ${okMark} ${t(locale, '所有依赖已就绪, 可直接渲染高清视频与 GIF', 'All dependencies ready for HD video & GIF rendering')}`,
    );
  }
  lines.push('');
  return lines.join('\n');
}

export function renderThemesView(color: boolean, locale: Locale): string {
  const bold = (s: string) => paintSgr(s, '1', color);
  const dim = (s: string) => paintSgr(s, '2', color);
  const cyan = (s: string) => paintSgr(s, '36', color);

  const lines: string[] = [
    '',
    `  ${bold(t(locale, '内置配色主题', 'Built-in Themes'))}`,
    '',
  ];
  for (const item of BUILTIN_THEMES) {
    lines.push(
      `    ${cyan(item.name.padEnd(18))} ${dim(`window=${item.windowBg}  backdrop=${item.backdropBg}`)}`,
    );
  }

  lines.push(
    '',
    `  ${bold(t(locale, '分辨率预设', 'Resolution Presets'))}`,
    '',
  );
  for (const spec of Object.values(RESOLUTION_PRESETS)) {
    lines.push(
      `    ${cyan(spec.label.padEnd(10))} ${dim(`${spec.width}x${spec.height}`)}`,
    );
  }
  lines.push('');
  return lines.join('\n');
}

export function renderResultView(
  result: RenderReelResult,
  color: boolean,
  locale: Locale,
): string {
  const okMark = paintSgr('✓', '1;32', color);
  const infoMark = paintSgr('•', '1;36', color);
  const bold = (s: string) => paintSgr(s, '1', color);
  const dim = (s: string) => paintSgr(s, '2', color);
  const { plan } = result;
  const { layout } = plan;

  const lines: string[] = [''];
  if (result.dryRun) {
    lines.push(
      `  ${infoMark} ${bold(t(locale, 'REEL 渲染预览 (dry-run)', 'REEL Render Plan (dry-run)'))}`,
    );
  } else {
    lines.push(
      `  ${okMark} ${bold(t(locale, 'REEL 渲染完成', 'REEL Render Complete'))} ${dim(`(${(result.elapsedMs / 1000).toFixed(1)}s · ${result.frameCount} frames)`)}`,
    );
  }

  const labelCanvas = t(locale, '画布', 'Canvas').padEnd(
    locale === 'en' ? 8 : 4,
  );
  const labelTheme = t(locale, '主题', 'Theme').padEnd(locale === 'en' ? 8 : 4);
  const labelEncode = t(locale, '编码', 'Encode').padEnd(
    locale === 'en' ? 8 : 4,
  );

  lines.push(
    '',
    `    ${dim(labelCanvas)}  ${layout.canvasWidth}x${layout.canvasHeight} @ ${plan.fps} fps (${layout.chrome === 'macos' ? `macos ${layout.winWidth}x${layout.winHeight}` : 'frameless'})`,
    `    ${dim(labelTheme)}  ${sanitizeCliText(plan.theme)} · bg ${plan.backdropColor} · font ${layout.fontSize}px`,
    `    ${dim(labelEncode)}  CRF ${plan.crf} · preset ${plan.preset} · demo-lang ${plan.demoLocale}`,
  );

  if (result.dryRun) {
    lines.push('');
    for (const out of plan.outputs) {
      lines.push(
        `    ${infoMark} ${bold(out.format.toUpperCase().padEnd(4))}  ${sanitizeCliText(out.path)}`,
      );
    }
    lines.push(
      '',
      `  ${dim(t(locale, '--- 生成的 VHS Tape 预览 ---', '--- Generated VHS Tape Preview ---'))}`,
      ...plan.tapeContent
        .trimEnd()
        .split('\n')
        .map((ln) => `    ${dim(sanitizeCliText(ln))}`),
      '',
    );
    return lines.join('\n');
  }

  lines.push('');
  for (const item of result.artifacts) {
    const meta = [
      `${item.width}x${item.height}`,
      `${item.fps} fps`,
      ...(item.durationSec !== null ? [`${item.durationSec.toFixed(2)}s`] : []),
      ...(item.codec ? [item.codec] : []),
      formatBytes(item.sizeBytes),
    ].join(' · ');
    lines.push(
      `    ${okMark} ${bold(item.format.toUpperCase().padEnd(4))}  ${sanitizeCliText(item.path)}`,
      `             ${dim(meta)}`,
    );
  }
  lines.push('');
  return lines.join('\n');
}
