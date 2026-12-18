/**
 * `dist/` 首次凭据文件 (`.env.secrets` / `create-secret.sh`) 跨二次更新的防误删保留与清理提示原语。
 * - 纯非敏感二次更新 (`scenario === 'update'` 且非外部 Secret) 时: 若旧 `dist/` 已存在常规首次凭据文件,
 *   原样复制保留并强制收紧 `0600`/`0700` 权限 (拒绝符号链接), 避免首次部署前反复改配置导致已保存口令作废;
 * - 增量加账号或 `--rotate`/`--rotate-all` 时: 旧凭据文件已与新凭据失配, 移除并给出 `--bootstrap` 引导告警。
 */
import {
  chmodSync,
  closeSync,
  existsSync,
  constants as fsConstants,
  lstatSync,
  openSync,
  readFileSync,
  writeFileSync,
} from 'node:fs';
import { basename, join } from 'node:path';

import { assertSafeStateDir } from './fs-guard.ts';
import { DbStateError, type DbStateLocale, dbLoc } from './types.ts';

const INITIAL_DIST_SECRET_NAMES = ['.env.secrets', 'create-secret.sh'] as const;

/** 推导本次更新是否应保留旧 `dist/` 中已有的首次凭据文件 (仅纯非敏感 `update` 且非外部 Secret 时启用) */
export function resolvePreserveDistSecretFiles(opts: {
  hasPrevLock: boolean;
  emitSecrets: boolean;
  scenario: string;
  isPodman: boolean;
  usesExternalSecret: boolean;
}): readonly string[] | undefined {
  if (
    !opts.hasPrevLock ||
    opts.emitSecrets ||
    opts.scenario !== 'update' ||
    opts.usesExternalSecret
  ) {
    return undefined;
  }
  return opts.isPodman ? ['.env.secrets'] : ['create-secret.sh'];
}

/** 探测旧产物目录中尚未清理的初始敏感凭据文件名 (仅计常规非符号链接文件) */
export function detectLeftoverDistSecrets(
  bundleDirs: readonly string[],
): string[] {
  const found: string[] = [];
  for (const targetDir of bundleDirs) {
    for (const name of INITIAL_DIST_SECRET_NAMES) {
      const abs = join(targetDir, name);
      if (!existsSync(abs)) continue;
      try {
        const st = lstatSync(abs);
        if (st.isFile() && !st.isSymbolicLink() && !found.includes(name)) {
          found.push(name);
        }
      } catch {
        // ignore unreadable entries
      }
    }
  }
  return found;
}

/** 将旧备份目录中的常规首次凭据文件安全复制回新目录并收紧权限 (保留备份完整以支持失败回滚) */
export function preserveRegularDistSecrets(
  backupDir: string,
  targetDir: string,
  secretNames: readonly string[],
  preserved: string[],
): void {
  assertSafeStateDir(backupDir);
  assertSafeStateDir(targetDir);
  const noFollow =
    typeof fsConstants.O_NOFOLLOW === 'number' ? fsConstants.O_NOFOLLOW : 0;
  for (const name of secretNames) {
    const prevPath = join(backupDir, name);
    const nextPath = join(targetDir, name);
    let prevStat;
    try {
      prevStat = lstatSync(prevPath);
    } catch {
      continue;
    }
    if (!prevStat.isFile() || prevStat.isSymbolicLink()) continue;
    let nextExists = false;
    try {
      const nextStat = lstatSync(nextPath);
      nextExists = true;
      if (nextStat.isSymbolicLink() || !nextStat.isFile()) {
        throw new DbStateError(
          dbLoc(
            undefined,
            `拒绝向符号链接或非常规文件写入首次凭据: ${nextPath}`,
            `Refused to write initial secret through symlink or non-regular file: ${nextPath}`,
          ),
        );
      }
    } catch (err) {
      if (err instanceof DbStateError) throw err;
      if ((err as NodeJS.ErrnoException).code !== 'ENOENT') throw err;
    }
    if (nextExists) continue;
    const fdIn = openSync(prevPath, fsConstants.O_RDONLY + noFollow);
    let bytes: Buffer;
    try {
      bytes = readFileSync(fdIn);
    } finally {
      closeSync(fdIn);
    }
    const mode = name === 'create-secret.sh' ? 0o700 : 0o600;
    const fdOut = openSync(
      nextPath,
      fsConstants.O_WRONLY +
        fsConstants.O_CREAT +
        fsConstants.O_EXCL +
        noFollow,
      mode,
    );
    try {
      writeFileSync(fdOut, bytes);
    } finally {
      closeSync(fdOut);
    }
    if (process.platform !== 'win32') {
      chmodSync(nextPath, mode);
    }
    if (!preserved.includes(name)) preserved.push(name);
  }
}

export function formatPreservedDistSecretsWarning(opts: {
  preservedFiles: readonly string[];
  isPodman: boolean;
  locale?: DbStateLocale;
}): string {
  const secretList = opts.preservedFiles.join(' / ');
  if (opts.isPodman) {
    return dbLoc(
      opts.locale,
      `检测到旧 dist/ 中仍存在首次凭据文件 (${secretList}), 本次非敏感更新已为你原样保留以防首次部署前修改配置导致已保存口令作废。若尚未首次部署, 上传时请去掉 --exclude='.env.secrets' 同步该文件 (上线确认后及时清理 dist/); 若服务器已在线运行, 请保留 --exclude='.env.secrets' 并清理本地 dist/`,
      `Preserved existing initial secret file (${secretList}) in dist/ so pre-deployment config edits do not invalidate your saved one-time credentials. For a first-time deploy, omit --exclude='.env.secrets' when uploading (then clean dist/ once healthy); if already live, keep --exclude='.env.secrets' and remove local dist/`,
    );
  }
  return dbLoc(
    opts.locale,
    `检测到旧 dist/ 中仍存在首次凭据脚本 (${secretList}), 本次非敏感更新已为你原样保留以防首次部署前修改配置导致已保存口令作废; 若集群尚未创建 Secret 可先执行该脚本 (部署确认后请及时清理本地 dist/)`,
    `Preserved existing initial secret script (${secretList}) in dist/ so pre-deployment config edits do not invalidate your saved one-time credentials; run it before deploy.sh if the cluster Secret does not exist yet, and remove local dist/ once verified`,
  );
}

export function formatRemovedDistSecretsWarning(opts: {
  removedFiles: readonly string[];
  fingerprint: string;
  lockFile: string;
  locale?: DbStateLocale;
}): string {
  const secretList = opts.removedFiles.join(' / ');
  const lockBase = basename(opts.lockFile);
  return dbLoc(
    opts.locale,
    `旧 dist/ 中存在未清理的初始凭据文件 (${secretList}), 本次更新已按「远端已持有凭据」策略将其移除以防误覆盖线上口令。若该实例尚未首次部署到服务器, 请附加 --bootstrap 重新生成含 ${secretList} 的首次安装包 (保留指纹 ${opts.fingerprint}), 或删除 ${lockBase} 后重跑`,
    `Removed stale initial secret file (${secretList}) from previous dist/ to protect live servers. If this instance has NOT been deployed yet, re-run with --bootstrap to re-emit an initial bundle with ${secretList} (keeping fingerprint ${opts.fingerprint}), or delete ${lockBase} and regenerate`,
  );
}

/** 统一编排 dist 凭据保留/清理检测与告警推送 (消除 codd/redd 重复样板) */
export function runDistSecretAwareCommit(opts: {
  hasPrevLock: boolean;
  emitSecrets: boolean;
  scenario: string;
  isPodman: boolean;
  usesExternalSecret: boolean;
  bundleDirs: readonly string[];
  fingerprint: string;
  lockFile: string;
  warnings: string[];
  locale?: DbStateLocale;
  commit: (preserveSecretFiles: readonly string[] | undefined) => {
    preservedSecrets: string[];
  };
}): void {
  const preserveSecretFiles = resolvePreserveDistSecretFiles({
    hasPrevLock: opts.hasPrevLock,
    emitSecrets: opts.emitSecrets,
    scenario: opts.scenario,
    isPodman: opts.isPodman,
    usesExternalSecret: opts.usesExternalSecret,
  });
  const removedSecretFiles =
    opts.hasPrevLock && !opts.emitSecrets && preserveSecretFiles === undefined
      ? detectLeftoverDistSecrets(opts.bundleDirs)
      : [];
  const { preservedSecrets } = opts.commit(preserveSecretFiles);
  if (preservedSecrets.length > 0) {
    opts.warnings.push(
      formatPreservedDistSecretsWarning({
        preservedFiles: preservedSecrets,
        isPodman: opts.isPodman,
        locale: opts.locale,
      }),
    );
  } else if (removedSecretFiles.length > 0) {
    opts.warnings.push(
      formatRemovedDistSecretsWarning({
        removedFiles: removedSecretFiles,
        fingerprint: opts.fingerprint,
        lockFile: opts.lockFile,
        locale: opts.locale,
      }),
    );
  }
}
