/**
 * `@iyowei/codd` 部署包生成主编排器: 上游供 `@iyowei/codd-cli` 与编程式调用,
 * 下游依次编排 `validate.ts` -> `formulas.ts` -> `state.ts` -> `emit-podman.ts` / `emit-k8s.ts`。
 *
 * 路径与写盘约束: 内置模板相对包根解析 (`assets/template/`), 而清单、`dist/` 与 `.codd-state/`
 * 相对 `workDir` 解析; 缺省 `hardware` 回退 2C/2G/32G 并记告警; `dryRun` 不加锁不写盘,
 * 正式生成在 `withStateLock` 排他锁内执行并以 `0600` 原子写状态与凭证文件。
 */
import { randomBytes } from 'node:crypto';
import {
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  rmSync,
} from 'node:fs';
import { basename, isAbsolute, join, resolve, sep } from 'node:path';

import { resolveTemplateRoot } from './assets.ts';
import { emitK8sBundle } from './emit-k8s.ts';
import { emitPodmanBundles } from './emit-podman.ts';
import { type HardwareSpec, computeSizing } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { resolveServerBackupDir } from './ssh.ts';
import { assertSafeStateDir } from './state-guard.ts';
import {
  loadOrUpdateState,
  prepareStateDir,
  withStateLock,
  writeSecretFile,
} from './state.ts';
import {
  ConfigError,
  type DeployManifest,
  type GenerateOptions,
  type GenerateResult,
  type GenerateState,
  type RotateMode,
} from './types.ts';
import { validateManifest } from './validate.ts';

const DEFAULT_HARDWARE: HardwareSpec = {
  cpuCores: 2,
  memoryGb: 2,
  diskGb: 32,
  workload: 'balanced',
};

const rotateAllWarning = (locale?: CoddLocale): string =>
  loc(
    locale,
    '已启用 --rotate-all 重置管理员 root 密码与 keyFile, 若目标服务器已有运行中的数据库卷, 请勿直接重启覆盖, 应先在旧集群内完成改密或仅用于全新部署',
    '--rotate-all resets the root password and keyFile; do not restart directly over an existing database volume — rotate credentials inside the running cluster first or use for fresh deployments only',
  );

const loadManifestInput = (
  workDir: string,
  options: GenerateOptions,
): DeployManifest => {
  if (options.manifest) {
    return options.manifest;
  }
  const manifestPath = resolve(workDir, options.manifestPath ?? 'deploy.json');
  if (!existsSync(manifestPath)) {
    throw new ConfigError(
      loc(
        options.locale,
        `找不到清单文件 ${manifestPath}, 请运行 codd wizard 打开交互式向导、执行 codd init 导出模板, 或通过 manifest 选项直接传入清单对象`,
        `Manifest file not found: ${manifestPath}. Run 'codd wizard' for the interactive wizard, 'codd init' to export templates, or pass a manifest object.`,
      ),
    );
  }
  try {
    return JSON.parse(readFileSync(manifestPath, 'utf8')) as DeployManifest;
  } catch (err) {
    const detail = err instanceof Error ? err.message : String(err);
    throw new ConfigError(
      loc(
        options.locale,
        `解析 JSON 清单文件失败 (${manifestPath}): ${detail}`,
        `Failed to parse JSON manifest (${manifestPath}): ${detail}`,
      ),
    );
  }
};

const buildBackupDirs = (
  manifest: DeployManifest,
  stackPrefix: string,
  fingerprint: string,
): string[] => {
  const backupDirs: string[] = [];
  if (manifest.mode !== 'single' && manifest.mode !== 'replica-set') {
    return backupDirs;
  }
  const nodes = manifest.nodes!;
  for (let i = 0; i < nodes.length; i += 1) {
    const n = nodes[i]!;
    const fallbackName = manifest.mode === 'single' ? 'main' : `node${i + 1}`;
    const nodeName = n.name || fallbackName;
    const nodeSuffix = manifest.mode === 'replica-set' ? nodeName : undefined;
    backupDirs.push(
      resolveServerBackupDir(
        n.backupDir,
        stackPrefix,
        manifest.name,
        fingerprint,
        nodeSuffix,
      ),
    );
  }
  return backupDirs;
};

const buildBaseCredLines = (
  deployId: string,
  port: number,
  sizing: ReturnType<typeof computeSizing>,
  manifest: DeployManifest,
  state: GenerateState,
  locale?: CoddLocale,
): string[] => [
  loc(
    locale,
    `# Codd 生成凭证 (${deployId})`,
    `# Codd Generated Credentials (${deployId})`,
  ),
  `HARDWARE=${sizing.hardwareSummary}`,
  `FORMULAS=${sizing.formulaSummary}`,
  `FINGERPRINT=${state.fingerprint}`,
  `PORT=${port}`,
  `ROOT_USER=${state.rootUsername}`,
  `ROOT_PASSWORD=${state.rootPassword}`,
  `BACKUP_USER=${state.backupUsername}`,
  `BACKUP_PASSWORD=${state.backupPassword}`,
  '',
  loc(locale, '# 各业务库账号与密码:', '# Application Database Credentials:'),
  ...manifest.apps.map(
    (a) => `- ${a.db}: user=${a.user} password=${state.appPasswords[a.db]}`,
  ),
  '',
];

interface SwappedBundleEntry {
  targetDir: string;
  backupDir: string;
  hadPrevious: boolean;
}

const rollbackSwappedBundles = (
  swapped: readonly SwappedBundleEntry[],
): void => {
  for (let i = swapped.length - 1; i >= 0; i -= 1) {
    const item = swapped[i]!;
    try {
      if (existsSync(item.targetDir)) {
        rmSync(item.targetDir, { recursive: true, force: true });
      }
      if (item.hadPrevious && existsSync(item.backupDir)) {
        renameSync(item.backupDir, item.targetDir);
      }
    } catch {
      // 尽力回滚其余目录
    }
  }
};

const restoreSecretFileBestEffort = (
  filePath: string,
  prevRaw: string | null,
): void => {
  try {
    if (prevRaw !== null) {
      writeSecretFile(filePath, prevRaw, 0o600);
    } else {
      rmSync(filePath, { force: true });
    }
  } catch {
    // 尽力恢复原状态或凭证文件
  }
};

const swapSingleBundle = (
  stagedDir: string,
  targetDir: string,
  backupDir: string,
): SwappedBundleEntry => {
  const hadPrevious = existsSync(targetDir);
  if (hadPrevious) renameSync(targetDir, backupDir);
  try {
    renameSync(stagedDir, targetDir);
  } catch (err) {
    if (hadPrevious && existsSync(backupDir) && !existsSync(targetDir)) {
      try {
        renameSync(backupDir, targetDir);
      } catch {
        // 尽力回滚单个目录
      }
    }
    throw err;
  }
  return { targetDir, backupDir, hadPrevious };
};

const commitStagedBundles = (opts: {
  stagingOutDir: string;
  outDir: string;
  bundleDirs: readonly string[];
  stateFile: string;
  credentialsFile: string;
  prevStateRaw: string | null;
  prevCredsRaw: string | null;
  nextStateRaw: string;
  nextCredsRaw: string;
}): void => {
  const {
    stagingOutDir,
    outDir,
    bundleDirs,
    stateFile,
    credentialsFile,
    prevStateRaw,
    prevCredsRaw,
    nextStateRaw,
    nextCredsRaw,
  } = opts;
  const backupOutDir = join(
    outDir,
    `.codd-backup-${process.pid}-${randomBytes(6).toString('hex')}`,
  );
  mkdirSync(backupOutDir, { recursive: true });
  const swapped: SwappedBundleEntry[] = [];
  let wroteState = false;
  let wroteCreds = false;

  try {
    writeSecretFile(stateFile, nextStateRaw, 0o600);
    wroteState = true;
    writeSecretFile(credentialsFile, nextCredsRaw, 0o600);
    wroteCreds = true;

    for (const targetDir of bundleDirs) {
      const dirName = basename(targetDir);
      swapped.push(
        swapSingleBundle(
          join(stagingOutDir, dirName),
          targetDir,
          join(backupOutDir, dirName),
        ),
      );
    }
  } catch (err) {
    rollbackSwappedBundles(swapped);
    if (wroteState) restoreSecretFileBestEffort(stateFile, prevStateRaw);
    if (wroteCreds) restoreSecretFileBestEffort(credentialsFile, prevCredsRaw);
    throw err;
  } finally {
    rmSync(backupOutDir, { recursive: true, force: true });
  }
};

const appendWireCompressionHints = (
  credLines: string[],
  locale?: CoddLocale,
): void => {
  credLines.push(
    '',
    loc(
      locale,
      '# 传输压缩 (可选): 服务端已启用 snappy,zstd,zlib; 默认连接串省略 compressors 以兼容 Compass 与零依赖驱动',
      '# Wire compression (optional): server enables snappy,zstd,zlib; omitted by default for Compass and zero-dependency driver compatibility',
    ),
    loc(
      locale,
      '# 如需开启压缩, 可在连接串末尾追加 &compressors=zlib (Compass/各语言原生内置) 或安装 @mongodb-js/zstd 后追加 &compressors=zstd',
      '# To enable, append &compressors=zlib (built-in for Compass/drivers) or install @mongodb-js/zstd and append &compressors=zstd',
    ),
  );
};

const joinRawUncollapsed = (base: string, rel: string): string => {
  if (isAbsolute(rel) || /^[A-Za-z]:/.test(rel)) return rel;
  const trimmedBase = base.replace(/[/\\]+$/, '');
  return trimmedBase === '' ? `${sep}${rel}` : `${trimmedBase}${sep}${rel}`;
};

/**
 * 执行完整部署包生成 (或 `--dry-run` 校验与公式测算), 返回汇总结果 `GenerateResult`。
 *
 * ### 数据流转示例
 * ```text
 * Input:  options = { workDir: '/work', manifestPath: 'deploy.json', outDir: 'dist', rotate: 'none' }
 * Step 1: 解析模板根 -> 读取 deploy.json -> validateManifest 校验 -> computeSizing 推导硬件参数
 * Step 2: 若 dryRun=true, 纯内存合并状态并返回预览结果 (bundleDirs=[], 不写盘不加锁)
 * Step 3: prepareStateDir(.codd-state, 0700) -> withStateLock 加锁 -> loadOrUpdateState 合并指纹与凭证
 * Step 4: 按 mode 分流 emitPodmanBundles 或 emitK8sBundle -> 0600 原子写 state.json 与 credentials.txt
 * Output: GenerateResult { deployId, mode, fingerprint, sizing, bundleDirs, backupDirs, stateFile, credentialsFile, warnings, nextSteps }
 * ```
 */
export const generateBundle = (
  options: GenerateOptions = {},
): GenerateResult => {
  const locale = options.locale;
  const workDir = resolve(options.workDir ?? options.rootDir ?? process.cwd());
  const resolvedTemplateOverride = options.templateDir
    ? resolve(workDir, options.templateDir)
    : undefined;
  const templateRoot = resolveTemplateRoot(
    resolvedTemplateOverride,
    import.meta.url,
    locale,
  );
  const podmanTplDir = join(templateRoot, 'podman');

  const rawState = joinRawUncollapsed(
    workDir,
    options.stateDir ?? '.codd-state',
  );
  const rawOut = joinRawUncollapsed(workDir, options.outDir ?? 'dist');
  // 必须先按未折叠原始拼写逐段检验符号链接, 防止 `resolve()` 提前消去 `link/..`
  assertSafeStateDir(rawState, locale);
  if (!options.dryRun) assertSafeStateDir(rawOut, locale);
  const outDir = resolve(workDir, options.outDir ?? 'dist');
  const stateDir = resolve(workDir, options.stateDir ?? '.codd-state');
  const rotate: RotateMode = options.rotate ?? 'none';

  const manifest = loadManifestInput(workDir, options);
  const warnings = validateManifest(manifest, locale);
  const hw = manifest.hardware ?? DEFAULT_HARDWARE;
  if (!manifest.hardware) {
    warnings.push(
      loc(
        locale,
        '未显式指定 hardware, 已采用通用 2C / 2G / 32G 起步基线推导参数',
        'hardware not specified; defaulted to the 2C / 2G / 32G starter baseline for sizing',
      ),
    );
  }
  const sizing = computeSizing(hw, locale);
  warnings.push(...sizing.warnings);

  const deployId = `${manifest.mode}-${manifest.name}`;
  const stateFile = join(stateDir, `${deployId}.state.json`);
  const credentialsFile = join(stateDir, `${deployId}.credentials.txt`);
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
  const port = manifest.port ?? 27117;

  if (options.dryRun) {
    const hadPrevState = existsSync(stateFile);
    if (rotate === 'all' && hadPrevState) {
      warnings.push(rotateAllWarning(locale));
    }
    const state = loadOrUpdateState(
      stateFile,
      manifest,
      rotate,
      Boolean(options.newFingerprint),
      locale,
    );
    return {
      deployId,
      mode: manifest.mode,
      fingerprint: state.fingerprint,
      sizing,
      bundleDirs: [],
      backupDirs: buildBackupDirs(manifest, stackPrefix, state.fingerprint),
      stateFile,
      credentialsFile,
      warnings,
      nextSteps: [
        loc(
          locale,
          '--dry-run 校验与公式测算通过, 未写出文件',
          '--dry-run validation and sizing preview passed; no files written',
        ),
      ],
    };
  }

  mkdirSync(outDir, { recursive: true });
  prepareStateDir(stateDir);

  return withStateLock(
    stateFile,
    () => {
      const hadPrevState = existsSync(stateFile);
      if (rotate === 'all' && hadPrevState) {
        warnings.push(rotateAllWarning(locale));
      }
      const state = loadOrUpdateState(
        stateFile,
        manifest,
        rotate,
        Boolean(options.newFingerprint),
        locale,
      );
      const bundleDirs: string[] = [];
      const backupDirs = buildBackupDirs(
        manifest,
        stackPrefix,
        state.fingerprint,
      );
      const nextSteps: string[] = [];
      const credLines = buildBaseCredLines(
        deployId,
        port,
        sizing,
        manifest,
        state,
        locale,
      );

      const prevStateRaw = hadPrevState
        ? readFileSync(stateFile, 'utf8')
        : null;
      const prevCredsRaw = existsSync(credentialsFile)
        ? readFileSync(credentialsFile, 'utf8')
        : null;
      const stagingOutDir = join(
        outDir,
        `.codd-staging-${process.pid}-${randomBytes(6).toString('hex')}`,
      );
      mkdirSync(stagingOutDir, { recursive: true });

      try {
        if (manifest.mode === 'single' || manifest.mode === 'replica-set') {
          emitPodmanBundles({
            podmanTplDir,
            outDir,
            stagingOutDir,
            deployId,
            manifest,
            hw,
            sizing,
            state,
            backupDirs,
            bundleDirs,
            credLines,
            nextSteps,
            warnings,
            locale,
          });
        } else {
          emitK8sBundle({
            helmTplDir: join(templateRoot, 'helm'),
            outDir,
            stagingOutDir,
            deployId,
            manifest,
            sizing,
            state,
            bundleDirs,
            credLines,
            nextSteps,
            locale,
          });
        }

        appendWireCompressionHints(credLines, locale);
        commitStagedBundles({
          stagingOutDir,
          outDir,
          bundleDirs,
          stateFile,
          credentialsFile,
          prevStateRaw,
          prevCredsRaw,
          nextStateRaw: `${JSON.stringify(state, null, 2)}\n`,
          nextCredsRaw: `${credLines.join('\n')}\n`,
        });
      } finally {
        rmSync(stagingOutDir, { recursive: true, force: true });
      }

      if (process.platform === 'win32') {
        warnings.push(
          loc(
            locale,
            '当前在 Windows 环境写出敏感凭证文件 (.env / .codd-state / create-secret.sh), POSIX 0600/0700 权限不会在 NTFS 上强制生效, 请通过 icacls 核查目录 ACL 仅限当前用户访问',
            'Sensitive credential files (.env / .codd-state / create-secret.sh) were written on Windows where POSIX 0600/0700 permissions are not enforced on NTFS; verify directory ACLs with icacls to restrict access to the current user',
          ),
        );
      }

      return {
        deployId,
        mode: manifest.mode,
        fingerprint: state.fingerprint,
        sizing,
        bundleDirs,
        backupDirs,
        stateFile,
        credentialsFile,
        warnings,
        nextSteps,
      };
    },
    locale,
  );
};
