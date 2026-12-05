/**
 * 初始化向导 (`sweep init`) 与一键默认配置 (`sweep init --default`, 支持中英双语):
 * 红线: 写盘前后严查目录与符号链接锚点; 写盘后仅输出结构化摘要, 严禁输出原始 JSON 全文。
 */
import { type Locale, resolveSafeHomeDir, t } from '@iyowei/cli-i18n';
import {
  CONFIG_VERSION,
  type Config,
  DEFAULT_EXCLUDE,
  PRESET_NAMES,
  type PresetsMap,
  type StoredConfigV2,
  createDefaultConfig,
  createDefaultPresets,
  resolveDefaultRoot,
} from '@iyowei/sweep';

import { renderConfigSummary } from './config-summary.ts';
import type { InitIO } from './init-io.ts';
import {
  checkRoots,
  checkTargetWritable,
  collapseConfigPath,
  findUnexpandableTildeTokens,
  parseNameList,
  parsePathList,
  parsePresetList,
  splitAnswer,
} from './init-parse.ts';
import {
  bannerLine,
  inferPathStyle,
  neutralLine,
  sanitizeLine,
  shortenHome,
  statusErrorLine,
  statusWarnLine,
} from './render.ts';

export { type InitIO, createReadlineIO } from './init-io.ts';
export { parseNameList, parsePathList, parsePresetList };

export interface InitDeps {
  configPath: string;
  configExists(path: string): Promise<boolean>;
  configIsDirectory?(path: string): Promise<boolean>;
  configIsNonRegular?(path: string): Promise<boolean>;
  rootIsDirectory(path: string): Promise<boolean>;
  rootExists?(path: string): Promise<boolean>;
  firstSymlinkOnRoot(root: string): Promise<string | null>;
  firstSymlinkOnTarget(target: string): Promise<string | null>;
  writeFile(path: string, text: string): Promise<void>;
  home?: string;
  platform?: NodeJS.Platform;
  locale?: Locale;
  /** 取消时的自定义终态说明 (如主流程自动拉起向导时附带未执行清理说明) */
  cancelNote?: string;
  /** 路径校验拒绝未写入时的补充中性提示 */
  unwrittenNote?: string;
  io: InitIO;
}

export interface InitDefaultDeps {
  configPath: string;
  configExists(path: string): Promise<boolean>;
  configIsDirectory?(path: string): Promise<boolean>;
  configIsNonRegular?(path: string): Promise<boolean>;
  firstSymlinkOnTarget(target: string): Promise<string | null>;
  writeFile(path: string, text: string): Promise<void>;
  home?: string;
  platform?: NodeJS.Platform;
  locale?: Locale;
  interactive: boolean;
  color: boolean;
  print(line: string): void;
  warn(line: string): void;
  confirmOverwrite?: (configPath: string) => Promise<boolean>;
}

export interface InitResult {
  state: 'written' | 'cancelled' | 'declined-overwrite' | 'conflict';
  config?: Config;
  stored?: StoredConfigV2;
  excludeExplicit?: boolean;
}

const hasPathSeparator = (name: string): boolean =>
  name.includes('/') || name.includes('\\');

export async function runInitDefault(
  deps: InitDefaultDeps,
): Promise<InitResult> {
  const { configPath, configExists, writeFile, color, print, warn } = deps;
  const locale = deps.locale ?? 'zh';
  const home = deps.home ?? resolveSafeHomeDir();

  const targetOk = await checkTargetWritable({
    configPath,
    configIsDirectory: deps.configIsDirectory,
    firstSymlinkOnTarget: deps.firstSymlinkOnTarget,
    reportError: warn,
    locale,
    configIsNonRegular: deps.configIsNonRegular,
    platform: deps.platform,
  });
  if (!targetOk) return { state: 'conflict' };
  const targetPath = collapseConfigPath(configPath, deps.platform);

  let bannerPrinted = false;
  if (await configExists(targetPath)) {
    if (!deps.interactive || deps.confirmOverwrite === undefined) {
      warn(
        t(
          locale,
          `配置已存在 (${targetPath}), 非交互模式下拒绝静默覆盖; 请先备份移除或用 --config 指定新路径`,
          `Configuration already exists (${targetPath}); refusing to overwrite in non-interactive mode`,
        ),
      );
      return { state: 'conflict' };
    }
    print(bannerLine(t(locale, '初始化配置', 'Initialize Config'), color));
    print('');
    bannerPrinted = true;
    const overwrite = await deps.confirmOverwrite(targetPath);
    if (!overwrite) return { state: 'declined-overwrite' };
  }

  const stored = createDefaultConfig({ homedir: home, locale });
  const config: Config = {
    version: CONFIG_VERSION,
    roots: [...stored.roots],
    exclude: [...DEFAULT_EXCLUDE],
    include: [],
    presets: stored.presets,
    rules: [],
  };

  await writeFile(targetPath, `${JSON.stringify(stored, null, 2)}\n`);
  if (!bannerPrinted) {
    print(bannerLine(t(locale, '初始化配置', 'Initialize Config'), color));
  } else {
    print('');
  }
  const summaryLines = renderConfigSummary({
    configPath: targetPath,
    config,
    excludeExplicit: false,
    heading: t(locale, '配置已写入', 'Configuration saved'),
    home,
    platform: deps.platform,
    color,
    locale,
  });
  for (const line of summaryLines) print(line);
  return { state: 'written', config, stored, excludeExplicit: false };
}

async function promptValidRoots(
  deps: InitDeps,
  home: string,
  locale: Locale,
): Promise<string[] | null> {
  const { io } = deps;
  const { color } = io;
  const resolvedDefault = resolveDefaultRoot(home);
  const defaultRoot = resolvedDefault || (home.trim() !== '' ? home : '');
  const style = inferPathStyle(home || defaultRoot, deps.platform);
  const defaultRootLabel =
    defaultRoot !== '' && resolvedDefault === defaultRoot
      ? '~'
      : sanitizeLine(shortenHome(defaultRoot, home, style));
  const defaultHint =
    defaultRoot !== ''
      ? t(locale, `默认: ${defaultRootLabel}`, `default: ${defaultRootLabel}`)
      : t(locale, '请输入绝对路径', 'enter absolute path(s)');

  for (;;) {
    const rootsAnswer = await io.ask(
      t(
        locale,
        '扫描根 (逗号或空白分隔多个)',
        'Scan roots (comma or space separated)',
      ),
      defaultHint,
    );
    if (rootsAnswer === null) return null;
    const badTildes = findUnexpandableTildeTokens(rootsAnswer, home);
    if (badTildes.length > 0) {
      io.print(
        statusErrorLine(
          t(
            locale,
            `无法展开 ${sanitizeLine(badTildes[0]!)} (缺少有效绝对家目录), 请输入完整绝对路径`,
            `Cannot expand ${sanitizeLine(badTildes[0]!)} (no valid absolute home directory); enter full absolute path(s)`,
          ),
          color,
        ),
      );
      continue;
    }
    const roots = parsePathList(
      rootsAnswer,
      defaultRoot !== '' ? [defaultRoot] : [],
      home,
    );
    if (roots.length === 0) {
      io.print(
        statusErrorLine(
          t(
            locale,
            '请至少输入一个有效的绝对扫描根目录',
            'Please enter at least one valid absolute scan root directory',
          ),
          color,
        ),
      );
      continue;
    }

    const { missing, notDir, symlinked } = await checkRoots(roots, deps);
    if (missing.length === 0 && notDir.length === 0 && symlinked.length === 0) {
      return roots;
    }
    for (const path of missing) {
      io.print(
        statusErrorLine(
          t(
            locale,
            `根不存在: ${sanitizeLine(path)}`,
            `Root does not exist: ${sanitizeLine(path)}`,
          ),
          color,
        ),
      );
    }
    for (const path of notDir) {
      io.print(
        statusErrorLine(
          t(
            locale,
            `根不是目录: ${sanitizeLine(path)}`,
            `Root is not a directory: ${sanitizeLine(path)}`,
          ),
          color,
        ),
      );
    }
    for (const item of symlinked) {
      io.print(
        statusErrorLine(
          t(
            locale,
            `根锚点链上有符号链接: ${sanitizeLine(item.link)} (根: ${sanitizeLine(item.root)}); 删除侧要求真实路径, 请改写为不含符号链接的形态`,
            `Root contains symlink on anchor chain: ${sanitizeLine(item.link)} (root: ${sanitizeLine(item.root)}); use a real directory path`,
          ),
          color,
        ),
      );
    }
  }
}

async function promptValidPresets(
  io: InitIO,
  locale: Locale,
): Promise<PresetsMap | null> {
  const { color } = io;
  for (;;) {
    const presetsAnswer = await io.ask(
      t(
        locale,
        '激活预设 (逗号或空白分隔)',
        'Active presets (comma or space separated)',
      ),
      t(
        locale,
        `默认: ${PRESET_NAMES.join(', ')}`,
        `default: ${PRESET_NAMES.join(', ')}`,
      ),
    );
    if (presetsAnswer === null) return null;
    const parsedPresets = parsePresetList(
      presetsAnswer,
      createDefaultPresets(),
    );
    if (parsedPresets.ok) return parsedPresets.presets;
    io.print(
      statusErrorLine(
        t(
          locale,
          `未知预设: ${parsedPresets.invalid.map(sanitizeLine).join(', ')} (可选: ${PRESET_NAMES.join(', ')})`,
          `Unknown preset(s): ${parsedPresets.invalid.map(sanitizeLine).join(', ')} (available: ${PRESET_NAMES.join(', ')})`,
        ),
        color,
      ),
    );
  }
}

export async function runInit(deps: InitDeps): Promise<InitResult> {
  const { configPath, configExists, firstSymlinkOnTarget, writeFile, io } =
    deps;
  const { color } = io;
  const locale = deps.locale ?? 'zh';
  const home = deps.home ?? resolveSafeHomeDir();

  const cancelled = (): InitResult => {
    io.print('');
    io.print(
      statusWarnLine(
        deps.cancelNote ??
          t(
            locale,
            '已取消, 未写入配置',
            'Cancelled; configuration was not written',
          ),
        color,
      ),
    );
    return { state: 'cancelled' };
  };

  const checkTarget = (): Promise<boolean> =>
    checkTargetWritable({
      configPath,
      configIsDirectory: deps.configIsDirectory,
      firstSymlinkOnTarget,
      reportError: (msg) => io.print(statusErrorLine(msg, color)),
      locale,
      configIsNonRegular: deps.configIsNonRegular,
      platform: deps.platform,
    });

  try {
    io.print(bannerLine(t(locale, '初始化向导', 'Setup Wizard'), color));
    if (!(await checkTarget())) {
      io.print(
        neutralLine(
          deps.unwrittenNote ??
            t(locale, '未写入配置', 'Configuration was not written'),
          color,
        ),
      );
      return { state: 'cancelled' };
    }
    const targetPath = collapseConfigPath(configPath, deps.platform);

    if (await configExists(targetPath)) {
      io.print('');
      const overwrite = await io.confirm(
        t(
          locale,
          `配置已存在 (${sanitizeLine(targetPath)}), 是否覆盖?`,
          `Config already exists (${sanitizeLine(targetPath)}). Overwrite?`,
        ),
        false,
      );
      if (!overwrite) return { state: 'declined-overwrite' };
    }

    io.print(
      neutralLine(
        t(
          locale,
          '首次使用, 先确定扫描范围与清理预设',
          'Configure scan roots and active cleanup presets',
        ),
        color,
      ),
    );
    io.print('');

    const roots = await promptValidRoots(deps, home, locale);
    if (roots === null) return cancelled();

    const presets = await promptValidPresets(io, locale);
    if (presets === null) return cancelled();

    const excludeAnswer = await io.ask(
      t(locale, '排除名单 (目录名)', 'Exclude directory names'),
      t(
        locale,
        `回车采用内置安全护栏 (${DEFAULT_EXCLUDE.length} 条)`,
        `Enter for ${DEFAULT_EXCLUDE.length} built-in guardrails`,
      ),
    );
    if (excludeAnswer === null) return cancelled();
    const customExclude = splitAnswer(excludeAnswer);
    const excludeExplicit = customExclude.length > 0;
    const exclude = excludeExplicit ? customExclude : [...DEFAULT_EXCLUDE];
    const reportBadNames = (
      list: string[],
      zhPrefix: string,
      enPrefix: string,
    ): void => {
      for (const bad of list.filter(hasPathSeparator)) {
        io.print(
          statusWarnLine(
            t(
              locale,
              `${zhPrefix}含路径分隔符, 不会命中任何目录 (请填写单级目录名): ${sanitizeLine(bad)}`,
              `${enPrefix} entry contains path separator and will never match (use bare dir name): ${sanitizeLine(bad)}`,
            ),
            color,
          ),
        );
      }
    };
    reportBadNames(exclude, '排除名', 'Exclude');

    const includeAnswer = await io.ask(
      t(
        locale,
        '包含名单 (目录名, 可留空)',
        'Include directory names (optional)',
      ),
      t(locale, '回车跳过', 'Enter to skip'),
    );
    if (includeAnswer === null) return cancelled();
    const include = parseNameList(includeAnswer, []);
    reportBadNames(include, '包含名', 'Include');

    const presetCount = Object.keys(presets).length;
    io.print('');
    io.print(
      neutralLine(
        t(
          locale,
          `将写入 ${roots.length} 个扫描根 · ${presetCount} 个预设 · 排除 ${exclude.length} 条 · 包含 ${include.length} 条`,
          `Ready: ${roots.length} root(s) · ${presetCount} preset(s) · ${exclude.length} excludes · ${include.length} includes`,
        ),
        color,
      ),
    );

    let confirmDefault = true;
    for (;;) {
      if (
        !(await io.confirm(
          t(locale, '确认写入?', 'Save configuration?'),
          confirmDefault,
        ))
      ) {
        return cancelled();
      }
      if (await checkTarget()) break;
      confirmDefault = false;
    }

    const stored = createDefaultConfig({
      roots,
      presets,
      ...(excludeExplicit ? { exclude } : {}),
      ...(include.length > 0 ? { include } : {}),
      rules: [],
    });
    const config: Config = {
      version: CONFIG_VERSION,
      roots: [...stored.roots],
      exclude: [...exclude],
      include: [...include],
      presets: stored.presets,
      rules: [],
    };
    await writeFile(targetPath, `${JSON.stringify(stored, null, 2)}\n`);

    io.print('');
    const summaryLines = renderConfigSummary({
      configPath: targetPath,
      config,
      excludeExplicit,
      heading: t(locale, '配置已写入', 'Configuration saved'),
      home,
      platform: deps.platform,
      color,
      locale,
    });
    for (const line of summaryLines) io.print(line);
    return { state: 'written', config, stored, excludeExplicit };
  } finally {
    io.close?.();
  }
}
