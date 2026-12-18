/**
 * 独立安装包依赖名/版本范围安全白名单 (仅接受注册表协议, 拦截 __proto__ 等危险键名)。
 */
const SAFE_DEP_NAME_RE =
  /^(?:@[a-z0-9~_][a-z0-9._~-]*\/)?[a-z0-9~_][a-z0-9._~-]*$/i;
const SAFE_DEP_VERSION_RE = /^[a-zA-Z0-9._*xX^~<>=|+\-\s]+$/;
const LOCAL_ARCHIVE_SPEC_RE = /\.(?:tgz|tar\.gz|tar)$/i;
function hasDepControlChar(s: string): boolean {
  for (let i = 0; i < s.length; i += 1) {
    const code = s.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

function isSafeDepVersionOrTag(v: string): boolean {
  if (v === '' || v.startsWith('.') || v.startsWith('-')) return false;
  if (LOCAL_ARCHIVE_SPEC_RE.test(v)) return false;
  if (v.startsWith('~') && !/^~(?:\s*[vV]?\d|=)/.test(v)) return false;
  if (/[/:\\]/.test(v)) return false;
  if (
    v
      .split(/\s+/)
      .some((tok) => tok.startsWith('.') || LOCAL_ARCHIVE_SPEC_RE.test(tok))
  ) {
    return false;
  }
  return SAFE_DEP_VERSION_RE.test(v);
}

const FORBIDDEN_DEP_NAMES = new Set(['__proto__', 'constructor', 'prototype']);
function isSafeDepName(name: string): boolean {
  return (
    SAFE_DEP_NAME_RE.test(name) &&
    !name.split('/').some((seg) => seg === '.' || seg === '..') &&
    !FORBIDDEN_DEP_NAMES.has(name.toLowerCase())
  );
}

function isSafeRegistryDepSpec(rawSpec: unknown): boolean {
  if (typeof rawSpec !== 'string') return false;
  const spec = rawSpec.trim();
  if (spec === '' || spec.length > 256 || hasDepControlChar(spec)) {
    return false;
  }
  if (spec.startsWith('npm:')) {
    const rest = spec.slice(4);
    const atIdx = rest.startsWith('@')
      ? rest.indexOf('@', 1)
      : rest.indexOf('@');
    const aliasPkg = atIdx === -1 ? rest : rest.slice(0, atIdx);
    const aliasVer = atIdx === -1 ? '' : rest.slice(atIdx + 1).trim();
    if (!isSafeDepName(aliasPkg)) {
      return false;
    }
    return atIdx === -1 ? true : isSafeDepVersionOrTag(aliasVer);
  }
  return isSafeDepVersionOrTag(spec);
}

/** 强制校验解包 package.json 的 dependencies 仅含合法注册表版本/tag 范围, 拒收 URL / file: / git / workspace 等非注册表协议 */
export function assertSafeRegistryDependencies(deps: unknown): void {
  if (deps === undefined || deps === null) return;
  if (typeof deps !== 'object' || Array.isArray(deps)) {
    throw new Error('package.json dependencies field is invalid');
  }
  for (const [depName, depSpec] of Object.entries(
    deps as Record<string, unknown>,
  )) {
    if (!isSafeDepName(depName)) {
      throw new Error(`Refusing invalid dependency name: ${depName}`);
    }
    if (!isSafeRegistryDepSpec(depSpec)) {
      throw new Error(
        `Refusing non-registry or unsafe dependency specifier: ${depName}@${String(depSpec)}`,
      );
    }
  }
}
