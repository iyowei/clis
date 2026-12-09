/**
 * 零依赖确定性解析器：Containerfile/Dockerfile 与 Compose YAML 服务块提取。
 */

export interface ContainerInstruction {
  readonly keyword: string;
  readonly args: string;
  readonly line: number;
  readonly stageIndex: number;
}

export interface ParsedContainerfile {
  readonly instructions: readonly ContainerInstruction[];
  readonly stageCount: number;
  readonly finalStageInstructions: readonly ContainerInstruction[];
}

export function parseContainerfile(content: string): ParsedContainerfile {
  const rawLines = content.split(/\r?\n/);
  const instructions: ContainerInstruction[] = [];
  let stageIndex = -1;
  let i = 0;

  while (i < rawLines.length) {
    const startLine = i + 1;
    let combined = rawLines[i]!.trim();
    if (combined === '' || combined.startsWith('#')) {
      i += 1;
      continue;
    }
    while (combined.endsWith('\\') && i + 1 < rawLines.length) {
      combined = combined.slice(0, -1).trimEnd();
      i += 1;
      const next = rawLines[i]!.trim();
      if (next === '' || next.startsWith('#')) continue;
      combined = `${combined} ${next}`;
    }
    const match = /^([A-Za-z]+)\s+([\s\S]*)$/.exec(combined);
    if (match?.[1]) {
      const keyword = match[1].toUpperCase();
      const args = (match[2] ?? '').trim();
      if (keyword === 'FROM') stageIndex += 1;
      instructions.push({
        keyword,
        args,
        line: startLine,
        stageIndex: Math.max(0, stageIndex),
      });
    }
    i += 1;
  }

  const stageCount = Math.max(0, stageIndex + 1);
  const lastStage = Math.max(0, stageIndex);
  const finalStageInstructions = instructions.filter(
    (inst) => inst.stageIndex === lastStage,
  );
  return { instructions, stageCount, finalStageInstructions };
}

export interface ComposeServiceBlock {
  readonly name: string;
  readonly line: number;
  readonly readOnly: boolean;
  readonly init: boolean;
  readonly capDrop: readonly string[];
  readonly securityOpt: readonly string[];
  readonly tmpfs: readonly string[];
  readonly stopGracePeriod: string | null;
  readonly cpus: string | null;
  readonly memLimit: string | null;
  readonly hasHealthcheck: boolean;
  readonly healthcheckIntervalSec: number | null;
  readonly hasLoggingDriver: boolean;
  readonly hasLoggingRotation: boolean;
  readonly environment: ReadonlyArray<{
    readonly key: string;
    readonly value: string | null;
    readonly line: number;
  }>;
  readonly volumes: readonly string[];
  readonly ports: readonly string[];
}

function stripQuotes(raw: string): string {
  const trimmed = raw.trim();
  if (
    trimmed.length >= 2 &&
    ((trimmed.startsWith('"') && trimmed.endsWith('"')) ||
      (trimmed.startsWith("'") && trimmed.endsWith("'")))
  ) {
    return trimmed.slice(1, -1);
  }
  return trimmed;
}

function stripInlineComment(raw: string): string {
  let quote: '"' | "'" | '' = '';
  for (let i = 0; i < raw.length; i += 1) {
    const ch = raw[i]!;
    if (quote !== '') {
      if (ch === quote) quote = '';
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (ch === '#' && (i === 0 || /\s/.test(raw[i - 1]!))) {
      return raw.slice(0, i).trimEnd();
    }
  }
  return raw.trimEnd();
}

function parseDurationSeconds(raw: string): number | null {
  const clean = stripQuotes(raw).trim();
  const match = /^(\d+)(ms|s|m|h)?$/i.exec(clean);
  if (!match?.[1]) return null;
  const n = Number(match[1]);
  const unit = (match[2] ?? 's').toLowerCase();
  if (unit === 'ms') return n / 1000;
  if (unit === 'm') return n * 60;
  if (unit === 'h') return n * 3600;
  return n;
}

function indentOf(line: string): number {
  let count = 0;
  while (count < line.length && line[count] === ' ') count += 1;
  return count;
}

function appendInlineCapDrop(val: string, capDrop: string[]): void {
  for (const entry of val.slice(1, -1).split(',')) {
    const cleanItem = stripQuotes(entry);
    if (cleanItem) capDrop.push(cleanItem);
  }
}

function appendEnvListItem(
  listVal: string,
  lineNo: number,
  environment: Array<{ key: string; value: string | null; line: number }>,
): void {
  const eq = listVal.indexOf('=');
  if (eq === -1) {
    environment.push({ key: listVal, value: null, line: lineNo });
    return;
  }
  environment.push({
    key: listVal.slice(0, eq).trim(),
    value: listVal.slice(eq + 1).trim(),
    line: lineNo,
  });
}

function collectServiceBody(
  rawLines: readonly string[],
  startIdx: number,
  svcIndent: number,
): { bodyLines: Array<{ lineNo: number; raw: string }>; nextIdx: number } {
  const bodyLines: Array<{ lineNo: number; raw: string }> = [];
  let idx = startIdx;
  while (idx < rawLines.length) {
    const nextRaw = rawLines[idx]!;
    const nextClean = stripInlineComment(nextRaw);
    const nextTrim = nextClean.trim();
    const isContent = nextTrim !== '' && !nextTrim.startsWith('#');
    if (isContent && indentOf(nextClean) <= svcIndent) break;
    bodyLines.push({ lineNo: idx + 1, raw: nextRaw });
    idx += 1;
  }
  return { bodyLines, nextIdx: idx };
}

function parseServiceLines(
  name: string,
  startLine: number,
  lines: ReadonlyArray<{ readonly lineNo: number; readonly raw: string }>,
  baseIndent: number,
): ComposeServiceBlock {
  let readOnly = false;
  let init = false;
  const capDrop: string[] = [];
  const securityOpt: string[] = [];
  const tmpfs: string[] = [];
  const volumes: string[] = [];
  const ports: string[] = [];
  const environment: Array<{
    key: string;
    value: string | null;
    line: number;
  }> = [];
  let stopGracePeriod: string | null = null;
  let cpus: string | null = null;
  let memLimit: string | null = null;
  let hasHealthcheck = false;
  let healthcheckIntervalSec: number | null = null;
  let hasLoggingDriver = false;
  let hasLoggingRotation = false;
  let activeKey = '';
  let activeIndent = -1;

  for (const item of lines) {
    const cleaned = stripInlineComment(item.raw);
    const trimmed = cleaned.trim();
    if (trimmed === '' || trimmed.startsWith('#')) continue;
    const indent = indentOf(cleaned);

    if (indent <= baseIndent) break;

    if (activeIndent !== -1 && indent <= activeIndent) {
      activeKey = '';
      activeIndent = -1;
    }

    if (activeKey === '') {
      const kv = /^([A-Za-z0-9_-]+):\s*(.*)$/.exec(trimmed);
      if (!kv?.[1]) continue;
      const key = kv[1];
      const val = stripQuotes(kv[2] ?? '');
      if (key === 'read_only') readOnly = val === 'true';
      else if (key === 'init') init = val === 'true';
      else if (key === 'stop_grace_period' && val) stopGracePeriod = val;
      else if (key === 'cpus' && val) cpus = val;
      else if (key === 'mem_limit' && val) memLimit = val;
      else if (key === 'cap_drop' && val.startsWith('[')) {
        appendInlineCapDrop(val, capDrop);
      } else if (
        key === 'cap_drop' ||
        key === 'security_opt' ||
        key === 'tmpfs' ||
        key === 'environment' ||
        key === 'volumes' ||
        key === 'ports' ||
        key === 'healthcheck' ||
        key === 'logging' ||
        key === 'deploy'
      ) {
        activeKey = key;
        activeIndent = indent;
        if (key === 'healthcheck') hasHealthcheck = true;
        if (key === 'logging') hasLoggingDriver = true;
      }
      continue;
    }

    if (trimmed.startsWith('- ')) {
      const listVal = stripQuotes(trimmed.slice(2));
      if (activeKey === 'cap_drop') capDrop.push(listVal);
      else if (activeKey === 'security_opt') securityOpt.push(listVal);
      else if (activeKey === 'tmpfs') tmpfs.push(listVal);
      else if (activeKey === 'volumes') volumes.push(listVal);
      else if (activeKey === 'ports') ports.push(listVal);
      else if (activeKey === 'environment') {
        appendEnvListItem(listVal, item.lineNo, environment);
      }
      continue;
    }

    const nestedKv = /^([A-Za-z0-9_.-]+):\s*(.*)$/.exec(trimmed);
    if (!nestedKv?.[1]) continue;
    const subKey = nestedKv[1];
    const subVal = stripQuotes(nestedKv[2] ?? '');

    if (activeKey === 'environment') {
      environment.push({
        key: subKey,
        value: subVal === '' ? null : subVal,
        line: item.lineNo,
      });
    } else if (activeKey === 'healthcheck' && subKey === 'interval' && subVal) {
      healthcheckIntervalSec = parseDurationSeconds(subVal);
    } else if (activeKey === 'logging') {
      if (subKey === 'driver' && subVal) hasLoggingDriver = true;
      if (subKey === 'max-size' || subKey === 'max-file') {
        hasLoggingRotation = true;
      }
    } else if (activeKey === 'deploy') {
      if (subKey === 'cpus' && subVal) cpus = subVal;
      if (subKey === 'memory' && subVal) memLimit = subVal;
    }
  }

  return {
    name,
    line: startLine,
    readOnly,
    init,
    capDrop,
    securityOpt,
    tmpfs,
    stopGracePeriod,
    cpus,
    memLimit,
    hasHealthcheck,
    healthcheckIntervalSec,
    hasLoggingDriver,
    hasLoggingRotation,
    environment,
    volumes,
    ports,
  };
}

export function parseComposeServices(content: string): ComposeServiceBlock[] {
  const rawLines = content.split(/\r?\n/);
  const services: ComposeServiceBlock[] = [];
  let inServices = false;
  let servicesIndent = -1;
  let i = 0;

  while (i < rawLines.length) {
    const raw = rawLines[i]!;
    const cleaned = stripInlineComment(raw);
    const trimmed = cleaned.trim();
    if (trimmed === '' || trimmed.startsWith('#')) {
      i += 1;
      continue;
    }
    const indent = indentOf(cleaned);
    if (!inServices) {
      if (/^services:\s*$/.test(trimmed)) {
        inServices = true;
        servicesIndent = indent;
      }
      i += 1;
      continue;
    }
    if (indent <= servicesIndent) {
      inServices = false;
      i += 1;
      continue;
    }
    const svcMatch = /^([A-Za-z0-9._-]+):\s*$/.exec(trimmed);
    if (svcMatch?.[1]) {
      const { bodyLines, nextIdx } = collectServiceBody(
        rawLines,
        i + 1,
        indent,
      );
      services.push(parseServiceLines(svcMatch[1], i + 1, bodyLines, indent));
      i = nextIdx;
      continue;
    }
    i += 1;
  }

  return services;
}
