/**
 * `rim init` 起步配置生成器: 自动探测项目静态产物目录或服务端入口并写出极简 `.rim.json`。
 * 遵循全仓非交互防挂死底线: 无 TTY 或加 `--json` 时必须显式传 `--yes`, 覆盖既有配置必须显式传 `--force`。
 */
import {
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';

import { type Locale, t } from '@iyowei/cli-i18n';
import { promptConfirmOnce } from '@iyowei/cli-tty';
import {
  type BridgeConfig,
  DEFAULT_THRESHOLDS,
  type RimConfig,
  type SiteProfile,
  detectDefaultStaticDir,
} from '@iyowei/rim';

export interface InitCommandOptions {
  readonly cwd: string;
  readonly configPath?: string;
  readonly url?: string;
  readonly serveDir?: string;
  readonly bridgeModule?: string;
  readonly startCommand?: string;
  readonly siteProfile?: SiteProfile;
  readonly yes: boolean;
  readonly force: boolean;
  readonly json: boolean;
  readonly interactive: boolean;
  readonly locale: Locale;
  readonly out: (line: string) => void;
  readonly err: (line: string) => void;
}

const CUSTOM_SERVER_FILES = [
  'serve.ts',
  'serve.mts',
  'serve.mjs',
  'serve.js',
  'scripts/serve.ts',
  'scripts/serve.mts',
  'scripts/serve.mjs',
  'scripts/serve.js',
  'server.ts',
  'server.mts',
  'server.mjs',
  'server.js',
  'src/server.ts',
  'src/server.js',
] as const;

const CUSTOM_HEADER_FILES = [
  '_headers',
  'public/_headers',
  'static/_headers',
  'Caddyfile',
  'nginx.conf',
  'vercel.json',
  'netlify.toml',
  'wrangler.toml',
  'wrangler.jsonc',
  'wrangler.json',
] as const;

const CUSTOM_SERVER_SCRIPT_RE =
  /(?:^|\s)(?:bun|node|tsx|deno)(?:\s+(?:run|--?[A-Za-z0-9_=-]+))*\s+[^\s]*\.(?:[cm]?[tj]s)\b|\b(?:serve|server|preview)\.(?:[cm]?[tj]s)\b/i;

interface PackageJsonMeta {
  readonly packageManager?: string;
  readonly scripts: Readonly<Record<string, string>>;
}

function readPackageJsonMeta(cwd: string): PackageJsonMeta | null {
  const pkgPath = join(cwd, 'package.json');
  if (!existsSync(pkgPath)) return null;
  try {
    const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
      packageManager?: unknown;
      scripts?: unknown;
    };
    const scripts: Record<string, string> = {};
    if (
      parsed.scripts !== null &&
      typeof parsed.scripts === 'object' &&
      !Array.isArray(parsed.scripts)
    ) {
      for (const [k, v] of Object.entries(
        parsed.scripts as Record<string, unknown>,
      )) {
        if (typeof v === 'string' && v.trim() !== '') {
          scripts[k] = v.trim();
        }
      }
    }
    return {
      ...(typeof parsed.packageManager === 'string'
        ? { packageManager: parsed.packageManager.trim() }
        : {}),
      scripts,
    };
  } catch {
    return null;
  }
}

function resolveScriptArgv(
  cwd: string,
  pkg: PackageJsonMeta | null,
  scriptName: string,
  scriptCmd: string,
): readonly string[] {
  const pm = pkg?.packageManager?.toLowerCase() ?? '';
  if (
    existsSync(join(cwd, 'bun.lock')) ||
    existsSync(join(cwd, 'bun.lockb')) ||
    pm.startsWith('bun@') ||
    /^\s*bun\b/.test(scriptCmd)
  ) {
    return ['bun', 'run', scriptName];
  }
  if (existsSync(join(cwd, 'pnpm-lock.yaml')) || pm.startsWith('pnpm@')) {
    return ['pnpm', 'run', scriptName];
  }
  if (existsSync(join(cwd, 'yarn.lock')) || pm.startsWith('yarn@')) {
    return ['yarn', scriptName];
  }
  return ['npm', 'run', scriptName];
}

function detectAutoBridge(
  cwd: string,
  locale: Locale,
): { readonly bridge: BridgeConfig; readonly reason?: string } {
  const foundStatic = detectDefaultStaticDir(cwd);
  const detectedDir =
    foundStatic !== null
      ? relative(cwd, foundStatic).replaceAll('\\', '/') || '.'
      : undefined;

  const pkg = readPackageJsonMeta(cwd);
  let chosenScript: {
    readonly name: 'serve' | 'preview';
    readonly cmd: string;
  } | null = null;
  if (pkg?.scripts.serve !== undefined) {
    chosenScript = { name: 'serve', cmd: pkg.scripts.serve };
  } else if (pkg?.scripts.preview !== undefined) {
    chosenScript = { name: 'preview', cmd: pkg.scripts.preview };
  }

  const customServerFile = CUSTOM_SERVER_FILES.find((rel) =>
    existsSync(join(cwd, rel)),
  );
  const customHeaderFile = CUSTOM_HEADER_FILES.find((rel) =>
    existsSync(join(cwd, rel)),
  );
  const scriptTargetsCustomServer =
    chosenScript !== null && CUSTOM_SERVER_SCRIPT_RE.test(chosenScript.cmd);
  const hasCustomServerSignal =
    customServerFile !== undefined ||
    customHeaderFile !== undefined ||
    scriptTargetsCustomServer;

  if (
    chosenScript !== null &&
    (detectedDir === undefined || hasCustomServerSignal)
  ) {
    const argv = resolveScriptArgv(
      cwd,
      pkg,
      chosenScript.name,
      chosenScript.cmd,
    );
    const reasonDetail = customServerFile ?? customHeaderFile;
    const reason =
      detectedDir === undefined
        ? t(
            locale,
            `未检测到静态构建目录但发现 package.json#scripts.${chosenScript.name}, 已优先生成 command 桥接以贴合真实服务响应头`,
            `Detected package.json#scripts.${chosenScript.name} with no static build dir; generated command bridge to match real server headers`,
          )
        : t(
            locale,
            `检测到自定义服务/安全头信号 (${reasonDetail ?? `scripts.${chosenScript.name}`}), 已优先生成 command 桥接避免通用静态服务掩盖真实响应头/CSP`,
            `Detected custom server/header signal (${reasonDetail ?? `scripts.${chosenScript.name}`}); generated command bridge so real response headers/CSP are audited`,
          );
    return {
      bridge: { type: 'command', argv, readyPath: '/' },
      reason,
    };
  }

  if (detectedDir === undefined && customServerFile !== undefined) {
    const isTs = /\.m?ts$/i.test(customServerFile);
    const argv =
      isTs ||
      existsSync(join(cwd, 'bun.lock')) ||
      existsSync(join(cwd, 'bun.lockb'))
        ? ['bun', 'run', customServerFile]
        : ['node', customServerFile];
    return {
      bridge: { type: 'command', argv, readyPath: '/' },
      reason: t(
        locale,
        `检测到自定义服务脚本 ${customServerFile}, 已优先生成 command 桥接`,
        `Detected custom server script ${customServerFile}; generated command bridge`,
      ),
    };
  }

  return {
    bridge:
      detectedDir !== undefined
        ? { type: 'static', dir: detectedDir }
        : { type: 'auto' },
  };
}

function buildStarterConfig(options: InitCommandOptions): {
  readonly config: RimConfig;
  readonly bridgeReason?: string;
} {
  const { cwd, locale } = options;
  const siteName = basename(resolve(cwd)) || 'site';
  const profileField =
    options.siteProfile !== undefined
      ? { siteProfile: options.siteProfile }
      : {};
  const isCustomProfile =
    options.siteProfile !== undefined && options.siteProfile !== 'landing';
  const budgetsField = isCustomProfile
    ? {}
    : {
        budgets: {
          lighthouse: {
            minPerf: DEFAULT_THRESHOLDS.performance,
            minA11y: DEFAULT_THRESHOLDS.accessibility,
            minBp: DEFAULT_THRESHOLDS.bestPractices,
            minSeo: DEFAULT_THRESHOLDS.seo,
            maxLongTasks: DEFAULT_THRESHOLDS.maxLongTasks,
          },
        },
      };

  if (options.url !== undefined) {
    return {
      config: {
        schemaVersion: 1,
        name: siteName,
        ...profileField,
        baseUrl: options.url,
        routes: ['/'],
        devices: ['mobile', 'desktop'],
        ...budgetsField,
        outDir: 'dist/lighthouse',
      },
    };
  }
  if (options.bridgeModule !== undefined) {
    return {
      config: {
        schemaVersion: 1,
        name: siteName,
        ...profileField,
        routes: ['/'],
        bridge: { type: 'module', entry: options.bridgeModule },
        devices: ['mobile', 'desktop'],
        ...budgetsField,
        outDir: 'dist/lighthouse',
      },
    };
  }
  if (options.startCommand !== undefined) {
    return {
      config: {
        schemaVersion: 1,
        name: siteName,
        ...profileField,
        routes: ['/'],
        bridge: { type: 'command', command: options.startCommand },
        devices: ['mobile', 'desktop'],
        ...budgetsField,
        outDir: 'dist/lighthouse',
      },
    };
  }
  if (options.serveDir !== undefined) {
    return {
      config: {
        schemaVersion: 1,
        name: siteName,
        ...profileField,
        routes: ['/'],
        bridge: { type: 'static', dir: options.serveDir },
        devices: ['mobile', 'desktop'],
        ...budgetsField,
        outDir: 'dist/lighthouse',
      },
    };
  }

  const auto = detectAutoBridge(cwd, locale);
  return {
    config: {
      schemaVersion: 1,
      name: siteName,
      ...profileField,
      routes: ['/'],
      bridge: auto.bridge,
      devices: ['mobile', 'desktop'],
      ...budgetsField,
      outDir: 'dist/lighthouse',
    },
    ...(auto.reason !== undefined ? { bridgeReason: auto.reason } : {}),
  };
}

/** 执行 `rim init` 生成 `.rim.json` */
export async function runInitCommand(
  options: InitCommandOptions,
): Promise<number> {
  const { cwd, locale, json, out, err } = options;
  const targetPath =
    options.configPath !== undefined
      ? resolve(cwd, options.configPath)
      : join(cwd, '.rim.json');

  const emitErr = (code: string, message: string): number => {
    if (json) {
      err(JSON.stringify({ ok: false, error: { code, message } }));
    } else {
      err(message);
    }
    return 1;
  };
  let lstat: ReturnType<typeof lstatSync> | null = null;
  try {
    lstat = lstatSync(targetPath);
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code !== 'ENOENT') {
      return emitErr(
        'CONFIG_WRITE_FAILED',
        t(
          locale,
          `无法检查配置文件路径 ${targetPath}: ${(err as Error).message}`,
          `Failed to inspect config path ${targetPath}: ${(err as Error).message}`,
        ),
      );
    }
  }
  if (lstat !== null && lstat.isSymbolicLink()) {
    return emitErr(
      'UNSAFE_CONFIG_PATH',
      t(
        locale,
        `安全拦截: 拒绝经符号链接读写配置文件 (${targetPath})`,
        `Security error: refused symlink config path (${targetPath})`,
      ),
    );
  }
  if (lstat !== null && !lstat.isFile()) {
    return emitErr(
      'CONFIG_WRITE_FAILED',
      t(
        locale,
        `配置文件路径不是普通文件: ${targetPath}`,
        `Config path is not a regular file: ${targetPath}`,
      ),
    );
  }
  const existed = lstat !== null;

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

  const { config: starter, bridgeReason } = buildStarterConfig(options);
  try {
    mkdirSync(dirname(targetPath), { recursive: true });
    writeFileSync(
      targetPath,
      `${JSON.stringify(starter, null, 2)}\n`,
      existed
        ? { encoding: 'utf8' }
        : { encoding: 'utf8', flag: 'wx', mode: 0o600 },
    );
  } catch (err) {
    return emitErr(
      'CONFIG_WRITE_FAILED',
      t(
        locale,
        `写入配置文件失败 (${targetPath}): ${(err as Error).message}`,
        `Failed to write config (${targetPath}): ${(err as Error).message}`,
      ),
    );
  }

  if (json) {
    out(
      JSON.stringify(
        {
          ok: true,
          configPath: targetPath,
          created: !existed,
          overwritten: existed,
          ...(bridgeReason !== undefined ? { bridgeReason } : {}),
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
  if (bridgeReason !== undefined) {
    out(`  ℹ ${bridgeReason}`);
  }
  return 0;
}
