/**
 * redd 向导 JSON 清单文件名规范化、服务优先命名、4 级同名冲突推导与原子写入编排 (中英双语)。
 */
import { existsSync, mkdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

import {
  defaultManifestFileName,
  extractConflictSummary,
  suggestConflictFileName,
} from '@iyowei/db-state';
import { ConfigError, type DeployManifest } from '@iyowei/redd';

import { rt } from './i18n.ts';
import { askConfirm, askText, printAlert, selectOption } from './ui/index.ts';
import {
  assertSafeManifestSavePath,
  writeManifestAtomic,
} from './wizard-save.ts';

export interface RunWizardOptions {
  globalOnly?: boolean;
  globalStateDir?: string;
  peerStateDir?: string | null;
  existingHint?: string;
}

const WIN_DRIVE_PREFIX_RE = /^[A-Za-z]:[\\/]/;
const WIN_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;
const INVALID_PATH_SEGMENT_RE = /[:*?"<>|]/;

export const normalizeManifestFileNameInput = (
  raw: string,
): { path: string; appendedJson: boolean } => {
  const trimmed = raw.trim();
  if (!trimmed || /[\\/]$/.test(trimmed)) {
    return { path: trimmed, appendedJson: false };
  }
  const body = trimmed.replace(WIN_DRIVE_PREFIX_RE, '');
  const base = body.split(/[\\/]/).at(-1) ?? '';
  if (base === '' || base === '.' || base === '..' || base.endsWith('.')) {
    return { path: trimmed, appendedJson: false };
  }
  if (base.endsWith('.json')) {
    return { path: trimmed, appendedJson: false };
  }
  if (base.toLowerCase().endsWith('.json')) {
    return {
      path: `${trimmed.slice(0, -'.json'.length)}.json`,
      appendedJson: true,
    };
  }
  return { path: `${trimmed}.json`, appendedJson: true };
};

export const validateManifestFileName = (raw: string): string | null => {
  const trimmed = raw.trim();
  if (!trimmed || WIN_DEVICE_PREFIX_RE.test(trimmed) || /\p{Cc}/u.test(raw)) {
    return rt(
      '文件名须以 .json 结尾且不含非法路径字符 (例如 redis-shared.json)',
      'File name must end with .json and contain no illegal path characters (e.g. redis-shared.json)',
    );
  }
  const body = trimmed.replace(WIN_DRIVE_PREFIX_RE, '');
  const segments = body.split(/[\\/]/);
  if (segments.some((seg) => INVALID_PATH_SEGMENT_RE.test(seg))) {
    return rt(
      '文件名须以 .json 结尾且不含非法路径字符 (例如 redis-shared.json)',
      'File name must end with .json and contain no illegal path characters (e.g. redis-shared.json)',
    );
  }
  const base = segments.at(-1) ?? '';
  if (!base.endsWith('.json')) {
    return rt(
      '文件名须以 .json 结尾 (例如 redis-shared.json 或 redis-cache.json)',
      'File name must end with .json (e.g. redis-shared.json or redis-cache.json)',
    );
  }
  const stem = base.slice(0, -'.json'.length).trim();
  if (stem.length === 0 || stem === '.' || stem === '..') {
    return rt(
      '文件名必须包含有效主名, 不能仅为 .json (例如 redis-shared.json)',
      'File name must have a valid stem before .json (e.g. redis-shared.json)',
    );
  }
  return null;
};

export const validateManifestFileNameInput = (raw: string): string | null => {
  const trimmed = raw.trim();
  if (
    !trimmed ||
    /[\\/]$/.test(trimmed) ||
    WIN_DEVICE_PREFIX_RE.test(trimmed) ||
    /\p{Cc}/u.test(raw)
  ) {
    return rt(
      '请输入有效文件名 (如 redis-shared 或 redis-shared.json, 未写 .json 会自动补全)',
      'Enter a valid file name (e.g. redis-shared or redis-shared.json; .json is appended if omitted)',
    );
  }
  const body = trimmed.replace(WIN_DRIVE_PREFIX_RE, '');
  const base = body.split(/[\\/]/).at(-1) ?? '';
  if (base === '.' || base === '..' || base.endsWith('.')) {
    return rt(
      '文件名不能为 . / .. 或以点号结尾 (例如 redis-shared.json)',
      'File name cannot be . / .. or end with a dot (e.g. redis-shared.json)',
    );
  }
  return validateManifestFileName(normalizeManifestFileNameInput(trimmed).path);
};

const promptManifestFileName = async (defaultName: string): Promise<string> => {
  let currentDefault = defaultName;
  while (true) {
    const raw = await askText({
      label: rt('保存为哪个 JSON 清单文件名?', 'Manifest JSON file name?'),
      summaryLabel: rt('清单文件路径', 'Manifest Path'),
      hint: rt(
        '同目录可并存多份清单 (如 redis-shared.json, redis-cache.json); 未写 .json 后缀会自动补全并确认',
        'Supports multiple manifests in the same directory (e.g. redis-shared.json); .json is appended and confirmed if omitted',
      ),
      defaultVal: currentDefault,
      validate: validateManifestFileNameInput,
    });
    const { path: normalized, appendedJson } =
      normalizeManifestFileNameInput(raw);
    if (!appendedJson) return normalized;
    const confirmed = await askConfirm({
      label: rt(
        `已自动补全 .json 后缀, 确认保存为 ${normalized} 吗?`,
        `Appended .json suffix. Save as ${normalized}?`,
      ),
      summaryLabel: rt('确认文件名', 'Confirm File'),
      yesLabel: rt('确认保存', 'Confirm'),
      noLabel: rt('重新输入', 'Re-enter'),
      defaultYes: true,
    });
    if (confirmed) return normalized;
    currentDefault = normalized;
  }
};

const readExistingManifestSafe = (filePath: string): unknown => {
  try {
    return JSON.parse(readFileSync(filePath, 'utf8').replace(/^\uFEFF/, ''));
  } catch {
    return {};
  }
};

const resolveConflictDestination = async (opts: {
  manifest: DeployManifest;
  workDir: string;
  initialSaveFile: string;
}): Promise<{ saveFile: string; fullSavePath: string } | null> => {
  let saveFile = opts.initialSaveFile;
  assertSafeManifestSavePath(opts.workDir, saveFile);
  let fullSavePath = resolve(opts.workDir, saveFile);

  if (!existsSync(fullSavePath)) {
    return { saveFile, fullSavePath };
  }

  const existingSummary = extractConflictSummary(
    readExistingManifestSafe(fullSavePath),
  );
  const nextSummary = extractConflictSummary(opts.manifest);
  const suggestion = suggestConflictFileName({
    tool: 'redd',
    name: opts.manifest.name,
    targetDir: dirname(fullSavePath),
    existing: existingSummary,
    next: nextSummary,
  });

  const action = await selectOption<'update' | 'create-new' | 'skip'>({
    label: rt(
      `清单文件 ${saveFile} 已存在, 请选择处理方式:`,
      `Manifest ${saveFile} already exists. How would you like to proceed?`,
    ),
    summaryLabel: rt('同名清单处理', 'Conflict Action'),
    options: [
      {
        label: rt(
          `更新既有清单 (${saveFile})`,
          `Update existing manifest (${saveFile})`,
        ),
        hint: rt(
          '覆写该清单文件, 并自动复用其伴生锁与既有实例指纹',
          'Overwrites this manifest and reuses its companion lock & instance fingerprint',
        ),
        value: 'update',
      },
      {
        label: rt(
          `另存为全新独立实例 (推荐: ${suggestion.fileName})`,
          `Create new independent instance (suggested: ${suggestion.fileName})`,
        ),
        badge: rt('防误覆写', 'Safe'),
        hint: rt(
          '使用独立清单文件名并生成全新伴生锁与实例指纹',
          'Saves under a separate filename with a fresh companion lock and fingerprint',
        ),
        value: 'create-new',
      },
      {
        label: rt('保留原文件, 跳过保存清单', 'Keep existing & skip saving'),
        hint: rt(
          '不修改既有文件, 本次仅基于向导输入继续生成',
          'Leaves existing file untouched and continues generation from wizard input',
        ),
        value: 'skip',
      },
    ],
  });

  if (action === 'skip') {
    printAlert(
      'warn',
      rt(
        `已保留既有文件 ${fullSavePath}, 跳过写入清单`,
        `Kept existing file ${fullSavePath}; skipped writing manifest`,
      ),
    );
    return null;
  }

  if (action === 'create-new') {
    saveFile = (await promptManifestFileName(suggestion.fileName)).trim();
    assertSafeManifestSavePath(opts.workDir, saveFile);
    fullSavePath = resolve(opts.workDir, saveFile);
    if (existsSync(fullSavePath)) {
      const overwrite = await askConfirm({
        label: rt(
          `目标文件 ${saveFile} 也已存在, 确认覆盖吗?`,
          `Target file ${saveFile} also exists. Overwrite?`,
        ),
        summaryLabel: rt('覆盖确认', 'Overwrite'),
        yesLabel: rt('覆盖', 'Overwrite'),
        noLabel: rt('保留原文件', 'Keep Existing'),
        defaultYes: false,
      });
      if (!overwrite) return null;
    }
  }

  return { saveFile, fullSavePath };
};

export const maybeSaveManifest = async (
  manifest: DeployManifest,
  workDir: string,
  targetManifestPath: string | undefined,
  dryRun: boolean,
  options?: RunWizardOptions,
): Promise<string | undefined> => {
  console.log('');
  if (dryRun) {
    printAlert(
      'warn',
      rt(
        '--dry-run 预览模式: 已跳过保存 JSON 配置清单 (不会写入磁盘)',
        '--dry-run preview: skipped saving JSON manifest (no files written)',
      ),
    );
    return undefined;
  }

  if (options?.globalOnly) {
    printAlert(
      'warn',
      rt(
        '--global-only 模式: 已跳过向当前目录保存 JSON 清单 (仅落盘全局状态与部署包)',
        '--global-only mode: skipped saving JSON manifest to cwd (writing global state & bundle only)',
      ),
    );
    return undefined;
  }

  if (targetManifestPath === undefined) {
    const saveManifest = await askConfirm({
      label: rt(
        '要把刚才选好的配置保存成 JSON 声明清单吗? (推荐纳入 Git)',
        'Save these settings as a reusable JSON manifest? (Git-friendly)',
      ),
      summaryLabel: rt('保存配置清单', 'Save Manifest'),
      hint: rt(
        `保存至 ${workDir}, 清单与伴生锁均不含密码, 日后运行 redd <文件名> 即可更新/加 ACL/升配`,
        `Saves to ${workDir} with zero secrets; re-run 'redd <file>' anytime to update, add apps, or scale`,
      ),
      yesLabel: rt('保存清单', 'Save Manifest'),
      noLabel: rt('仅本次生成不保存', 'One-off Only'),
      defaultYes: true,
    });
    if (!saveManifest) return undefined;
  } else {
    const pathErr = validateManifestFileName(targetManifestPath);
    if (pathErr) {
      throw new ConfigError(
        rt(
          `目标清单路径「${targetManifestPath}」不合法: ${pathErr}`,
          `Invalid manifest path '${targetManifestPath}': ${pathErr}`,
        ),
      );
    }
  }

  const defaultFile = defaultManifestFileName('redd', manifest.name);
  const initialSaveFile = (
    targetManifestPath ?? (await promptManifestFileName(defaultFile))
  ).trim();
  const dest = await resolveConflictDestination({
    manifest,
    workDir,
    initialSaveFile,
  });
  if (!dest) return undefined;

  assertSafeManifestSavePath(workDir, dest.saveFile);
  const parentDir = dirname(dest.fullSavePath);
  mkdirSync(parentDir, { recursive: true });
  assertSafeManifestSavePath(workDir, dest.saveFile);
  if (existsSync(join(parentDir, 'deploy.schema.json'))) {
    manifest.$schema = './deploy.schema.json';
  }
  writeManifestAtomic(
    dest.fullSavePath,
    `${JSON.stringify(manifest, null, 2)}\n`,
  );
  return dest.fullSavePath;
};
