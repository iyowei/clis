/**
 * 根 `install.sh` 与 `install.ps1` 中由 `# BEGIN:GENERATED_TOOLS_*` 围栏包裹的派生段落渲染器。
 */
import {
  type ToolsManifest,
  isMacOsOnlyTool,
  supportsWindowsTool,
} from './tools-manifest.ts';

const ENV_SUFFIXES: readonly string[] = [
  'INSTALLER_URL',
  'BUN_URL',
  'BUN_VERSION',
  'REGISTRY',
  'VERSION',
  'INSTALL_HOME',
  'BIN_DIR',
  'NO_MODIFY_PATH',
];

function padColumn(text: string, width: number): string {
  return text.length >= width ? `${text} ` : text.padEnd(width, ' ');
}

function sanitizeSingleLine(raw: string): string {
  return raw.replace(/[\r\n]+/g, ' ');
}

function escapeShDoubleQuoted(raw: string): string {
  return sanitizeSingleLine(raw)
    .replaceAll('\\', '\\\\')
    .replaceAll('"', '\\"')
    .replaceAll('$', '\\$')
    .replaceAll('`', '\\`');
}

function escapePsSingleQuoted(raw: string): string {
  return sanitizeSingleLine(raw).replace(/['\u2018-\u201B]/g, '$&$&');
}

/** 构造根 `install.sh` 中各生成块的精确映射 */
export function buildRootShBlocks(
  manifest: ToolsManifest,
): Readonly<Record<string, string>> {
  const { tools } = manifest;
  const idW = Math.max(13, ...tools.map((t) => t.id.length + 2));
  const pkgW = Math.max(22, ...tools.map((t) => t.package.length + 2));
  const prefixes = tools.map((t) => t.envPrefix).join(' / ');
  const idPipe = tools.map((t) => t.id).join('|');
  const idComma = tools.map((t) => t.id).join(', ');
  const count = tools.length;

  const helpToolsEn = tools
    .map(
      (t) =>
        `  ${padColumn(t.id, idW)}${padColumn(t.package, pkgW)}${sanitizeSingleLine(t.descEn)}`,
    )
    .join('\n');
  const helpToolsZh = tools
    .map(
      (t) =>
        `  ${padColumn(t.id, idW)}${padColumn(t.package, pkgW)}${sanitizeSingleLine(t.descZh)}`,
    )
    .join('\n');

  const menuEn = [
    '        _menu_text="',
    'Select a CLI tool to install:',
    ...tools.map(
      (t, i) =>
        `  ${i + 1}) ${padColumn(t.id, idW)}(${escapeShDoubleQuoted(t.menuDescEn ?? t.descEn)})`,
    ),
    `Enter choice [1-${count}]: "`,
  ].join('\n');

  const menuZh = [
    '        _menu_text="',
    '请选择要安装的 CLI 工具:',
    ...tools.map(
      (t, i) =>
        `  ${i + 1}) ${padColumn(t.id, idW)}(${escapeShDoubleQuoted(t.menuDescZh ?? t.descZh)})`,
    ),
    `输入序号 [1-${count}]: "`,
  ].join('\n');

  const menuCase = tools
    .map((t, i) => `      ${i + 1}|${t.id}) TOOL_ARG="${t.id}" ;;`)
    .join('\n');

  const resolveCases = [
    ...tools.map((t) =>
      [
        `    ${t.aliases.join('|')})`,
        `      TOOL_KEY="${escapeShDoubleQuoted(t.id)}"`,
        `      TOOL_PREFIX="${escapeShDoubleQuoted(t.envPrefix)}"`,
        `      PKG_NAME="${escapeShDoubleQuoted(t.package)}"`,
        `      BIN_NAME="${escapeShDoubleQuoted(t.bin)}"`,
        `      ENTRY_FILE="${escapeShDoubleQuoted(t.entryFile)}"`,
        `      DIST_FILE="${escapeShDoubleQuoted(t.distFile)}"`,
        `      TOOL_RUNTIME="${escapeShDoubleQuoted(t.runtime ?? 'bun')}"`,
        `      ONLY_OS="${isMacOsOnlyTool(t) ? 'darwin' : 'all'}"`,
        '      ;;',
      ].join('\n'),
    ),
    '    *)',
    `      die "不支持的工具: $TOOL_ARG (可选: ${idComma})"`,
    '      ;;',
  ].join('\n');

  const envRows: string[] = [];
  for (const suffix of ENV_SUFFIXES) {
    for (const t of tools) {
      const key = `${t.id}:${suffix})`;
      const padded = padColumn(key, 29);
      let expr: string;
      if (suffix === 'REGISTRY') {
        expr = `\${${t.envPrefix}_REGISTRY:-\${CLIS_REGISTRY:-\${NPM_CONFIG_REGISTRY:-}}}`;
      } else if (suffix === 'INSTALLER_URL') {
        expr = `\${${t.envPrefix}_INSTALLER_URL:-}`;
      } else {
        expr = `\${${t.envPrefix}_${suffix}:-\${CLIS_${suffix}:-}}`;
      }
      envRows.push(`    ${padded}printf '%s' "${expr}" ;;`);
    }
  }

  return {
    HELP_TOOLS_EN: ["    cat <<'EOF'", helpToolsEn, 'EOF'].join('\n'),
    HELP_ENV_EN: [
      "    cat <<'EOF'",
      `Environment variables (<TOOL>: ${prefixes}; also supports CLIS_* / NPM_CONFIG_REGISTRY):`,
      'EOF',
    ].join('\n'),
    HELP_TOOLS_ZH: ["  cat <<'EOF'", helpToolsZh, 'EOF'].join('\n'),
    HELP_ENV_ZH: [
      "  cat <<'EOF'",
      `环境变量 (支持 <TOOL> 为 ${prefixes}, 亦兼容共享 CLIS_* / NPM_CONFIG_REGISTRY):`,
      'EOF',
    ].join('\n'),
    MENU_EN: menuEn,
    MENU_ZH: menuZh,
    MENU_CASE: menuCase,
    NO_TOOL_EN: [
      `      die "No tool specified. Pass --tool <${idPipe}>, for example:`,
      '  curl -fsSL ${_hint_url} | sh -s -- --tool codd"',
    ].join('\n'),
    NO_TOOL_ZH: [
      `    die "未指定工具名称。请传 --tool <${idPipe}>, 例如:`,
      '  curl -fsSL ${_hint_url} | sh -s -- --tool codd"',
    ].join('\n'),
    RESOLVE_TOOL_SPEC: resolveCases,
    GET_TOOL_ENV: envRows.join('\n'),
  };
}

/** 构造根 `install.ps1` 中各生成块的精确映射 */
export function buildRootPs1Blocks(
  manifest: ToolsManifest,
): Readonly<Record<string, string>> {
  const { tools } = manifest;
  const idW = Math.max(13, ...tools.map((t) => t.id.length + 2));
  const pkgW = Math.max(22, ...tools.map((t) => t.package.length + 2));
  const winPrefixes = tools
    .filter(supportsWindowsTool)
    .map((t) => t.envPrefix)
    .join(' / ');
  const idComma = tools.map((t) => t.id).join(', ');
  const count = tools.length;

  const helpToolsEn = tools
    .map(
      (t) =>
        `  ${padColumn(t.id, idW)}${padColumn(t.package, pkgW)}${sanitizeSingleLine(t.windowsDescEn ?? t.descEn)}`,
    )
    .join('\n');
  const helpToolsZh = tools
    .map(
      (t) =>
        `  ${padColumn(t.id, idW)}${padColumn(t.package, pkgW)}${sanitizeSingleLine(t.windowsDescZh ?? t.descZh)}`,
    )
    .join('\n');

  const resolveCases = [
    ...tools.map((t) => {
      const cond =
        t.aliases.length === 1
          ? `'${t.aliases[0]}'`
          : `{ $_ -in @(${t.aliases.map((a) => `'${a}'`).join(', ')}) }`;
      return [
        `    ${cond} {`,
        '      return @{',
        `        Key = '${escapePsSingleQuoted(t.id)}'`,
        `        EnvPrefix = '${escapePsSingleQuoted(t.envPrefix)}'`,
        `        PackageName = '${escapePsSingleQuoted(t.package)}'`,
        `        BinName = '${escapePsSingleQuoted(t.bin)}'`,
        `        EntryFile = '${escapePsSingleQuoted(t.entryFile)}'`,
        `        DistFile = '${escapePsSingleQuoted(t.distFile)}'`,
        `        Runtime = '${escapePsSingleQuoted(t.runtime ?? 'bun')}'`,
        `        OnlyOs = '${isMacOsOnlyTool(t) ? 'darwin' : 'all'}'`,
        '      }',
        '    }',
      ].join('\n');
    }),
    '    default {',
    `      Fail-Install "不支持的工具: $RawTool (可选: ${idComma})"`,
    '    }',
  ].join('\n');

  const menuEn = [
    ...tools.map(
      (t, i) =>
        `          Write-Host '  ${i + 1}) ${padColumn(t.id, idW)}(${escapePsSingleQuoted(t.windowsMenuDescEn ?? t.menuDescEn ?? t.descEn)})'`,
    ),
    `          $choice = Read-Host 'Enter choice [1-${count}]'`,
  ].join('\n');

  const menuZh = [
    ...tools.map(
      (t, i) =>
        `          Write-Host '  ${i + 1}) ${padColumn(t.id, idW)}(${escapePsSingleQuoted(t.windowsMenuDescZh ?? t.menuDescZh ?? t.descZh)})'`,
    ),
    `          $choice = Read-Host '输入序号 [1-${count}]'`,
  ].join('\n');

  const menuSwitch = tools
    .flatMap((t, i) => [
      `          '${i + 1}' { return '${t.id}' }`,
      `          '${t.id}' { return '${t.id}' }`,
    ])
    .join('\n');

  return {
    HELP_TOOLS_EN: ["    @'", helpToolsEn, "'@ | Write-Output"].join('\n'),
    HELP_ENV_EN: [
      "    @'",
      `Environment variables (<TOOL>: ${winPrefixes}; also supports CLIS_* / NPM_CONFIG_REGISTRY):`,
      "'@ | Write-Output",
    ].join('\n'),
    HELP_TOOLS_ZH: ["  @'", helpToolsZh, "'@ | Write-Output"].join('\n'),
    HELP_ENV_ZH: [
      "  @'",
      `环境变量 (<TOOL> 可为 ${winPrefixes}, 亦兼容 CLIS_* / NPM_CONFIG_REGISTRY):`,
      "'@ | Write-Output",
    ].join('\n'),
    RESOLVE_TOOL_SPEC: resolveCases,
    MENU_EN: menuEn,
    MENU_ZH: menuZh,
    MENU_SWITCH: menuSwitch,
  };
}
