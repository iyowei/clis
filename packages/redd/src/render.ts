/**
 * 严格模板渲染器: 供 `emit-podman.ts` / `emit-podman-helpers.ts` / `emit-k8s.ts` 渲染 `.tmpl` 文件。
 * 仅替换大写蛇形占位符 `{{UPPER_SNAKE}}`; 任一变量缺失或渲染后残留未替换花括号均抛 `TemplateRenderError`,
 * 但显式放行 Go/Helm 模板表达式 `{{.Field}}` (如 `podman ps --format '{{.Names}}'`), 避免误报。
 */
import { type ReddLocale, loc } from './locale.ts';

export class TemplateRenderError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'TemplateRenderError';
  }
}

const TOKEN_RE = /\{\{([A-Z0-9_]+)\}\}/g;
const GO_FORMAT_RE = /\{\{\.[A-Za-z0-9_.]+\}\}/g;
const LEFTOVER_BRACE_RE = /\{\{|\}\}/;
const ZH_BLOCK_RE = /\{\{#zh\}\}([\s\S]*?)\{\{\/zh\}\}/g;
const EN_BLOCK_RE = /\{\{#en\}\}([\s\S]*?)\{\{\/en\}\}/g;

const selectLocaleBlocks = (
  rawTemplate: string,
  locale?: ReddLocale,
): string => {
  const isEn = locale === 'en';
  return rawTemplate
    .replace(ZH_BLOCK_RE, (_full, inner: string) => (isEn ? '' : inner))
    .replace(EN_BLOCK_RE, (_full, inner: string) => (isEn ? inner : ''));
};

/**
 * 严格替换模板中全部 `{{KEY}}` 占位符并执行残留检查 (放行 `{{.GoField}}` 语法),
 * 并在占位符替换前按 `locale` 裁剪 `{{#zh}}...{{/zh}}` / `{{#en}}...{{/en}}` 双语区块。
 */
export const renderTemplate = (
  templateName: string,
  rawTemplate: string,
  vars: Record<string, string | number>,
  locale?: ReddLocale,
): string => {
  const localizedTemplate = selectLocaleBlocks(rawTemplate, locale);
  const missing = new Set<string>();
  const rendered = localizedTemplate.replace(TOKEN_RE, (_full, key: string) => {
    const val = Object.hasOwn(vars, key) ? vars[key] : undefined;
    if (val === undefined || val === null) {
      missing.add(key);
      return `{{${key}}}`;
    }
    return String(val);
  });

  if (missing.size > 0) {
    throw new TemplateRenderError(
      loc(
        locale,
        `模板 ${templateName} 缺少以下必填变量: ${[...missing].join(', ')}`,
        `Template ${templateName} is missing required variables: ${[...missing].join(', ')}`,
      ),
    );
  }
  const withoutGoFmt = rendered.replace(GO_FORMAT_RE, '');
  if (LEFTOVER_BRACE_RE.test(withoutGoFmt)) {
    throw new TemplateRenderError(
      loc(
        locale,
        `模板 ${templateName} 渲染后仍残留花括号标记 ({{ 或 }}), 请检查模板语法或变量值`,
        `Template ${templateName} still contains unrendered braces ({{ or }}) after rendering; check template syntax or variable values`,
      ),
    );
  }
  return rendered;
};
