/**
 * `codd migrate -i` / `--wizard` 4 步交互式迁移向导 (Apple HIG 终端组件 + 无回显密码输入)。
 */
import { existsSync } from 'node:fs';

import { type Locale } from '@iyowei/cli-i18n';
import {
  parseMongoUri,
  parseSshInput,
  validateDbNameForMigrate,
} from '@iyowei/codd';

import { scanGlobalInventory, scanLocalInventory } from './cli-list.ts';
import { ct } from './i18n.ts';
import {
  askConfirm,
  askText,
  printHeader,
  printSection,
  selectOption,
} from './ui/index.ts';
import type { ResolvedCliWorkspace } from './workspace.ts';

export interface MigrateWizardResult {
  from?: string;
  fromArchive?: string;
  fromSsh?: string;
  fromUser?: string;
  fromPassword?: string;
  fromAuthSource?: string;
  to: string;
  toSsh?: string;
  toUser?: string;
  toPassword?: string;
  toAuthSource?: string;
  fromDb: string;
  toDb: string;
  includes: string[];
  excludes: string[];
  dryRun: boolean;
  stream: boolean;
  drop: boolean;
  postBackup: boolean;
}

const isMongoUriLike = (v: string): boolean =>
  /^(?:mongodb(?:\+srv)?|docker|podman|ssh\+mongodb|mongodb\+ssh|k8s|kubectl|container):\/\//i.test(
    v.trim(),
  );

const collectSourceStep = async (locale: Locale) => {
  printSection(
    '1 / 4',
    ct('源数据库位置与通道', 'Source Database & Channel'),
    ct(
      '支持标准 MongoDB URI (+ 可选 SSH 隧道) 或本地离线 mongodump 归档。',
      'Choose a live MongoDB URI (with optional SSH tunnel) or a local offline mongodump archive.',
    ),
  );

  const sourceType = await selectOption<'uri' | 'archive'>({
    label: ct('选择迁移源形态', 'Select source type'),
    summaryLabel: ct('源形态', 'Source Type'),
    options: [
      {
        label: ct(
          '在线 MongoDB 实例 (标准 URI)',
          'Live MongoDB (Standard URI)',
        ),
        badge: ct('推荐', 'Recommended'),
        hint: ct(
          '支持裸机 / 云托管 / Docker / Podman / K8s, 可选挂载 --from-ssh 隧道',
          'Bare-metal, cloud, Docker, Podman, or K8s; optional SSH tunnel',
        ),
        value: 'uri',
      },
      {
        label: ct(
          '本地离线归档文件 (--from-archive)',
          'Local Offline Archive (--from-archive)',
        ),
        hint: ct(
          '适用于源库已下线或 MongoDB < 4.4 先由源端导出的场景',
          'For offline sources or legacy MongoDB < 4.4 exported on source host',
        ),
        value: 'archive',
      },
    ],
  });

  if (sourceType === 'archive') {
    const fromArchive = await askText({
      label: ct('本地离线归档文件路径', 'Local offline archive path'),
      summaryLabel: ct('离线归档', 'Offline Archive'),
      placeholder: './dump.archive.gz',
      validate: (v) => {
        if (!v) return ct('请输入归档文件路径', 'Archive path is required');
        if (!existsSync(v))
          return ct(`文件不存在: ${v}`, `File not found: ${v}`);
        return null;
      },
    });
    return { sourceType, fromArchive };
  }

  const from = await askText({
    label: ct(
      '源 MongoDB URI (不含密码)',
      'Source MongoDB URI (without password)',
    ),
    summaryLabel: ct('源 URI', 'Source URI'),
    placeholder: 'mongodb://127.0.0.1:27017/huso',
    validate: (v) => {
      if (!v) return ct('请输入源 MongoDB URI', 'Source URI is required');
      try {
        const parsed = parseMongoUri(v, locale);
        if (parsed.hasInlinePassword) {
          return ct(
            '请勿在 URI 中写入明文密码, 下一步将提供无回显密码输入框',
            'Do not embed password in URI; next step prompts with masked no-echo input',
          );
        }
        return null;
      } catch (err) {
        return err instanceof Error ? err.message : String(err);
      }
    },
  });
  const parsedFrom = parseMongoUri(from, locale);
  const inferredFromDb = parsedFrom.defaultDb;
  const inferredFromUser = parsedFrom.username;

  const fromSsh =
    (await askText({
      label: ct(
        '源端 SSH 隧道 (可选, 留空直连)',
        'Source SSH tunnel (optional)',
      ),
      summaryLabel: ct('源 SSH 隧道', 'Source SSH'),
      placeholder: 'ops@old-server / ssh -p 2222 user@host',
      emptySummary: ct('直连 (无隧道)', 'Direct (no tunnel)'),
      validate: (v) => {
        if (!v) return null;
        try {
          parseSshInput(v, '--from-ssh', locale);
          return null;
        } catch (err) {
          return err instanceof Error ? err.message : String(err);
        }
      },
    })) || undefined;

  const fromUser =
    (await askText({
      label: ct('源库用户名 (可选, 无认证留空)', 'Source username (optional)'),
      summaryLabel: ct('源用户名', 'Source User'),
      defaultVal: inferredFromUser ?? '',
      emptySummary: ct('无认证', 'No auth'),
    })) || undefined;

  let fromPassword: string | undefined;
  let fromAuthSource: string | undefined;
  if (fromUser) {
    fromPassword =
      (await askText({
        label: ct('源库密码 (无回显)', 'Source password (masked)'),
        summaryLabel: ct('源密码', 'Source Password'),
        mask: true,
        emptySummary: ct('留空', 'Empty'),
      })) || undefined;
    fromAuthSource =
      (await askText({
        label: ct('源库 authSource', 'Source authSource'),
        summaryLabel: ct('源 authSource', 'Source AuthDB'),
        defaultVal: parsedFrom.params.authSource || inferredFromDb || 'admin',
      })) || undefined;
  }

  return {
    sourceType,
    from,
    fromSsh,
    fromUser,
    fromPassword,
    fromAuthSource,
    inferredFromDb,
  };
};

const collectTargetStep = async (ws: ResolvedCliWorkspace, locale: Locale) => {
  printSection(
    '2 / 4',
    ct(
      '目标 MongoDB (推荐 codd 清单)',
      'Target MongoDB (codd Manifest Recommended)',
    ),
    ct(
      '指向 codd 清单可自动读取伴生锁、SSH、防孤儿库与业务账号验真 (运行期凭据从目标 .env.secrets / K8s Secret 或密码输入解析)。',
      'Pointing to a codd manifest reads its companion lock, SSH, anti-orphan checks & app verification (runtime credentials from .env.secrets / K8s Secret / prompt).',
    ),
  );

  const globalInv = scanGlobalInventory({
    stateDir: ws.globalStateDir,
    peerStateDir: ws.peerStateDir,
    workDir: ws.localDir,
    locale,
  });
  const localInv = scanLocalInventory({
    localDir: ws.localDir,
    stateDir: ws.globalStateDir,
    indexFile: ws.globalIndexFile,
    locale,
  });
  const seenPaths = new Set<string>();
  const readyManifests = [...localInv.instances, ...globalInv.instances].filter(
    (item) => {
      if (item.status !== 'active' || !item.manifestPath) return false;
      if (seenPaths.has(item.manifestPath)) return false;
      seenPaths.add(item.manifestPath);
      return true;
    },
  );
  const targetChoices: Array<{
    label: string;
    badge?: string;
    hint?: string;
    value: string;
  }> = readyManifests.map((item) => ({
    label: `${item.manifestFile ?? item.manifestPath!} (${item.deployId ?? ''})`,
    badge: item.mode,
    hint:
      item.endpoints.map((e) => `${e.hostKey}:${e.port}`).join(', ') ||
      item.manifestPath ||
      undefined,
    value: item.manifestPath!,
  }));
  targetChoices.push({
    label: ct(
      '手动输入清单路径 (mongodb-*.json) 或 MongoDB URI',
      'Enter custom manifest path (mongodb-*.json) or MongoDB URI',
    ),
    value: '__custom__',
  });

  let to =
    readyManifests.length > 0
      ? await selectOption({
          label: ct('选择目标实例', 'Select target instance'),
          summaryLabel: ct('目标实例', 'Target'),
          options: targetChoices,
        })
      : '__custom__';

  if (to === '__custom__') {
    to = await askText({
      label: ct(
        '目标 codd 清单路径或 MongoDB URI (不含密码)',
        'Target codd manifest path or MongoDB URI (no password)',
      ),
      summaryLabel: ct('目标', 'Target'),
      placeholder: 'mongodb-shared.json / mongodb://127.0.0.1:27117',
      validate: (v) => {
        if (!v) return ct('请输入目标清单或 URI', 'Target is required');
        if (isMongoUriLike(v)) {
          try {
            const p = parseMongoUri(v, locale);
            if (p.hasInlinePassword) {
              return ct(
                '请勿在 URI 中写入明文密码',
                'Do not embed plaintext password in URI',
              );
            }
          } catch (err) {
            return err instanceof Error ? err.message : String(err);
          }
        }
        return null;
      },
    });
  }

  const targetIsUri = isMongoUriLike(to);
  if (!targetIsUri) return { to, targetIsUri };

  const parsedTo = parseMongoUri(to, locale);
  const inferredToUser = parsedTo.username;

  const toSsh =
    (await askText({
      label: ct('目标端 SSH 隧道 (可选)', 'Target SSH tunnel (optional)'),
      summaryLabel: ct('目标 SSH', 'Target SSH'),
      emptySummary: ct('直连', 'Direct'),
      validate: (v) => {
        if (!v) return null;
        try {
          parseSshInput(v, '--to-ssh', locale);
          return null;
        } catch (err) {
          return err instanceof Error ? err.message : String(err);
        }
      },
    })) || undefined;

  const toUser =
    (await askText({
      label: ct(
        '目标库管理员用户名 (可选)',
        'Target admin username (optional)',
      ),
      summaryLabel: ct('目标用户名', 'Target User'),
      defaultVal: inferredToUser ?? '',
      emptySummary: ct('无认证', 'No auth'),
    })) || undefined;

  let toPassword: string | undefined;
  let toAuthSource: string | undefined;
  if (toUser) {
    toPassword =
      (await askText({
        label: ct('目标库密码 (无回显)', 'Target password (masked)'),
        summaryLabel: ct('目标密码', 'Target Password'),
        mask: true,
        emptySummary: ct('留空', 'Empty'),
      })) || undefined;
    toAuthSource =
      (await askText({
        label: ct('目标库 authSource', 'Target authSource'),
        summaryLabel: ct('目标 authSource', 'Target AuthDB'),
        defaultVal: parsedTo.params.authSource || parsedTo.defaultDb || 'admin',
      })) || undefined;
  }

  return { to, targetIsUri, toSsh, toUser, toPassword, toAuthSource };
};

/** 运行 4 步交互式数据库迁移向导 (严禁明文回显密码) */
export const runMigrateWizard = async (
  ws: ResolvedCliWorkspace,
  locale: Locale,
): Promise<MigrateWizardResult> => {
  printHeader(
    ct('MongoDB 迁移交互向导', 'MongoDB Migration Wizard'),
    ct(
      '4 步完成安全迁移配置: 密码走无回显输入, 永不进入 Shell 历史与进程列表。',
      '4-step guided migration: passwords use masked no-echo input and never enter shell history or argv.',
    ),
  );

  const src = await collectSourceStep(locale);
  const dst = await collectTargetStep(ws, locale);

  printSection(
    '3 / 4',
    ct('数据库命名空间映射', 'Database Namespace Mapping'),
    ct(
      '支持改库名迁移 (例如 huso -> links), 硬拦截 admin / local / config。',
      'Supports database renaming (e.g. huso -> links); system DBs are blocked.',
    ),
  );

  const fromDb = await askText({
    label: ct('源数据库名 (--from-db)', 'Source database name (--from-db)'),
    summaryLabel: ct('源库名', 'Source DB'),
    defaultVal: src.inferredFromDb ?? '',
    validate: (v) => {
      try {
        validateDbNameForMigrate(v, 'source', locale);
        return null;
      } catch (err) {
        return err instanceof Error ? err.message : String(err);
      }
    },
  });

  const toDb = await askText({
    label: ct(
      '目标数据库名 (--to-db, 回车保持同名)',
      'Target database name (--to-db, Enter keeps same name)',
    ),
    summaryLabel: ct('目标库名', 'Target DB'),
    defaultVal: fromDb,
    validate: (v) => {
      try {
        validateDbNameForMigrate(v, 'target', locale);
        return null;
      } catch (err) {
        return err instanceof Error ? err.message : String(err);
      }
    },
  });

  printSection(
    '4 / 4',
    ct('执行模式与安全确认', 'Execution Mode & Safety Options'),
  );

  const dryRun = await askConfirm({
    label: ct(
      '是否先以 --dry-run 仅执行 Preflight 体检预览?',
      'Run --dry-run Preflight preview first (zero writes)?',
    ),
    summaryLabel: ct('干跑预览', 'Dry Run'),
    yesLabel: ct('仅体检预览', 'Dry-Run Only'),
    noLabel: ct('正式执行迁移', 'Run Migration'),
    defaultYes: true,
  });

  const stream =
    src.sourceType === 'uri'
      ? await askConfirm({
          label: ct(
            '传输方式: 落盘校验归档 (推荐) 还是 --stream 流式直通?',
            'Transfer mode: staged SHA-256 archive (recommended) or --stream?',
          ),
          summaryLabel: ct('传输模式', 'Transfer Mode'),
          yesLabel: ct('流式 (--stream)', 'Stream'),
          noLabel: ct('落盘校验归档', 'Staged Archive'),
          defaultYes: false,
        })
      : false;

  const drop = await askConfirm({
    label: ct(
      '目标库若非空, 是否允许 --drop 清空同名集合? (绝不 dropDatabase)',
      'Allow --drop for matching collections if target is non-empty? (never dropDatabase)',
    ),
    summaryLabel: ct('允许 --drop', 'Allow --drop'),
    yesLabel: ct('允许清空同名集合', 'Allow --drop'),
    noLabel: ct('非空即拒绝 (安全)', 'Refuse Non-Empty'),
    defaultYes: false,
  });

  const postBackup = !dst.targetIsUri
    ? await askConfirm({
        label: ct(
          '迁移验真通过后是否立即在目标 codd 栈执行 make backup 生成首份备份?',
          'Trigger make backup on target codd stack after verification?',
        ),
        summaryLabel: ct('后置首份备份', 'Post Backup'),
        yesLabel: ct('执行 make backup', 'Run Backup'),
        noLabel: ct('跳过', 'Skip'),
        defaultYes: true,
      })
    : false;

  return {
    ...(src.from ? { from: src.from } : {}),
    ...(src.fromArchive ? { fromArchive: src.fromArchive } : {}),
    ...(src.fromSsh ? { fromSsh: src.fromSsh } : {}),
    ...(src.fromUser ? { fromUser: src.fromUser } : {}),
    ...(src.fromPassword ? { fromPassword: src.fromPassword } : {}),
    ...(src.fromAuthSource ? { fromAuthSource: src.fromAuthSource } : {}),
    to: dst.to,
    ...(dst.toSsh ? { toSsh: dst.toSsh } : {}),
    ...(dst.toUser ? { toUser: dst.toUser } : {}),
    ...(dst.toPassword ? { toPassword: dst.toPassword } : {}),
    ...(dst.toAuthSource ? { toAuthSource: dst.toAuthSource } : {}),
    fromDb,
    toDb,
    includes: [],
    excludes: [],
    dryRun,
    stream,
    drop,
    postBackup,
  };
};
