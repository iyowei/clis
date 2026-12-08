/**
 * Podman `nodes` 清单子段内部校验器 (由 `validate.ts` 委托调用, 不进入公开 `.d.ts`):
 * 覆盖 `single` (1 节点) / `sentinel` (3 节点) / `k8s-*` 可选节点数组校验、
 * 路径与 IP/host/name 唯一性、macOS + host 拦截、SSH 目标解析与安全告警。
 */
import { type ReddLocale, loc } from './locale.ts';
import { parseSshInput } from './ssh.ts';
import {
  ConfigError,
  type DeployMode,
  type NetworkMode,
  type NodeInput,
  type NodeOs,
} from './types.ts';
import {
  checkAllowedKeys,
  checkPattern,
  hasPathTraversal,
  isPlainObject,
} from './validate-primitives.ts';

export interface NodeSectionValidators {
  validateSafeAbsPath: (
    val: unknown,
    nodeOs?: NodeOs,
    locale?: ReddLocale,
  ) => string | null;
  validateNodeBindIp: (
    bindIp: unknown,
    mode: DeployMode,
    locale?: ReddLocale,
  ) => string | null;
}

export interface PodmanNodesValidateInput {
  nodes: NodeInput[] | undefined;
  mode: DeployMode;
  networkMode: NetworkMode;
  port: number;
  hostPort: number;
  warnings: string[];
  validators: NodeSectionValidators;
  locale?: ReddLocale;
}

interface PodmanNodeScanCtx {
  mode: DeployMode;
  networkMode: NetworkMode;
  port: number;
  hostPort: number;
  seenNames: Set<string>;
  seenHosts: Set<string>;
  seenBindIps: Set<string>;
  warnings: string[];
  validators: NodeSectionValidators;
  locale?: ReddLocale;
}

const ALLOWED_NODE_KEYS = new Set([
  'name',
  'os',
  'bindIp',
  'host',
  'sshTarget',
  'backupDir',
  'stackDir',
  'podmanBin',
]);

const HOST_NAME_RE = /^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9])?$/;
const PODMAN_BIN_RE =
  /^(?:[A-Za-z0-9][A-Za-z0-9._-]*|\/[A-Za-z0-9._@+-]+(?:\/[A-Za-z0-9._@+-]+)*)$/;
const PODMAN_BIN_WIN_RE =
  /^(?:[A-Za-z0-9][A-Za-z0-9._-]*|[A-Za-z]:[\\/][A-Za-z0-9._@+-]+(?:[\\/][A-Za-z0-9._@+-]+)*)$/;

const hasDotPathSegment = (val: string): boolean =>
  val.split(/[/\\]/).some((seg) => seg === '.' || seg === '..');

const isJsonDeepEqual = (a: unknown, b: unknown): boolean => {
  if (a === b) return true;
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return false;
    return a.every((item, idx) => isJsonDeepEqual(item, b[idx]));
  }
  if (!isPlainObject(a) || !isPlainObject(b)) return false;
  const keysA = Object.keys(a);
  const keysB = Object.keys(b);
  if (keysA.length !== keysB.length) return false;
  return keysA.every((k) => Object.hasOwn(b, k) && isJsonDeepEqual(a[k], b[k]));
};

const validateNodeSshTarget = (
  sshTarget: unknown,
  index: number,
  locale?: ReddLocale,
): void => {
  if (sshTarget === undefined || sshTarget === '') return;
  if (typeof sshTarget !== 'string') {
    throw new ConfigError(
      loc(
        locale,
        `nodes[${index}].sshTarget 必须为字符串`,
        `nodes[${index}].sshTarget must be a string`,
      ),
    );
  }
  parseSshInput(sshTarget, `nodes[${index}].sshTarget`, locale);
};

const validateNodeCommonFields = (
  node: NodeInput,
  index: number,
  ctx: PodmanNodeScanCtx,
): void => {
  if (!isPlainObject(node)) {
    throw new ConfigError(
      loc(
        ctx.locale,
        `nodes[${index}] 必须是 JSON 对象`,
        `nodes[${index}] must be a JSON object`,
      ),
    );
  }
  checkAllowedKeys(node, ALLOWED_NODE_KEYS, `nodes[${index}]`, ctx.locale);
  if (node.os !== 'linux' && node.os !== 'macos' && node.os !== 'windows') {
    throw new ConfigError(
      loc(
        ctx.locale,
        `nodes[${index}].os 只允许 linux、macos 或 windows`,
        `nodes[${index}].os must be 'linux', 'macos', or 'windows'`,
      ),
    );
  }
  if (
    ctx.networkMode === 'host' &&
    (node.os === 'macos' || node.os === 'windows')
  ) {
    throw new ConfigError(
      node.os === 'macos'
        ? loc(
            ctx.locale,
            'macOS 节点运行在 Podman 虚拟机内, 不支持 networkMode=host, 请改用默认 bridge',
            'macOS nodes run inside a Podman VM and do not support networkMode=host; use bridge instead',
          )
        : loc(
            ctx.locale,
            'Windows 节点容器运行在 WSL2/Hyper-V 虚拟机内, 不支持 networkMode=host, 请改用默认 bridge',
            'Windows nodes run containers inside a WSL2/Hyper-V VM and do not support networkMode=host; use bridge instead',
          ),
    );
  }
  const backupErr = ctx.validators.validateSafeAbsPath(
    node.backupDir,
    node.os,
    ctx.locale,
  );
  if (backupErr) {
    throw new ConfigError(`nodes[${index}].backupDir ${backupErr}`);
  }
  if (node.stackDir !== undefined) {
    const stackErr = ctx.validators.validateSafeAbsPath(
      node.stackDir,
      node.os,
      ctx.locale,
    );
    if (stackErr) throw new ConfigError(`nodes[${index}].stackDir ${stackErr}`);
  }
  if (node.podmanBin !== undefined) {
    const binRe = node.os === 'windows' ? PODMAN_BIN_WIN_RE : PODMAN_BIN_RE;
    if (
      typeof node.podmanBin !== 'string' ||
      !binRe.test(node.podmanBin) ||
      hasPathTraversal(node.podmanBin) ||
      hasDotPathSegment(node.podmanBin)
    ) {
      throw new ConfigError(
        loc(
          ctx.locale,
          `nodes[${index}].podmanBin 必须为安全的命令名或绝对路径 (不含 '..' 与 Shell 元字符)`,
          `nodes[${index}].podmanBin must be a safe command name or absolute path (no '..' or shell metacharacters)`,
        ),
      );
    }
  }
};

const validateSinglePodmanNode = (
  node: NodeInput,
  index: number,
  ctx: PodmanNodeScanCtx,
): void => {
  validateNodeCommonFields(node, index, ctx);
  const isPodmanMode = ctx.mode === 'single' || ctx.mode === 'sentinel';
  if (!isPodmanMode) {
    if (node.name !== undefined) {
      checkPattern(node.name, HOST_NAME_RE, `nodes[${index}].name`, {
        forbidDotDot: true,
        locale: ctx.locale,
      });
    }
    if (node.bindIp !== undefined) {
      const bindIpErr = ctx.validators.validateNodeBindIp(
        node.bindIp,
        ctx.mode,
        ctx.locale,
      );
      if (bindIpErr) throw new ConfigError(`nodes[${index}].${bindIpErr}`);
    }
    if (node.host !== undefined) {
      checkPattern(node.host, HOST_NAME_RE, `nodes[${index}].host`, {
        forbidDotDot: true,
        locale: ctx.locale,
      });
    }
    validateNodeSshTarget(node.sshTarget, index, ctx.locale);
    return;
  }

  const nodeName =
    node.name ?? (ctx.mode === 'single' ? 'main' : `node${index + 1}`);
  checkPattern(nodeName, HOST_NAME_RE, `nodes[${index}].name`, {
    forbidDotDot: true,
    locale: ctx.locale,
  });
  if (ctx.seenNames.has(nodeName)) {
    throw new ConfigError(
      loc(
        ctx.locale,
        `nodes 存在重复名称: ${nodeName}`,
        `Duplicate node name in nodes: ${nodeName}`,
      ),
    );
  }
  ctx.seenNames.add(nodeName);

  const bindIp = node.bindIp ?? (ctx.mode === 'single' ? '127.0.0.1' : '');
  const bindIpErr = ctx.validators.validateNodeBindIp(
    bindIp,
    ctx.mode,
    ctx.locale,
  );
  if (bindIpErr) throw new ConfigError(`nodes[${index}].${bindIpErr}`);
  if (ctx.mode === 'sentinel') {
    if (ctx.seenBindIps.has(bindIp)) {
      throw new ConfigError(
        loc(
          ctx.locale,
          `sentinel 模式 nodes 存在重复 bindIp: ${bindIp}`,
          `Duplicate bindIp in sentinel nodes: ${bindIp}`,
        ),
      );
    }
    ctx.seenBindIps.add(bindIp);
    if (node.os === 'macos') {
      ctx.warnings.push(
        loc(
          ctx.locale,
          `跨平台提醒: nodes[${index}] 为 macOS 节点且配置 bindIp=${bindIp}, Podman VM 通过 gvproxy 转发端口, 绑定非默认接口 IP 易触发 cannot assign requested address; 生产多机哨兵建议使用 Linux 节点`,
          `Cross-platform notice: nodes[${index}] is macOS with bindIp=${bindIp}; Podman VM forwards ports via gvproxy, so binding a non-default IP may fail; use Linux nodes for production multi-host Sentinel`,
        ),
      );
    } else if (node.os === 'windows') {
      ctx.warnings.push(
        loc(
          ctx.locale,
          `跨平台提醒: nodes[${index}] 为 Windows 节点且配置 bindIp=${bindIp}, Podman/Docker Desktop 经 WSL2/Hyper-V 转发端口, 跨机哨兵需配合宿主机防火墙与端口转发规则; 生产多机哨兵建议使用 Linux 节点`,
          `Cross-platform notice: nodes[${index}] is Windows with bindIp=${bindIp}; Podman/Docker Desktop forwards ports via WSL2/Hyper-V and cross-host Sentinel requires firewall/portproxy rules; use Linux nodes for production multi-host Sentinel`,
        ),
      );
    }
  }
  if (bindIp === '0.0.0.0') {
    const warnMsg =
      ctx.networkMode === 'host'
        ? loc(
            ctx.locale,
            `安全告警: nodes[${index}] 在 networkMode=host 下显式配置 bindIp=0.0.0.0, Redis 将在宿主机全部网卡 (含公网) 监听 ${ctx.port} 端口, 请务必通过防火墙/安全组收紧来源 IP`,
            `Security warning: nodes[${index}] sets bindIp=0.0.0.0 with networkMode=host; Redis will listen on all host interfaces (including public) on port ${ctx.port}; restrict source IPs via firewall/security group`,
          )
        : loc(
            ctx.locale,
            `安全提醒: nodes[${index}] 显式绑定 bindIp=0.0.0.0, 请确认已在宿主机防火墙/安全组限制 ${ctx.hostPort} 端口仅对受信任网段开放`,
            `Security notice: nodes[${index}] binds to 0.0.0.0; verify that host firewall/security group restricts port ${ctx.hostPort} to trusted networks only`,
          );
    ctx.warnings.push(warnMsg);
  }

  const host = node.host ?? (ctx.mode === 'single' ? '127.0.0.1' : bindIp);
  checkPattern(host, HOST_NAME_RE, `nodes[${index}].host`, {
    forbidDotDot: true,
    locale: ctx.locale,
  });
  if (ctx.seenHosts.has(host)) {
    throw new ConfigError(
      loc(
        ctx.locale,
        `nodes 存在重复 host: ${host}`,
        `Duplicate node host in nodes: ${host}`,
      ),
    );
  }
  ctx.seenHosts.add(host);

  validateNodeSshTarget(node.sshTarget, index, ctx.locale);
};

/** 校验 `nodes` 数量 (`single`=1, `sentinel`=3) 与各节点安全路径/唯一性/IP/SSH */
export const validatePodmanNodesSection = (
  input: PodmanNodesValidateInput,
): void => {
  const isPodmanMode = input.mode === 'single' || input.mode === 'sentinel';
  if (isPodmanMode) {
    const expected = input.mode === 'single' ? 1 : 3;
    if (!Array.isArray(input.nodes) || input.nodes.length !== expected) {
      throw new ConfigError(
        loc(
          input.locale,
          `${input.mode} 模式需要恰好 ${expected} 个 nodes 定义`,
          `${input.mode} mode requires exactly ${expected} ${expected === 1 ? 'node' : 'nodes'}`,
        ),
      );
    }
  } else {
    if (input.nodes === undefined) return;
    if (!Array.isArray(input.nodes)) {
      throw new ConfigError(
        loc(
          input.locale,
          'nodes 必须是 JSON 数组',
          'nodes must be a JSON array',
        ),
      );
    }
  }
  const ctx: PodmanNodeScanCtx = {
    mode: input.mode,
    networkMode: input.networkMode,
    port: input.port,
    hostPort: input.hostPort,
    seenNames: new Set<string>(),
    seenHosts: new Set<string>(),
    seenBindIps: new Set<string>(),
    warnings: input.warnings,
    validators: input.validators,
    locale: input.locale,
  };
  for (let i = 0; i < input.nodes.length; i += 1) {
    validateSinglePodmanNode(input.nodes[i]!, i, ctx);
    for (let j = 0; j < i; j += 1) {
      if (isJsonDeepEqual(input.nodes[j], input.nodes[i])) {
        throw new ConfigError(
          loc(
            input.locale,
            `nodes 中存在完全重复的节点定义 (索引 ${j} 与 ${i})`,
            `Identical duplicate node definitions found (indices ${j} and ${i})`,
          ),
        );
      }
    }
  }
};
