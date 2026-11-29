/**
 * TS -> Rust 确定性转写就绪度深度评估器 (从 fingerprint.ts 拆出以保持单模块职责清晰):
 * - unbounded-record: Record<string, unknown|any> 或动态索引签名
 * - untyped-throw: 非结构化 throw 语句
 * - mut-closure-capture: 函数内定义闭包且存在可变局部变量捕获修改
 * - dynamic-typeof-narrowing: 基于 typeof / Array.isArray 的运行时分叉收窄
 * - recursive-self-ref: 自引用递归接口/类型定义 (须 Box<T> 或索引池化)
 */
import { detectMutClosureCapture } from './closure-capture.ts';
import type { ScannedToken } from './lexer.ts';
import type { RustReadinessProfile, SideEffectTag } from './types.ts';

const ANY_TYPE_PREV_TOKENS: ReadonlySet<string> = new Set([
  ':',
  'as',
  '<',
  '|',
  '&',
  ',',
]);

function hasUnboundedRecord(tokens: readonly ScannedToken[]): boolean {
  for (let i = 0; i < tokens.length - 4; i += 1) {
    if (
      tokens[i]!.kind === 'ident' &&
      tokens[i]!.value === 'Record' &&
      tokens[i + 1]?.value === '<' &&
      tokens[i + 2]?.value === 'string' &&
      tokens[i + 3]?.value === ',' &&
      (tokens[i + 4]?.value === 'unknown' || tokens[i + 4]?.value === 'any')
    ) {
      return true;
    }
    if (
      tokens[i]!.value === '[' &&
      tokens[i + 2]?.value === ':' &&
      tokens[i + 3]?.value === 'string' &&
      tokens[i + 4]?.value === ']' &&
      tokens[i + 5]?.value === ':' &&
      (tokens[i + 6]?.value === 'unknown' || tokens[i + 6]?.value === 'any')
    ) {
      return true;
    }
  }
  return false;
}

/** 评估代码单元对 TS -> Rust 确定性转写的友好程度 */
export function evaluateRustReadiness(
  tokens: readonly ScannedToken[],
  sideEffects: readonly SideEffectTag[],
  hasExplicitReturnType: boolean,
  isFunction: boolean,
): RustReadinessProfile {
  const hazards = new Set<string>();
  let typeofCount = 0;

  for (let i = 0; i < tokens.length; i += 1) {
    const tok = tokens[i]!;
    const prev = tokens[i - 1];
    const next = tokens[i + 1];
    if (
      tok.kind === 'ident' &&
      tok.value === 'any' &&
      ((prev !== undefined && ANY_TYPE_PREV_TOKENS.has(prev.value)) ||
        (prev?.value === '=' &&
          tokens[i - 2]?.kind === 'ident' &&
          tokens[i - 3]?.value === 'type'))
    ) {
      hazards.add('any-type');
    } else if (
      tok.kind === 'ident' &&
      (tok.value === 'Proxy' || tok.value === 'Reflect') &&
      prev?.value !== '.' &&
      prev?.value !== '?.' &&
      next?.value !== ':'
    ) {
      hazards.add('meta-programming');
    } else if (
      tok.kind === 'ident' &&
      tok.value === 'eval' &&
      prev?.value !== '.' &&
      prev?.value !== '?.' &&
      next?.value === '('
    ) {
      hazards.add('dynamic-eval');
    } else if (
      tok.kind === 'keyword' &&
      tok.value === 'import' &&
      prev?.value !== '.' &&
      prev?.value !== '?.' &&
      next?.value === '('
    ) {
      hazards.add('dynamic-import');
    } else if (
      tok.value === 'new' &&
      next?.kind === 'ident' &&
      next.value === 'Function'
    ) {
      hazards.add('dynamic-function');
    } else if (tok.kind === 'keyword' && tok.value === 'throw') {
      hazards.add('untyped-throw');
    } else if (
      (tok.kind === 'keyword' && tok.value === 'typeof') ||
      (tok.value === 'Array' &&
        next?.value === '.' &&
        tokens[i + 2]?.value === 'isArray')
    ) {
      typeofCount += 1;
    }
  }

  if (hasUnboundedRecord(tokens)) hazards.add('unbounded-record');
  if (typeofCount >= 1) hazards.add('dynamic-typeof-narrowing');
  if (detectMutClosureCapture(tokens)) hazards.add('mut-closure-capture');

  const nonPureEffects = sideEffects.filter((e) => e !== 'pure');
  const ioBoundaryMixed = nonPureEffects.length >= 2;
  let score = 100 - hazards.size * 20;
  if (isFunction && !hasExplicitReturnType) score -= 15;
  if (ioBoundaryMixed) score -= 20;
  if (score < 0) score = 0;

  let grade: 'high' | 'medium' | 'low' = 'high';
  if (score < 45) grade = 'low';
  else if (score < 75) grade = 'medium';

  const notes: string[] = [];
  if (hazards.size > 0) notes.push(`清理转写障碍 (${[...hazards].join(', ')})`);
  if (isFunction && !hasExplicitReturnType)
    notes.push('补齐显式返回值类型注解');
  if (ioBoundaryMixed) {
    notes.push(`将纯计算与多层宿主 I/O (${nonPureEffects.join('+')}) 分离`);
  }

  return {
    score,
    grade,
    hazards: [...hazards].sort(),
    ioBoundaryMixed,
    recommendation:
      notes.length === 0
        ? '强契约低耦合, 可直接一对一转写为 Rust crate'
        : notes.join('; '),
  };
}

/** 评估导出 interface / type 是否自引用递归 */
export function evaluateTypeRustReadiness(
  typeName: string,
  declTokens: readonly ScannedToken[],
): RustReadinessProfile {
  const hazards: string[] = [];
  // 从下标 2 (跳过 type/interface 与自身名) 后若再出现同名引用即属递归结构
  const isSelfRef = declTokens
    .slice(2)
    .some((t) => t.kind === 'ident' && t.value === typeName);
  if (isSelfRef) hazards.push('recursive-self-ref');
  if (hasUnboundedRecord(declTokens)) hazards.push('unbounded-record');

  const score = Math.max(0, 100 - hazards.length * 25);
  let grade: 'high' | 'medium' | 'low' = 'high';
  if (score < 45) grade = 'low';
  else if (score < 75) grade = 'medium';

  return {
    score,
    grade,
    hazards: hazards.sort(),
    ioBoundaryMixed: false,
    recommendation:
      hazards.length === 0
        ? '显式类型契约可直接映射为 Rust struct/enum'
        : `类型须显式适配 (${hazards.join(', ')}: 递归改 Box/索引池, 字典改枚举)`,
  };
}
