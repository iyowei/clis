/**
 * `site-gate init` 起步配置生成器: 自动探测项目静态产物目录或服务端入口并写出极简 `.site-gate.json`。
 * 遵循全仓非交互防挂死底线: 无 TTY 或加 `--json` 时必须显式传 `--yes`, 覆盖既有配置必须显式传 `--force`。
 */
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';

import { type Locale, t } from '@iyowei/cli-i18n';
import { promptConfirmOnce } from '@iyowei/cli-tty';
import {
  DEFAULT_THRESHOLDS,
  type SiteGateConfig,
  detectDefaultStaticDir,
} from '@iyowei/site-gate';

export interface InitCommandOptions {
  readonly cwd: string;
  readonly configPath?: string;
  readonly url?: string;
  readonly serveDir?: string;
  readonly bridgeModule?: string;
  readonly startCommand?: string;
  readonly yes: boolean;
  readonly force: boolean;
  readonly json: boolean;
  readonly interactive: boolean;
  readonly locale: Locale;
  readonly out: (line: string) => void;
  readonly err: (line: string) => void;
}

function buildStarterConfig(options: InitCommandOptions): SiteGateConfig {
  const { cwd } = options;
  const siteName = basename(resolve(cwd)) || 'site';
  const defaultBudgets = {
    lighthouse: {
      minPerf: DEFAULT_THRESHOLDS.performance,
      minA11y: DEFAULT_THRESHOLDS.accessibility,
      minBp: DEFAULT_THRESHOLDS.bestPractices,
      minSeo: DEFAULT_THRESHOLDS.seo,
      maxLongTasks: DEFAULT_THRESHOLDS.maxLongTasks,
    },
  };

  if (options.url !== undefined) {
    return {
      schemaVersion: 1,
      name: siteName,
      baseUrl: options.url,
      routes: ['/'],
      devices: ['mobile', 'desktop'],
      budgets: defaultBudgets,
      outDir: 'dist/lighthouse',
    };
  }
  if (options.bridgeModule !== undefined) {
    return {
      schemaVersion: 1,
      name: siteName,
      routes: ['/'],
      bridge: { type: 'module', entry: options.bridgeModule },
      devices: ['mobile', 'desktop'],
      budgets: defaultBudgets,
      outDir: 'dist/lighthouse',
    };
  }
  if (options.startCommand !== undefined) {
    return {
      schemaVersion: 1,
      name: siteName,
      routes: ['/'],
      bridge: { type: 'command', command: options.startCommand },
      devices: ['mobile', 'desktop'],
      budgets: defaultBudgets,
      outDir: 'dist/lighthouse',
    };
  }

  const detectedDir =
    options.serveDir !== undefined
      ? options.serveDir
      : (() => {
          const found = detectDefaultStaticDir(cwd);
          return found !== null
            ? relative(cwd, found).replaceAll('\\', '/') || '.'
            : undefined;
        })();

  return {
    schemaVersion: 1,
    name: siteName,
    routes: ['/'],
    bridge:
      detectedDir !== undefined
        ? { type: 'static', dir: detectedDir }
        : { type: 'auto' },
    devices: ['mobile', 'desktop'],
    budgets: defaultBudgets,
    outDir: 'dist/lighthouse',
  };
}

/** 执行 `site-gate init` 生成 `.site-gate.json` */
export async function runInitCommand(
  options: InitCommandOptions,
): Promise<number> {
  const { cwd, locale, json, out, err } = options;
  const targetPath =
    options.configPath !== undefined
      ? resolve(cwd, options.configPath)
      : join(cwd, '.site-gate.json');
  const existed = existsSync(targetPath);

  const emitErr = (code: string, message: string): number => {
    if (json) {
      err(JSON.stringify({ ok: false, error: { code, message } }));
    } else {
      err(message);
    }
    return 1;
  };

  if (existed && !options.force) {
    return emitErr(
      'CONFIG_EXISTS',
      t(
        locale,
        `配置文件已存在: ${targetPath} (如需覆盖请附加 --force)`,
        `Config file already exists: ${targetPath} (pass --force to overwrite)`,
      ),
    );
  }

  if (!options.yes) {
    if (json || !options.interactive) {
      return emitErr(
        'CONFIRMATION_REQUIRED',
        t(
          locale,
          '非交互或 --json 模式下运行 init 须显式传入 --yes 确认写盘',
          'Pass --yes to confirm writing config in non-interactive or --json mode',
        ),
      );
    }
    const answer = await promptConfirmOnce(
      t(
        locale,
        `确认写入起步配置文件 ${targetPath}? [y/N]: `,
        `Write starter config to ${targetPath}? [y/N]: `,
      ),
    );
    if (answer !== 'yes') {
      out(
        t(
          locale,
          '已取消初始化, 未写入任何文件。',
          'Cancelled; no files written.',
        ),
      );
      return 0;
    }
  }

  const starter = buildStarterConfig(options);
  mkdirSync(dirname(targetPath), { recursive: true });
  writeFileSync(targetPath, `${JSON.stringify(starter, null, 2)}\n`, 'utf8');

  if (json) {
    out(
      JSON.stringify(
        {
          ok: true,
          configPath: targetPath,
          created: !existed,
          overwritten: existed,
          config: starter,
        },
        null,
        2,
      ),
    );
    return 0;
  }

  out(
    t(
      locale,
      `✓ 已生成配置文件: ${targetPath}`,
      `✓ Wrote starter config: ${targetPath}`,
    ),
  );
  return 0;
}
