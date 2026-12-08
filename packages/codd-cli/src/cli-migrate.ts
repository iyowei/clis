/**
 * `codd migrate` 子命令薄壳执行入口:
 * 衔接参数解析 -> 交互向导 / 无回显密码采集 -> `--drop` 二次确认 -> `@iyowei/codd` `migrateDatabase()` -> JSON/HIG 渲染。
 */
import { stderr, stdin, stdout } from 'node:process';

import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import {
  MigrateError,
  type MigrateOptions,
  type MigratePreflightReport,
  type MigrateSource,
  type MigrateTarget,
  loadCoddMigrationTarget,
  migrateDatabase,
  parseDbMappings,
  parseMongoUri,
} from '@iyowei/codd';

import { setCoddLocale } from './i18n.ts';
import { type MigrateCliFlags, parseMigrateArgs } from './migrate-args.ts';
import {
  capturePlainMigrateUsage,
  printMigrateOutcome,
  printMigratePreflightSummary,
  printMigrateUsage,
} from './migrate-views.ts';
import {
  type MigrateWizardResult,
  runMigrateWizard,
} from './migrate-wizard.ts';
import {
  askConfirm,
  askText,
  isPromptCancelledError,
  printAlert,
} from './ui/index.ts';
import {
  type ResolvedCliWorkspace,
  resolveCliWorkspace,
  resolveManifestLookupPath,
} from './workspace.ts';

const isMongoUri = (raw: string): boolean =>
  /^(?:mongodb(?:\+srv)?|docker|podman|ssh\+mongodb|mongodb\+ssh|k8s|kubectl|container):\/\//i.test(
    raw.trim(),
  );

const promptMissingPasswordIfNeeded = async (opts: {
  username?: string;
  envValue?: string;
  labelZh: string;
  labelEn: string;
  envName: string;
  json: boolean;
  locale: Locale;
}): Promise<string | undefined> => {
  if (opts.envValue !== undefined && opts.envValue !== '') {
    return opts.envValue;
  }
  if (!opts.username || opts.json || !stdin.isTTY || !stdout.isTTY) {
    return undefined;
  }
  const entered = await askText({
    label: t(opts.locale, opts.labelZh, opts.labelEn),
    summaryLabel: opts.envName,
    mask: true,
    emptySummary: t(opts.locale, '留空', 'Empty'),
  });
  return entered || undefined;
};

export interface ResolvedMigrateInputs {
  from?: string;
  fromArchive?: string;
  fromSsh?: string;
  fromUser?: string;
  fromPassword?: string;
  fromAuthSource?: string;
  fromAuthMechanism?: string;
  to?: string;
  toSsh?: string;
  toUser?: string;
  toPassword?: string;
  toAuthSource?: string;
  toHost?: string;
  fromDb?: string;
  toDb?: string;
  maps: string[];
  includes: string[];
  excludes: string[];
  dryRun: boolean;
  stream: boolean;
  oplog: boolean;
  drop: boolean;
  postBackup: boolean;
}

export const mergeMigrateWizardResult = (
  base: ResolvedMigrateInputs,
  wiz: MigrateWizardResult,
): ResolvedMigrateInputs => ({
  ...base,
  from: wiz.from,
  fromArchive: wiz.fromArchive,
  fromSsh: wiz.fromSsh,
  fromUser: wiz.fromUser,
  fromPassword: wiz.fromPassword ?? base.fromPassword,
  fromAuthSource: wiz.fromAuthSource,
  to: wiz.to,
  toSsh: wiz.toSsh,
  toUser: wiz.toUser,
  toPassword: wiz.toPassword ?? base.toPassword,
  toAuthSource: wiz.toAuthSource,
  fromDb: wiz.fromDb,
  toDb: wiz.toDb,
  maps: [],
  includes: wiz.includes.length > 0 ? wiz.includes : base.includes,
  excludes: wiz.excludes.length > 0 ? wiz.excludes : base.excludes,
  dryRun: wiz.dryRun,
  stream: wiz.stream,
  drop: wiz.drop,
  postBackup: wiz.postBackup,
});

const resolveInteractiveOrFlagInputs = async (
  flags: MigrateCliFlags,
  ws: ResolvedCliWorkspace,
  env: NodeJS.ProcessEnv,
  locale: Locale,
): Promise<ResolvedMigrateInputs> => {
  const noSourceOrTarget =
    flags.from === undefined &&
    flags.fromArchive === undefined &&
    flags.to === undefined;
  const useWizard =
    flags.wizard ||
    (noSourceOrTarget && stdin.isTTY && stdout.isTTY && !flags.json);

  const base: ResolvedMigrateInputs = {
    from: flags.from,
    fromArchive: flags.fromArchive,
    fromSsh: flags.fromSsh,
    fromUser: flags.fromUser,
    fromPassword: env.CODD_FROM_PASSWORD,
    fromAuthSource: flags.fromAuthSource,
    fromAuthMechanism: flags.fromAuthMechanism,
    to: flags.to,
    toSsh: flags.toSsh,
    toUser: flags.toUser,
    toPassword: env.CODD_TO_PASSWORD,
    toAuthSource: flags.toAuthSource,
    toHost: flags.toHost,
    fromDb: flags.fromDb,
    toDb: flags.toDb,
    maps: [...flags.maps],
    includes: [...flags.includes],
    excludes: [...flags.excludes],
    dryRun: flags.dryRun,
    stream: flags.stream,
    oplog: flags.oplog,
    drop: flags.drop,
    postBackup: flags.postBackup,
  };

  if (!useWizard) return base;
  if (flags.json) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      t(
        locale,
        '--json 模式禁用交互向导, 请显式传入 --from / --from-archive、--to 与 --from-db / --map',
        'Interactive wizard is disabled under --json; pass --from / --from-archive, --to, and --from-db / --map explicitly',
      ),
    );
  }
  const wiz = await runMigrateWizard(ws, locale);
  return mergeMigrateWizardResult(base, wiz);
};

export const createDropConfirmer =
  (
    yes: boolean,
    json: boolean,
    locale: Locale,
    askConfirmFn: typeof askConfirm = askConfirm,
    isTty: boolean = Boolean(stdin.isTTY && stdout.isTTY),
  ) =>
  async (existingByDb: Record<string, string[]>): Promise<boolean> => {
    if (yes) return true;
    if (json || !isTty) {
      throw new MigrateError(
        'CONFIRMATION_REQUIRED',
        t(
          locale,
          '非交互或 --json 模式下使用 --drop 覆写非空目标库必须显式传入 --yes 确认',
          'Using --drop on a non-empty target in non-interactive or --json mode requires explicit --yes confirmation',
        ),
      );
    }
    const summary = Object.entries(existingByDb)
      .filter(([, colls]) => colls.length > 0)
      .map(([db, colls]) => `${db} (${colls.slice(0, 5).join(', ')})`)
      .join('; ');
    try {
      return await askConfirmFn({
        label: t(
          locale,
          `确认清空目标库同名集合后覆写? [${summary}] (绝不执行 dropDatabase)`,
          `Confirm dropping matching collections in [${summary}] before restore? (dropDatabase is never run)`,
        ),
        summaryLabel: t(locale, '覆写确认', 'Drop Confirm'),
        yesLabel: t(locale, '确认覆写', 'Confirm Drop'),
        noLabel: t(locale, '取消迁移', 'Cancel'),
        defaultYes: false,
      });
    } catch (err) {
      if (isPromptCancelledError(err)) {
        throw new MigrateError(
          'CANCELLED',
          err.message ||
            t(
              locale,
              '已取消 --drop 覆写确认',
              'Cancelled --drop confirmation',
            ),
        );
      }
      throw err;
    }
  };

const buildSourceAndTarget = async (opts: {
  input: ResolvedMigrateInputs;
  ws: ResolvedCliWorkspace;
  env: NodeJS.ProcessEnv;
  json: boolean;
  locale: Locale;
}): Promise<{
  source: MigrateSource;
  target: MigrateTarget;
  defaultFromDb?: string;
}> => {
  const { input, ws, env, json, locale } = opts;
  if (input.from === undefined && input.fromArchive === undefined) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      t(
        locale,
        '缺少迁移源: 请传入 --from <mongodb://...> 或 --from-archive <路径> (或运行 codd migrate -i 打开向导)',
        "Missing source: pass --from <mongodb://...> or --from-archive <path> (or run 'codd migrate -i')",
      ),
    );
  }
  if (input.to === undefined) {
    throw new MigrateError(
      'INVALID_ARGUMENT',
      t(
        locale,
        '缺少迁移目标: 请传入 --to <mongodb-*.json|mongodb://...> (或运行 codd migrate -i 打开向导)',
        "Missing target: pass --to <mongodb-*.json|mongodb://...> (or run 'codd migrate -i')",
      ),
    );
  }

  let defaultFromDb: string | undefined;
  let source: MigrateSource;
  if (input.fromArchive !== undefined) {
    source = { kind: 'archive', archivePath: input.fromArchive };
  } else {
    const parsedFrom = parseMongoUri(input.from!, locale);
    defaultFromDb = parsedFrom.defaultDb;
    const effectiveFromUser = input.fromUser ?? parsedFrom.username;
    const pwd = await promptMissingPasswordIfNeeded({
      username: effectiveFromUser,
      envValue: input.fromPassword,
      labelZh: `请输入源库账号 '${effectiveFromUser ?? ''}' 的密码 (无回显)`,
      labelEn: `Enter password for source user '${effectiveFromUser ?? ''}' (masked)`,
      envName: 'CODD_FROM_PASSWORD',
      json,
      locale,
    });
    source = {
      kind: 'uri',
      uri: input.from!,
      ...(effectiveFromUser ? { username: effectiveFromUser } : {}),
      ...(pwd !== undefined ? { password: pwd } : {}),
      ...(input.fromAuthSource ? { authSource: input.fromAuthSource } : {}),
      ...(input.fromAuthMechanism
        ? { authMechanism: input.fromAuthMechanism }
        : {}),
      ...(input.fromSsh ? { sshTarget: input.fromSsh } : {}),
    };
  }

  let target: MigrateTarget;
  if (isMongoUri(input.to)) {
    const parsedTo = parseMongoUri(input.to, locale);
    const effectiveToUser = input.toUser ?? parsedTo.username;
    const pwd = await promptMissingPasswordIfNeeded({
      username: effectiveToUser,
      envValue: input.toPassword,
      labelZh: `请输入目标库账号 '${effectiveToUser ?? ''}' 的密码 (无回显)`,
      labelEn: `Enter password for target user '${effectiveToUser ?? ''}' (masked)`,
      envName: 'CODD_TO_PASSWORD',
      json,
      locale,
    });
    target = {
      kind: 'uri',
      uri: input.to,
      ...(effectiveToUser ? { username: effectiveToUser } : {}),
      ...(pwd !== undefined ? { password: pwd } : {}),
      ...(input.toAuthSource ? { authSource: input.toAuthSource } : {}),
      ...(input.toSsh ? { sshTarget: input.toSsh } : {}),
    };
  } else {
    const resolvedManifest =
      resolveManifestLookupPath(input.to, {
        localDir: ws.localDir,
        globalIndexFile: ws.globalIndexFile,
        locale,
      }) ?? input.to;
    let resolvedRootPwd = input.toPassword;
    if (!resolvedRootPwd && !json && stdin.isTTY && stdout.isTTY) {
      try {
        const probe = loadCoddMigrationTarget({
          manifestPath: resolvedManifest,
          workDir: ws.workDir,
          mappings: [],
          ...(input.toSsh ? { sshTargetOverride: input.toSsh } : {}),
          ...(input.toHost ? { hostOverride: input.toHost } : {}),
          env,
          allowMissingRootPassword: true,
          locale,
        });
        if (!probe.rootPassword) {
          resolvedRootPwd = await promptMissingPasswordIfNeeded({
            username: probe.rootUsername,
            envValue: undefined,
            labelZh: `请输入目标实例 ${probe.deployId} 的 root 密码 (无回显)`,
            labelEn: `Enter root password for target ${probe.deployId} (masked)`,
            envName: 'CODD_TO_PASSWORD',
            json,
            locale,
          });
        }
      } catch {
        // 清单/锁解析异常留给 migrateDatabase 统一上报
      }
    }
    target = {
      kind: 'codd-manifest',
      manifestPath: resolvedManifest,
      workDir: ws.workDir,
      ...(input.toSsh ? { sshTarget: input.toSsh } : {}),
      ...(input.toHost ? { hostOverride: input.toHost } : {}),
      ...(resolvedRootPwd !== undefined
        ? { rootPassword: resolvedRootPwd }
        : {}),
      env,
    };
  }

  return { source, target, defaultFromDb };
};

/** 执行 `codd migrate` 子命令并返回退出码 (`0` 成功, 抛异常由顶层统一收口 `1` / `130`) */
export const runMigrateCommand = async (opts: {
  argv: readonly string[];
  locale: Locale;
  json: boolean;
  env?: NodeJS.ProcessEnv;
}): Promise<number> => {
  const env = opts.env ?? process.env;
  const flags = parseMigrateArgs(opts.argv, opts.locale, opts.json);
  const locale = opts.locale;
  setCoddLocale(locale);

  if (flags.help) {
    if (flags.json) {
      stdout.write(
        `${JSON.stringify({ ok: true, help: capturePlainMigrateUsage(locale) }, null, 2)}\n`,
      );
    } else {
      printMigrateUsage(locale);
    }
    return 0;
  }

  const ws = resolveCliWorkspace({ local: flags.local, locale, env });
  const input = await resolveInteractiveOrFlagInputs(flags, ws, env, locale);
  const { source, target, defaultFromDb } = await buildSourceAndTarget({
    input,
    ws,
    env,
    json: flags.json,
    locale,
  });
  const mappings = parseDbMappings({
    fromDb: input.fromDb,
    toDb: input.toDb,
    maps: input.maps,
    defaultFromDb,
    locale,
  });

  const migrateOpts: MigrateOptions = {
    source,
    target,
    mappings,
    include: input.includes,
    exclude: input.excludes,
    dryRun: input.dryRun,
    stream: input.stream,
    oplog: input.oplog,
    drop: input.drop,
    stripDeprecatedIndexOptions: flags.stripDeprecatedIndexOptions,
    noIndexRestore: flags.noIndexRestore,
    keepArchive: flags.keepArchive,
    postBackup: input.postBackup,
    tools: flags.tools,
    ...(flags.toolsImage ? { toolsImage: flags.toolsImage } : {}),
    locale,
    rejectInlineUriPassword: true,
    confirmDrop: createDropConfirmer(flags.yes, flags.json, locale),
    onProgress: (ev) => {
      stderr.write(`  [${ev.stage}/5] ${sanitizeCliText(ev.message)}\n`);
    },
  };

  let result;
  try {
    result = await migrateDatabase(migrateOpts);
  } catch (err) {
    if (
      !flags.json &&
      err instanceof MigrateError &&
      err.details?.preflight !== undefined
    ) {
      const pre = err.details.preflight as MigratePreflightReport;
      printMigratePreflightSummary(pre);
      for (const r of pre.risks) {
        if (r.severity === 'warn') {
          console.log('');
          printAlert('warn', sanitizeCliText(r.message));
        }
      }
    }
    throw err;
  }

  if (flags.json) {
    stdout.write(`${JSON.stringify(result, null, 2)}\n`);
    return 0;
  }

  printMigrateOutcome(result);
  return 0;
};
