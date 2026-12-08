/**
 * redd CLI 实例盘点视图 (`redd ls` / `redd list`, 支持 `--local` 与 `--json`, 零明文凭据)。
 */
import { stdout } from 'node:process';

import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import { formatEndpointConflictWarning } from '@iyowei/db-state';

import {
  type WorkspaceInstanceStatus,
  type WorkspaceInstanceSummary,
  type WorkspaceInventory,
  scanGlobalInventory,
  scanLocalInventory,
} from './cli-list-scan.ts';
import {
  palette,
  printAlert,
  printHeader,
  printSummaryCard,
} from './ui/index.ts';

export {
  type WorkspaceInstanceStatus,
  type WorkspaceInstanceSummary,
  type WorkspaceInventory,
  scanGlobalInventory,
  scanLocalInventory,
};

const formatStatusBadge = (
  item: WorkspaceInstanceSummary,
  locale: Locale,
): string => {
  const statusMap: Record<WorkspaceInstanceStatus, string> = {
    active: t(locale, '正常 (active)', 'Active'),
    'global-only': t(locale, '全局托管 (global-only)', 'Global-only'),
    'manifest-missing': t(
      locale,
      '清单缺失 (manifest-missing)',
      'Manifest missing',
    ),
    'lock-missing': t(locale, '锁文件缺失 (lock-missing)', 'Lock missing'),
    'manifest-only': t(locale, '未生成 (manifest-only)', 'Manifest only'),
    invalid: t(locale, '状态异常 (invalid)', 'Invalid'),
  };
  return [statusMap[item.status], item.deployId, item.fingerprint]
    .filter(Boolean)
    .join(' · ');
};

/** 渲染 `redd ls` / `redd list` 输出 (支持 `--json` 与中英双语终端卡片) */
export const printWorkspaceInventory = (
  inv: WorkspaceInventory,
  json: boolean,
  locale: Locale,
): void => {
  if (json) {
    stdout.write(`${JSON.stringify({ ok: true, ...inv }, null, 2)}\n`);
    return;
  }

  const scopeLabel =
    inv.scope === 'local'
      ? t(locale, '当前目录 (--local)', 'Local Directory (--local)')
      : t(locale, '全局索引 (XDG State)', 'Global Index (XDG State)');
  printHeader(
    t(
      locale,
      `Redis 8 实例总览 (${scopeLabel})`,
      `Redis 8 Instances (${scopeLabel})`,
    ),
    inv.scope === 'local'
      ? t(locale, `扫描目录: ${inv.workDir}`, `Directory: ${inv.workDir}`)
      : t(locale, `全局索引: ${inv.indexFile}`, `Index file: ${inv.indexFile}`),
  );

  for (const conflict of inv.conflicts) {
    console.log('');
    printAlert('warn', formatEndpointConflictWarning(conflict, locale));
  }

  if (inv.instances.length === 0) {
    console.log('');
    printAlert(
      'warn',
      inv.scope === 'local'
        ? t(
            locale,
            '当前目录暂无 Redis 清单。运行 redd wizard 创建新实例, 或运行 redd ls 查看全局索引。',
            'No Redis manifests in the current directory. Run "redd wizard" to create one or "redd ls" for the global index.',
          )
        : t(
            locale,
            '全局索引暂无已登记实例。运行 redd wizard 创建新实例, 或运行 redd init 导出模板。',
            'No registered instances in the global index. Run "redd wizard" to create one or "redd init" to export starter templates.',
          ),
    );
    console.log('');
    return;
  }

  for (const item of inv.instances) {
    const title = sanitizeCliText(
      item.manifestFile ?? item.deployId ?? item.fingerprint ?? '(unknown)',
    );
    const rows: Array<[string, string]> = [];
    if (item.manifestPath) {
      rows.push([t(locale, '声明清单', 'Manifest'), item.manifestPath]);
    }
    if (item.lockPath) {
      rows.push([t(locale, '无敏伴生锁', 'Lock File'), item.lockPath]);
    }
    if (item.endpoints.length > 0) {
      rows.push([
        t(locale, '端点摘要', 'Endpoints'),
        item.endpoints
          .map((e) => `${e.hostKey}:${e.port} (${e.kind})`)
          .join(', '),
      ]);
    }
    if (item.error) {
      rows.push([t(locale, '异常原因', 'Error'), item.error]);
    }
    printSummaryCard(title, formatStatusBadge(item, locale), rows);
    console.log('');
  }

  console.log(
    `  ${palette.muted(
      t(
        locale,
        `共 ${inv.instances.length} 项 · 冲突 ${inv.conflicts.length} 项 · 加 --local 仅看当前目录 · 加 --json 输出机器可读格式`,
        `Total: ${inv.instances.length} · Conflicts: ${inv.conflicts.length} · pass --local for cwd · pass --json for machine-readable output`,
      ),
    )}`,
  );
  console.log('');
};

/** 空白目录进入向导时的 1 行非阻塞提示 (来自全局非敏感索引) */
export const formatExistingGlobalHint = (
  stateDir: string,
  locale: Locale,
): string | null => {
  const inv = scanGlobalInventory({ stateDir, workDir: stateDir, locale });
  const active = inv.instances.filter((i) => i.status !== 'lock-missing');
  if (active.length === 0) return null;
  const preview = active
    .slice(0, 3)
    .map((i) => i.manifestFile ?? i.name ?? i.fingerprint ?? '')
    .filter(Boolean)
    .join(', ');
  const extra = active.length > 3 ? ` +${active.length - 3}` : '';
  return t(
    locale,
    `全局索引已有 ${active.length} 个实例: ${preview}${extra} (运行 redd ls 查看详情, 或继续在下方创建新实例)`,
    `Global index already tracks ${active.length} instance(s): ${preview}${extra} (run 'redd ls' for details, or continue below to create a new one)`,
  );
};
