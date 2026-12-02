/**
 * `@iyowei/wake-cli` 错误、告警与中继失败原因的双语本地化映射层。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { type WakeWarning, isWakeError } from '@iyowei/wake';

import { sanitizeOutputLine } from './render-primitives.ts';

const WAKE_MESSAGE_RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [/^MAC 地址不能为空$/, 'MAC address cannot be empty'],
  [
    /^无效的 MAC 地址:\s*(.+?)\s*\(期望 6 字节十六进制.*\)$/,
    'Invalid MAC address: $1 (expected 6 hex bytes, e.g. aa:bb:cc:dd:ee:ff)',
  ],
  [
    /^(?:至少需要一个有效的 MAC 地址|缺少有效的目标 MAC 地址)$/,
    'At least one valid MAC address is required',
  ],
  [
    /^无效的目标名称:\s*(.+?)\s*\(仅允许.*\)$/,
    'Invalid target name: $1 (alphanumeric start, allowed . _ -, max 64 chars)',
  ],
  [/^非法的主机地址:\s*\(空\)$/, 'Invalid host address: (empty)'],
  [/^非法的主机地址:\s*(.+)$/, 'Invalid host address: $1'],
  [/^无效的 IPv4 广播地址:\s*(.+)$/, 'Invalid IPv4 broadcast address: $1'],
  [/^非法的 SSH 中继标识:\s*\(空\)$/, 'Invalid SSH relay identifier: (empty)'],
  [/^非法的 SSH 中继标识:\s*(.+)$/, 'Invalid SSH relay identifier: $1'],
  [
    /^无效的端口号:\s*(.+?)\s*\(期望 1-65535 整数\)$/,
    'Invalid TCP port: $1 (expected integer 1-65535)',
  ],
  [
    /^未找到 wake 配置文件:\s*(.+?)\s*\(.*\)$/,
    "Wake configuration file not found: $1 (run 'wake init' or pass --mac)",
  ],
  [/^未找到配置文件:\s*(.+)$/, 'Wake configuration file not found: $1'],
  [
    /^无法读取 wake 配置文件\s+([^:]+):\s*(.*)$/,
    'Failed to read wake configuration $1: $2',
  ],
  [
    /^读取配置文件失败\s+([^:]+):\s*(.*)$/,
    'Failed to read wake configuration $1: $2',
  ],
  [
    /^拒绝从符号链接或非常规文件加载配置:\s*(.+)$/,
    'Refused to load configuration from symlink or non-regular file: $1',
  ],
  [
    /^配置文件不是合法 JSON \(([^)]+)\):\s*(.*)$/,
    'Configuration file is not valid JSON ($1): $2',
  ],
  [
    /^配置文件根节点必须为 JSON 对象$/,
    'Configuration root must be a JSON object',
  ],
  [
    /^不支持的配置版本:\s*(.+?)\s*\(期望 1\)$/,
    'Unsupported configuration version: $1 (expected 1)',
  ],
  [/^配置缺少 targets 对象$/, 'Configuration is missing the targets object'],
  [/^重复的目标名称:\s*(.+)$/, 'Duplicate target name: $1'],
  [/^defaultTarget 必须为字符串$/, 'defaultTarget must be a string'],
  [
    /^defaultTarget "([^"]+)" 未在 targets 中定义$/,
    'defaultTarget "$1" is not defined in targets',
  ],
  [/^目标 "([^"]+)" 必须为对象$/, 'Target "$1" must be a JSON object'],
  [
    /^目标 "([^"]+)" 缺少非空 macs 数组$/,
    'Target "$1" is missing a non-empty macs array',
  ],
  [
    /^目标 "([^"]+)" 的 macs 必须全为字符串$/,
    'Target "$1" macs entries must all be strings',
  ],
  [
    /^目标 "([^"]+)" 的 (\S+) 必须为字符串数组$/,
    'Target "$1" field $2 must be a string array',
  ],
  [
    /^目标 "([^"]+)" 的 (\S+) 包含非字符串项$/,
    'Target "$1" field $2 contains a non-string item',
  ],
  [
    /^目标 "([^"]+)" 的 (\S+) 必须为有限数字$/,
    'Target "$1" field $2 must be a finite number',
  ],
  [
    /^目标 "([^"]+)" 的 (\S+) 超出允许范围 \(([^)]+)\)$/,
    'Target "$1" field $2 is out of range ($3)',
  ],
  [
    /^目标 "([^"]+)" 的 (\S+) 须为字符串$/,
    'Target "$1" field $2 must be a string',
  ],
  [
    /^目标 "([^"]+)" 已存在于 (.+?) \(传入 --force 允许覆盖\)$/,
    'Target "$1" already exists in $2 (pass --force to overwrite)',
  ],
  [/^目标 "([^"]+)" 不存在$/, 'Target "$1" does not exist'],
  [
    /^未找到目标 "([^"]+)" \(已配置:\s*([^)]+)\)$/,
    'Target "$1" not found (configured: $2)',
  ],
  [
    /^未找到目标 "([^"]+)" \(当前配置尚无任何目标\)$/,
    'Target "$1" not found (no targets configured)',
  ],
  [
    /^配置文件中尚无目标设备.*$/,
    "No targets configured yet (run 'wake init' or pass --mac)",
  ],
  [
    /^配置了多个目标 \(([^)]+)\), 且未设置 defaultTarget.*$/,
    'Multiple targets configured ($1) with no defaultTarget; specify a target name',
  ],
  [
    /^拒绝经由符号链接或非目录路径写入配置:\s*(.+)$/,
    'Refused to write configuration via symlink or non-directory path: $1',
  ],
  [
    /^拒绝覆盖符号链接或非常规配置文件:\s*(.+)$/,
    'Refused to overwrite symlink or non-regular configuration file: $1',
  ],
  [
    /^检查配置目录权限失败 \(([^)]+)\):\s*(.*)$/,
    'Failed to inspect configuration directory ($1): $2',
  ],
  [
    /^检查目标配置文件状态失败 \(([^)]+)\):\s*(.*)$/,
    'Failed to inspect configuration file ($1): $2',
  ],
  [
    /^创建配置目录失败 \(([^)]+)\):\s*(.*)$/,
    'Failed to create configuration directory ($1): $2',
  ],
  [
    /^写入配置文件失败 \(([^)]+)\):\s*(.*)$/,
    'Failed to write configuration file ($1): $2',
  ],
  [
    /^未找到可用的 IPv4 广播目的地址$/,
    'No usable IPv4 broadcast destination found',
  ],
  [
    /^UDP 魔术包发送全部失败 \((.+)\)$/,
    'All UDP magic packet sends failed ($1)',
  ],
  [
    /^全部 SSH 中继均失败且已禁用本机回退 \((.+)\)$/,
    'All SSH jump hosts failed and local fallback is disabled ($1)',
  ],
  [
    /^SSH 中继未成功且本地无对应 MAC 地址可供直接广播$/,
    'SSH jump host dispatch failed and no local MAC address is available for broadcast',
  ],
  [
    /^拒绝不安全的远程 SSH 参数 \(([^)]+)\):\s*(.*)$/,
    'Refused unsafe remote SSH argument ($1): $2',
  ],
  [
    /^中继调用缺少目标名或 MAC 地址$/,
    'Relay dispatch requires a target name or MAC address',
  ],
  [/^SSH 中继响应超时$/, 'SSH jump host timed out'],
  [/^SSH 退出码 (\d+)$/, 'SSH exited with code $1'],
  [/^操作已取消$/, 'Operation cancelled'],
  [
    /^全部配置中继均不可达, 已自动降级为本机局域网 UDP 广播$/,
    'All configured jump hosts unreachable; fell back to local LAN UDP broadcast',
  ],
  [
    /^本机未检测到与 (\S+) 同网段的物理局域网接口, 已尝试广播地址 (.+)$/,
    'No local physical LAN interface matches subnet of $1; broadcast sent to $2',
  ],
];

/** 将 `@iyowei/wake` 核心库消息或中继原因转换为目标语言 */
export function localizeWakeMessage(
  rawMessage: string,
  locale: Locale,
): string {
  const clean = sanitizeOutputLine(rawMessage);
  if (locale === 'zh') return clean;
  let translated = clean
    .replace(/SSH 中继响应超时/g, 'SSH jump host timed out')
    .replace(/SSH 退出码 (\d+)/g, 'SSH exited with code $1')
    .replace(/未知套接字错误/g, 'unknown socket error');
  for (const [pattern, replacement] of WAKE_MESSAGE_RULES) {
    if (pattern.test(translated)) {
      translated = translated.replace(pattern, replacement);
      break;
    }
  }
  return translated;
}

/** 将 `WakeWarning` 转为当前语言展示文本 */
export function localizeWakeWarning(
  warning: WakeWarning,
  locale: Locale,
): string {
  return localizeWakeMessage(warning.message, locale);
}

/** 将中继失败原因转为当前语言展示文本 */
export function localizeRelayReason(
  reason: string | undefined,
  locale: Locale,
): string {
  if (reason === undefined || reason.trim() === '') {
    return t(locale, '未响应', 'failed');
  }
  return localizeWakeMessage(reason, locale);
}

/** 将 `WakeError` 与未知异常本地化为可读错误文本 */
export function localizeWakeError(error: unknown, locale: Locale): string {
  const raw = error instanceof Error ? error.message : String(error);
  const clean = sanitizeOutputLine(raw);
  if (locale === 'zh') return clean;
  const translated = localizeWakeMessage(clean, locale);
  if (translated !== clean || !isWakeError(error)) {
    return translated;
  }
  switch (error.code) {
    case 'CONFIG_ABSENT':
      return "Wake configuration file not found (run 'wake init' or pass --mac)";
    case 'CONFIG_READ_FAILED':
      return `Failed to read wake configuration: ${translated}`;
    case 'CONFIG_INVALID':
      return `Invalid wake configuration: ${translated}`;
    case 'CONFIG_WRITE_FAILED':
      return `Failed to write wake configuration: ${translated}`;
    case 'TARGET_NOT_FOUND':
      return `Wake target not found: ${translated}`;
    case 'INVALID_TARGET':
      return `Invalid target name: ${translated}`;
    case 'INVALID_MAC':
      return `Invalid MAC address: ${translated}`;
    case 'INVALID_HOST':
      return `Invalid host address: ${translated}`;
    case 'INVALID_PORT':
      return `Invalid TCP port: ${translated}`;
    case 'INVALID_BROADCAST':
      return `Invalid broadcast IPv4 address: ${translated}`;
    case 'INVALID_RELAY':
      return `Invalid SSH relay identifier: ${translated}`;
    case 'NETWORK_FAILED':
      return `Network dispatch failed: ${translated}`;
    case 'RELAY_FAILED':
      return `SSH relay dispatch failed: ${translated}`;
    case 'CANCELLED':
      return 'Wake wait cancelled';
  }
}
