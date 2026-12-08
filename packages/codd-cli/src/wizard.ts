/**
 * 交互式 MongoDB 部署配置向导主编排器 (支持中英双语): 4 步顺序采集配置并实时预览硬件推导卡片。
 */
import {
  type AppInput,
  ConfigError,
  DNS_LABEL_RE,
  type DeployManifest,
  type DeployMode,
  type TargetSummary,
  computeSizing,
  digitalRoot,
  recommendSafePort,
} from '@iyowei/codd';
import {
  buildEndpointsFromTargets,
  collectActiveConflictCandidates,
  detectEndpointConflicts,
  formatEndpointConflictWarning,
} from '@iyowei/db-state';

import { ct, getCoddLocale } from './i18n.ts';
import {
  askText,
  closeSharedLineReader,
  printAlert,
  printFormulaCard,
  printHeader,
  printSection,
  selectOption,
} from './ui/index.ts';
import {
  type RunWizardOptions,
  maybeSaveManifest,
  normalizeManifestFileNameInput,
  validateManifestFileName,
  validateManifestFileNameInput,
} from './wizard-manifest-save.ts';
import {
  collectHardware,
  collectK8sConfig,
  collectPodmanNodes,
  validateAppsInput,
} from './wizard-steps.ts';

export {
  type RunWizardOptions,
  normalizeManifestFileNameInput,
  validateManifestFileName,
  validateManifestFileNameInput,
};

export interface WizardResult {
  manifest: DeployManifest;
  manifestPath?: string;
}

const buildPreviewTargets = (manifest: DeployManifest): TargetSummary[] => {
  const port = manifest.port ?? 27117;
  const hostPort = manifest.hostPort ?? port;
  if (manifest.mode === 'k8s-single' || manifest.mode === 'k8s-rs') {
    const k = manifest.k8s;
    const nodePort =
      k?.serviceType === 'NodePort' ? (k.nodePort ?? 30117) : k?.nodePort;
    return [
      {
        kind: 'k8s',
        namespace: k?.namespace ?? 'data',
        releaseName: k?.releaseName ?? manifest.name,
        secretName: k?.existingSecret ?? '',
        usesExternalSecret: Boolean(k?.existingSecret),
        port,
        ...(nodePort !== undefined ? { nodePort } : {}),
      },
    ];
  }
  return (manifest.nodes ?? []).map((n, idx) => ({
    kind: 'podman' as const,
    nodeName:
      n.name || (manifest.mode === 'single' ? 'main' : `node${idx + 1}`),
    os: n.os,
    host: n.host ?? '127.0.0.1',
    ...(n.sshTarget ? { sshTarget: n.sshTarget } : {}),
    bindIp: n.bindIp ?? '127.0.0.1',
    networkMode: manifest.networkMode ?? 'bridge',
    port,
    hostPort,
    bundleDirName: '',
    stackDir: '',
    backupDir: n.backupDir,
  }));
};

const warnWizardPortConflicts = (
  manifest: DeployManifest,
  options?: RunWizardOptions,
): void => {
  if (!options?.globalStateDir) return;
  try {
    const endpoints = buildEndpointsFromTargets(buildPreviewTargets(manifest));
    if (endpoints.length === 0) return;
    const candidates = collectActiveConflictCandidates({
      tool: 'codd',
      stateDir: options.globalStateDir,
      peerStateDir: options.peerStateDir,
      locale: getCoddLocale(),
    });
    const hits = detectEndpointConflicts({
      currentTool: 'codd',
      currentFingerprint: '__wizard_preview__',
      currentEndpoints: endpoints,
      candidates,
    });
    for (const hit of hits) {
      console.log('');
      printAlert('warn', formatEndpointConflictWarning(hit, getCoddLocale()));
    }
  } catch {
    // 非阻塞冲突提示, 索引不可读时静默跳过
  }
};

const collectTopologyMode = (): Promise<DeployMode> =>
  selectOption<DeployMode>({
    label: ct(
      '你准备怎样部署这套 MongoDB?',
      'How will this MongoDB instance be deployed?',
    ),
    summaryLabel: ct('部署方式', 'Topology'),
    options: [
      {
        label: ct('单机部署 (Podman)', 'Single Host (Podman)'),
        badge: ct('新手推荐', 'Recommended'),
        hint: ct(
          '只需 1 台 Linux 或 Mac 服务器, 已自动开启多表事务与定时备份, 适合绝大多数中小型项目',
          '1 Linux or macOS server with single-node replica set transactions & scheduled backups',
        ),
        value: 'single',
      },
      {
        label: ct(
          '三机高可用集群 (Podman)',
          '3-Node High Availability (Podman)',
        ),
        hint: ct(
          '装在 3 台独立服务器上 (1 主 2 从实时同步), 坏掉 1 台机器业务也不会中断',
          '3 dedicated hosts (1 primary + 2 secondaries) with automatic failover',
        ),
        value: 'replica-set',
      },
      {
        label: ct('Kubernetes 单节点 (Helm)', 'Kubernetes Single Node (Helm)'),
        hint: ct(
          '部署到现有的 K8s 集群中 (1 个数据库 Pod + 云盘持久化), 适合测试或轻量服务',
          '1 StatefulSet pod with persistent volume claim on an existing K8s cluster',
        ),
        value: 'k8s-single',
      },
      {
        label: ct(
          'Kubernetes 三节点高可用 (Helm)',
          'Kubernetes 3-Node HA (Helm)',
        ),
        hint: ct(
          '在 K8s 集群中启动 1 主 2 从共 3 个副本, 节点故障时自动切换主库不断线',
          '3 StatefulSet replicas with anti-affinity and automatic primary election',
        ),
        value: 'k8s-rs',
      },
    ],
  });

export const runWizard = async (
  workDir: string,
  targetManifestPath?: string,
  dryRun = false,
  options?: RunWizardOptions,
): Promise<WizardResult> => {
  if (targetManifestPath !== undefined) {
    const pathErr = validateManifestFileName(targetManifestPath);
    if (pathErr) {
      throw new ConfigError(
        ct(
          `目标清单路径「${targetManifestPath}」不合法: ${pathErr}`,
          `Invalid manifest path '${targetManifestPath}': ${pathErr}`,
        ),
      );
    }
  }

  try {
    printHeader(
      ct('MongoDB 部署配置向导', 'MongoDB Provisioning Wizard'),
      ct(
        '按提示回答 4 组简单问题, 自动为你生成调优好的数据库安装包 (无需背诵复杂参数)。',
        'Answer 4 guided steps to generate a production-tuned MongoDB 9.0 deployment bundle.',
      ),
    );
    if (options?.existingHint) {
      console.log('');
      printAlert('warn', options.existingHint);
    }

    printSection(
      '1 / 4',
      ct(
        '选择部署方式与实例标识名',
        'Deployment Topology & Instance Identifier',
      ),
      ct(
        '决定把数据库装在单台服务器、三台服务器还是 Kubernetes 集群里',
        'Choose single-host Podman, 3-node replica set, or Kubernetes Helm deployment',
      ),
    );

    const mode = await collectTopologyMode();

    const name = await askText({
      label: ct('实例标识名', 'Instance identifier'),
      summaryLabel: ct('实例标识名', 'Instance Identifier'),
      hint: ct(
        '用于默认清单名 mongodb-<name>.json 与服务器栈目录前缀; 同目录可并存多份清单, 建议用业务/环境词 (如 shared、orders、analytics), 避免把 2c2g 写进标识名',
        'Used for mongodb-<name>.json and stack dir prefix; multiple manifests coexist in one dir. Prefer role/env names (shared, orders, analytics), avoid hardware specs like 2c2g',
      ),
      defaultVal: 'shared',
      validate: (v) =>
        DNS_LABEL_RE.test(v) && v.length <= 32
          ? null
          : ct(
              '须为合规 DNS 标签: 小写字母、数字和中间短横线 -, 长度 <= 32 (正确示例: shared 或 orders)',
              'Must be a valid DNS label (lowercase alphanumeric & interior hyphens, <= 32 chars, e.g. shared)',
            ),
    });

    const recommendedPort = recommendSafePort();
    const recommendedPortRoot = digitalRoot(recommendedPort, getCoddLocale());
    const port = Number(
      await askText({
        label: ct('数据库监听哪个端口?', 'MongoDB listen port?'),
        summaryLabel: ct('服务端口', 'Listen Port'),
        hint: ct(
          `已随机推荐数根 ${recommendedPortRoot} 的 5 位安全端口 ${recommendedPort} (直接回车采纳; 常规默认端口 27117, 避开扫描器常扫的 27017)`,
          `Recommended safe 5-digit port ${recommendedPort} (digital root ${recommendedPortRoot}, avoids scanned 27017)`,
        ),
        defaultVal: String(recommendedPort),
        validate: (v) =>
          Number.isInteger(Number(v)) && Number(v) >= 1024 && Number(v) <= 65535
            ? null
            : ct(
                '请输入 1024 到 65535 之间的整数端口号 (可直接回车采纳推荐端口, 或填常规默认 27117)',
                'Enter an integer port between 1024 and 65535 (e.g. 27117)',
              ),
      }),
    );

    printSection(
      '2 / 4',
      ct('选择服务器硬件规格', 'Server Hardware Sizing'),
      ct(
        '告诉向导目标机器大概有多大, 系统会自动算出最稳妥的缓存大小与连接上限, 避免内存爆满',
        'Automatically derives safe WiredTiger cache, connection ceiling, and compression settings',
      ),
    );
    const hardware = await collectHardware();
    const preview = computeSizing(hardware, getCoddLocale());
    printFormulaCard(preview.hardwareSummary, preview.steps);
    console.log('');

    printSection(
      '3 / 4',
      ct(
        '创建业务数据库与最小权限访问账号',
        'Application Databases & Least-Privilege Users',
      ),
      ct(
        '此处仅配置业务应用读写账号 (单库 readWrite, 非管理员); root/backup 密码将在生成完毕时一次性展示并落服务器 .env.secrets (绝不存入本地锁文件)',
        'App-only readWrite users scoped per database; root/backup credentials are displayed once at the end and stored only in server .env.secrets (never in local lock files)',
      ),
    );
    const appsRaw = await askText({
      label: ct(
        '要创建哪些业务数据库和业务访问账号?',
        'Application databases and readWrite users to provision?',
      ),
      summaryLabel: ct('业务库与访问账号', 'App DBs & Users'),
      hint: ct(
        '仅限业务读写 (非管理员, root/backup 自动生成); 写法「库名:业务账号名」, 回车默认 app:app, 多个用英文逗号隔开如 orders:orderapp,users:userapp',
        'App readWrite only (not admin; root/backup are auto-created). Format: db:user (e.g. orders:orderapp,users:userapp)',
      ),
      defaultVal: 'app:app',
      validate: validateAppsInput,
    });
    const apps: AppInput[] = appsRaw
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean)
      .map((e) => {
        const [db, user] = e.split(':') as [string, string];
        return { db, user };
      });

    printSection(
      '4 / 4',
      mode.startsWith('k8s')
        ? ct('填写 Kubernetes 部署位置', 'Kubernetes Placement')
        : ct('填写目标服务器信息', 'Target Server Details'),
      mode.startsWith('k8s')
        ? ct(
            '指定部署到集群中的哪个命名空间与存储类型',
            'Select target namespace and persistent volume StorageClass',
          )
        : ct(
            '填好目标服务器的系统与备份存放目录, 系统会自动在目录名后附带唯一指纹防止重名冲突',
            'Configure target OS, bind IP, and collision-free fingerprinted backup path',
          ),
    );

    const manifest: DeployManifest = { mode, name, port, hardware, apps };
    if (mode === 'single' || mode === 'replica-set') {
      manifest.nodes = await collectPodmanNodes(mode, name);
    } else {
      manifest.k8s = await collectK8sConfig(mode);
    }

    warnWizardPortConflicts(manifest, options);

    const manifestPath = await maybeSaveManifest(
      manifest,
      workDir,
      targetManifestPath,
      dryRun,
      options,
    );
    return { manifest, manifestPath };
  } finally {
    closeSharedLineReader();
  }
};
