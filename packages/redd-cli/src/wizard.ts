/**
 * 交互式 Redis 8 部署配置向导主编排器 (支持中英双语): 4 步顺序采集配置并实时预览公式卡片。
 */
import {
  buildEndpointsFromTargets,
  collectActiveConflictCandidates,
  detectEndpointConflicts,
  formatEndpointConflictWarning,
} from '@iyowei/db-state';
import {
  ConfigError,
  DNS_LABEL_RE,
  type DeployManifest,
  type DeployMode,
  type TargetSummary,
  computeSizing,
  digitalRoot,
  recommendSafePort,
  validateManifest,
} from '@iyowei/redd';

import { getReddLocale, rt } from './i18n.ts';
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
  collectPersistence,
  collectPodmanNodes,
  parseAppsInput,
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
  const port = manifest.port ?? 6479;
  const hostPort = manifest.hostPort ?? port;
  const sentinelPort = manifest.sentinelPort ?? 26479;
  const isSentinel =
    manifest.mode === 'sentinel' || manifest.mode === 'k8s-sentinel';
  if (manifest.mode === 'k8s-single' || manifest.mode === 'k8s-sentinel') {
    const k = manifest.k8s;
    const nodePort =
      k?.serviceType === 'NodePort' ? (k.nodePort ?? 30479) : k?.nodePort;
    const sentinelNodePort =
      isSentinel && k?.serviceType === 'NodePort'
        ? (k.sentinelNodePort ?? 30579)
        : k?.sentinelNodePort;
    return [
      {
        kind: 'k8s',
        namespace: k?.namespace ?? 'data',
        releaseName: k?.releaseName ?? manifest.name,
        secretName: k?.existingSecret ?? '',
        usesExternalSecret: Boolean(k?.existingSecret),
        port,
        ...(nodePort !== undefined ? { nodePort } : {}),
        ...(isSentinel ? { sentinelPort } : {}),
        ...(isSentinel && sentinelNodePort !== undefined
          ? { sentinelNodePort }
          : {}),
      },
    ];
  }
  return (manifest.nodes ?? []).map((n, idx) => ({
    kind: 'podman' as const,
    nodeName:
      n.name || (manifest.mode === 'single' ? 'main' : `node${idx + 1}`),
    os: n.os,
    host:
      n.host ??
      (manifest.mode === 'single' ? '127.0.0.1' : (n.bindIp ?? '127.0.0.1')),
    ...(n.sshTarget ? { sshTarget: n.sshTarget } : {}),
    bindIp: n.bindIp ?? '127.0.0.1',
    networkMode: manifest.networkMode ?? 'bridge',
    port,
    hostPort,
    ...(isSentinel ? { sentinelPort } : {}),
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
      tool: 'redd',
      stateDir: options.globalStateDir,
      peerStateDir: options.peerStateDir,
      locale: getReddLocale(),
    });
    const hits = detectEndpointConflicts({
      currentTool: 'redd',
      currentFingerprint: '__wizard_preview__',
      currentEndpoints: endpoints,
      candidates,
    });
    for (const hit of hits) {
      console.log('');
      printAlert('warn', formatEndpointConflictWarning(hit, getReddLocale()));
    }
  } catch {
    // 非阻塞冲突提示, 索引不可读时静默跳过
  }
};

const validateWizardPort = (mode: DeployMode, raw: string): string | null => {
  const parsed = Number(raw);
  if (!Number.isInteger(parsed) || parsed < 1024 || parsed > 65535) {
    return rt(
      '请输入 1024 到 65535 之间的整数端口号 (如 6479)',
      'Enter an integer port between 1024 and 65535 (e.g. 6479)',
    );
  }
  if ((mode === 'sentinel' || mode === 'k8s-sentinel') && parsed === 26479) {
    return rt(
      '哨兵模式下 Redis 端口不能与默认 Sentinel 端口 26479 相同, 请换用其他端口',
      'In sentinel mode, Redis port cannot equal default Sentinel port 26479; choose another port',
    );
  }
  return null;
};

const collectTopologyMode = (): Promise<DeployMode> =>
  selectOption<DeployMode>({
    label: rt(
      '你准备怎样部署这套 Redis?',
      'How will this Redis instance be deployed?',
    ),
    summaryLabel: rt('部署拓扑', 'Topology'),
    options: [
      {
        label: rt('单机部署 (Podman)', 'Single Host (Podman)'),
        badge: rt('推荐', 'Recommended'),
        hint: rt(
          '1 台 Linux / macOS / Windows 主机, 官方镜像 + 静态 redis.conf + Redis 8 ACL',
          '1 Linux, macOS, or Windows host with official image, static redis.conf, and ACL v2',
        ),
        value: 'single',
      },
      {
        label: rt('三机主从哨兵高可用 (Podman)', '3-Node Sentinel HA (Podman)'),
        hint: rt(
          '3 台物理/虚拟机 (1 主 2 从 + 3 Sentinel), 任一节点故障自动选主切换',
          '3 hosts (1 primary + 2 replicas + 3 Sentinels) with automatic failover',
        ),
        value: 'sentinel',
      },
      {
        label: rt('Kubernetes 单实例 (Helm)', 'Kubernetes Single Node (Helm)'),
        hint: rt(
          '1 副本 StatefulSet, 支持纯内存 emptyDir 或 PVC 持久化',
          '1 StatefulSet pod with emptyDir or PVC persistence',
        ),
        value: 'k8s-single',
      },
      {
        label: rt(
          'Kubernetes 哨兵高可用 (Helm)',
          'Kubernetes Sentinel HA (Helm)',
        ),
        hint: rt(
          '3 Redis + 3 Sentinel StatefulSet, 反亲和 + PDB + 最小权限 probe 探针',
          '3 Redis + 3 Sentinel pods with anti-affinity, PDB, and least-privilege probe',
        ),
        value: 'k8s-sentinel',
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
        rt(
          `目标清单路径「${targetManifestPath}」不合法: ${pathErr}`,
          `Invalid manifest path '${targetManifestPath}': ${pathErr}`,
        ),
      );
    }
  }

  try {
    printHeader(
      rt('Redis 8 部署配置向导', 'Redis 8 Provisioning Wizard'),
      rt(
        '按提示回答 4 组问题, 自动生成含 Redis 8 ACL v2、硬件公式配额与四层内核调优的部署包。',
        'Answer 4 guided steps to generate a production-tuned Redis 8 deployment bundle.',
      ),
    );
    if (options?.existingHint) {
      console.log('');
      printAlert('warn', options.existingHint);
    }

    printSection(
      '1 / 4',
      rt(
        '选择部署拓扑与实例标识名',
        'Deployment Topology & Instance Identifier',
      ),
      rt(
        '选择 Podman 单机/三节点哨兵 或 Kubernetes Helm 单实例/哨兵高可用',
        'Choose Podman single/3-node Sentinel or Kubernetes Helm single/Sentinel HA',
      ),
    );

    const mode = await collectTopologyMode();

    const name = await askText({
      label: rt('实例标识名', 'Instance identifier'),
      summaryLabel: rt('实例标识名', 'Instance Identifier'),
      hint: rt(
        '用于默认清单名 redis-<name>.json 与服务器栈目录前缀; 同目录可并存多份清单, 建议用业务/环境词 (如 shared、cache、session), 避免把 1c2g 写进标识名',
        'Used for redis-<name>.json and stack dir prefix; multiple manifests coexist in one dir. Prefer role/env names (shared, cache, session), avoid hardware specs like 1c2g',
      ),
      defaultVal: 'shared',
      validate: (v) =>
        DNS_LABEL_RE.test(v) && v.length <= 32
          ? null
          : rt(
              '须为合规 DNS 标签: 小写字母、数字和中间连字符 -, 长度 <= 32 (如 shared 或 cache)',
              'Must be a valid DNS label (lowercase alphanumeric & interior hyphens, <= 32 chars, e.g. shared)',
            ),
    });

    const recommendedPort = recommendSafePort();
    const recommendedPortRoot = digitalRoot(recommendedPort, getReddLocale());
    const port = Number(
      await askText({
        label: rt('Redis 监听哪个端口?', 'Redis listen port?'),
        summaryLabel: rt('服务端口', 'Listen Port'),
        hint: rt(
          `已推荐数根 ${recommendedPortRoot} 的安全 5 位端口 ${recommendedPort} (避开常被扫描的 6379; 常规默认 6479)`,
          `Recommended safe 5-digit port ${recommendedPort} (digital root ${recommendedPortRoot}, avoids scanned 6379)`,
        ),
        defaultVal: String(recommendedPort),
        validate: (v) => validateWizardPort(mode, v),
      }),
    );

    printSection(
      '2 / 4',
      rt('硬件规格与持久化策略', 'Hardware Sizing & Persistence'),
      rt(
        '按硬件与持久化模式推导 COW 预留 maxmemory、io-threads、连接数与四层内核参数',
        'Derives COW-aware maxmemory, io-threads, maxclients, and 4-layer kernel tuning',
      ),
    );
    const hardware = await collectHardware();
    const persistence = await collectPersistence();
    const preview = computeSizing(hardware, {
      persistence,
      locale: getReddLocale(),
    });
    printFormulaCard(preview.hardwareSummary, preview.steps);
    console.log('');

    printSection(
      '3 / 4',
      rt(
        '创建业务最小权限 ACL 访问账号',
        'Application Least-Privilege ACL Users',
      ),
      rt(
        '此处仅配置业务访问账号 (默认关闭匿名 default 并禁 @dangerous/@admin); 凭据在生成完毕时一次性展示并仅落服务器 .env.secrets',
        'App-only ACL users (anonymous default off, @dangerous/@admin blocked); credentials are displayed once at the end and stored only in server .env.secrets',
      ),
    );
    const appsRaw = await askText({
      label: rt(
        '要创建哪些业务访问 ACL 账号?',
        'Application (non-admin) ACL accounts to provision?',
      ),
      summaryLabel: rt('业务 ACL 账号', 'App ACL Users'),
      hint: rt(
        '仅限业务访问 (非管理员, admin/backup/probe 自动生成); 格式「角色名:ACL用户名」或「角色名:ACL用户名:键前缀」(逗号分隔如 app:appuser:app:)',
        'App access only (not admin; system accounts auto-created). Format: role:user or role:user:keyPrefix (e.g. app:appuser:app:)',
      ),
      defaultVal: 'app:appuser:app:',
      validate: validateAppsInput,
    });
    const apps = parseAppsInput(appsRaw);

    printSection(
      '4 / 4',
      mode.startsWith('k8s')
        ? rt('填写 Kubernetes 部署位置', 'Kubernetes Placement')
        : rt('填写目标服务器信息', 'Target Server Details'),
      mode.startsWith('k8s')
        ? rt(
            '指定部署到集群中的命名空间与可选 StorageClass',
            'Select target namespace and optional StorageClass',
          )
        : rt(
            '填写目标主机系统、绑定 IP 与安全绝对备份目录 (自动附带 12 位指纹隔离)',
            'Configure target OS, bind IP, and fingerprinted backup directory',
          ),
    );

    const manifest: DeployManifest = {
      mode,
      name,
      port,
      hardware,
      persistence,
      apps,
    };
    if (mode === 'single' || mode === 'sentinel') {
      manifest.nodes = await collectPodmanNodes(mode, name);
    } else {
      manifest.k8s = await collectK8sConfig(mode, persistence);
    }

    validateManifest(manifest, getReddLocale());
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
