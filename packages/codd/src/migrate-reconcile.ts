/**
 * `codd migrate` 阶段 4 (目标业务账号后置对账验真) 编排器。
 */
import { type CoddLocale, loc } from './locale.ts';
import type { CleanupManager } from './migrate-exec.ts';
import type { PreflightContext } from './migrate-preflight.ts';
import { verifyTargetDbWithAppAccount } from './migrate-probe.ts';
import {
  type DbMapping,
  type DbReconcileReport,
  MigrateError,
  type MigrateOptions,
} from './migrate-types.ts';
import { buildMongoConnectionUri, parseMongoUri } from './migrate-uri.ts';
import { assertNotCancelled } from './migrate-validate.ts';

const formatReconcileFailure = (
  report: DbReconcileReport,
  locale?: CoddLocale,
): string => {
  const parts: string[] = [];
  if (report.missingCollections.length > 0) {
    parts.push(
      loc(
        locale,
        `缺失集合: ${report.missingCollections.join(', ')}`,
        `missing collections: ${report.missingCollections.join(', ')}`,
      ),
    );
  }
  for (const c of report.collections) {
    if (c.ok) continue;
    const sub: string[] = [];
    if (!c.docsMatched) {
      sub.push(
        `docs expected=${String(c.expectedDocs)} actual=${String(c.actualDocs)}`,
      );
    }
    if (!c.indexesMatched) {
      sub.push(
        `indexes missing=[${c.missingIndexes.join(',')}] extra=[${c.extraIndexes.join(',')}]`,
      );
    }
    parts.push(`${c.collection} (${sub.join('; ')})`);
  }
  return loc(
    locale,
    `后置对账验真失败 (${report.fromDb} -> ${report.toDb}, 账号 ${report.verifiedWithUser}): ${parts.join(' | ')}`,
    `Post-restore reconciliation failed (${report.fromDb} -> ${report.toDb}, user ${report.verifiedWithUser}): ${parts.join(' | ')}`,
  );
};

export const runReconcileStage = async (opts: {
  options: MigrateOptions;
  ctx: PreflightContext;
  mappings: readonly DbMapping[];
  cleanup: CleanupManager;
}): Promise<DbReconcileReport[]> => {
  const { options, ctx, mappings, cleanup } = opts;
  const locale = options.locale;
  const reconciled: DbReconcileReport[] = [];

  for (const mapping of mappings) {
    assertNotCancelled(cleanup, locale);
    let verifyUri: string;
    let verifiedWithUser: string;
    let verifiedWithAuthSource: string;

    if (ctx.coddTarget) {
      const appCred = ctx.coddTarget.apps[mapping.toDb]!;
      if (appCred.password) {
        verifiedWithUser = appCred.user;
        verifiedWithAuthSource = mapping.toDb;
        const appBaseParsed = parseMongoUri(
          `mongodb://${ctx.coddTarget.connectHost}:${ctx.coddTarget.hostPort}/${encodeURIComponent(mapping.toDb)}?authSource=${encodeURIComponent(mapping.toDb)}`,
          locale,
        );
        verifyUri = buildMongoConnectionUri({
          parsed: appBaseParsed,
          username: appCred.user,
          password: appCred.password,
          authSource: mapping.toDb,
          database: mapping.toDb,
          ...(ctx.targetTunnel
            ? {
                overrideHostPort: {
                  host: ctx.targetTunnel.localHost,
                  port: ctx.targetTunnel.localPort,
                },
                forceDirectConnection: true,
              }
            : {
                forceDirectConnection:
                  ctx.backend.requiresRemoteArchiveTransfer ||
                  ctx.coddTarget.mode === 'single' ||
                  ctx.coddTarget.mode === 'k8s-single' ||
                  Boolean(
                    options.target.kind === 'codd-manifest' &&
                    options.target.hostOverride,
                  ),
              }),
        });
      } else {
        verifiedWithUser = ctx.coddTarget.rootUsername;
        verifiedWithAuthSource = 'admin';
        verifyUri = ctx.targetAdminUri;
        ctx.warnings.push(
          loc(
            locale,
            `阶段 4 告警 (${mapping.toDb}): 未提供目标业务账号 '${appCred.user}' 密码 (未读到 .env.secrets / K8s Secret 且未提供 CODD_TO_APP_PASSWORD), 已降级使用 root 账号核对集合/文档数/索引 (跳过目标业务账号独立登录验证)`,
            `Stage 4 warning (${mapping.toDb}): target app user '${appCred.user}' password unavailable (neither .env.secrets/K8s Secret nor CODD_TO_APP_PASSWORD provided); degraded to root account for collection/doc/index reconciliation (skipped isolated app-user login check)`,
          ),
        );
      }
    } else {
      verifiedWithUser =
        options.target.kind === 'uri'
          ? (options.target.username ??
            ctx.dstParsed?.username ??
            '(anonymous)')
          : '(anonymous)';
      verifiedWithAuthSource =
        options.target.kind === 'uri'
          ? (options.target.authSource ??
            ctx.dstParsed?.params.authSource ??
            'admin')
          : 'admin';
      verifyUri = ctx.targetAdminUri;
    }

    const report = await verifyTargetDbWithAppAccount({
      backend: ctx.backend,
      verifyUri,
      fromDb: mapping.fromDb,
      toDb: mapping.toDb,
      verifiedWithUser,
      verifiedWithAuthSource,
      expectedCollections:
        options.source.kind === 'uri'
          ? (ctx.filteredSourceColls[mapping.fromDb] ?? [])
          : null,
      noIndexRestore: Boolean(options.noIndexRestore),
      secrets: ctx.secrets,
    });
    reconciled.push(report);
    if (!report.ok) {
      throw new MigrateError(
        'RECONCILE_FAILED',
        formatReconcileFailure(report, locale),
        { reconcileReport: report },
      );
    }
  }
  return reconciled;
};
