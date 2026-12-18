# ADR 0052: `taut` 第三方优先反向体检 CLI、TS/Bun 双包形态与三支柱边界

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-18
> **决策者**: 沈委
> **标签**: [产品, 架构, 性能, 工程门禁]
> **影响范围**: packages/taut, packages/taut-cli

---

## 上下文与问题 (Context & Problem)

在多轮深挖 Rust / Swift / TypeScript 工程性能与质量 (包括 `packages/snap` 的 766 MB `IOSurface` 泄漏、500 MB 字体堆炸弹、陈旧 `target/release` 产物错位、未使用的 `objc2-app-kit` 特性与废弃 API 排查) 后, 暴露出两项共性痛点:

1. **文档与提示词无法替代确定性反向体检**: 0 死代码、0 冗余依赖与特性、废弃 API、0 拷贝热边界与产物新鲜度等工程底线, 若仅靠提示词记忆或人工肉眼审查, 极易在迭代中回退;
2. **`clis` 缺少覆盖「源码内功与运行态卫生」的独立体检 CLI**: 仓内已有覆盖外缘黑盒站点的 `rim` 与覆盖服务端容器就绪度的 `rig`, 但没有任何工具统一编排 `knip` / `oxlint` / `cargo-machete` / `cargo clippy` / `lipo` / `otool` 并补齐零拷贝与产物新鲜度盲区。

## 放弃掉的替代方案 (Options Considered & Rejected)

**[方案 A: 把这些检查直接塞进 `rig` 或 `rim` 作为新增子命令]**

放弃理由: 破坏职责单一原则。`rim` 聚焦外部 URL 黑盒观测, `rig` 聚焦容器/12-Factor 运维就绪; 把 Rust/Swift/TS 源码级死代码、特性审计与零拷贝静态/运行态检查混入其中会造成依赖膨胀、概念失焦并破坏现有 `rim-loop` / `rig-loop` 契约。

**[方案 B: 用原生 Rust 编写 `taut` 并自行重造全部语言的静态分析器]**

放弃理由: 违背「能用第三方先用第三方」与 YAGNI 原则。`taut` 95% 的重计算由外部专业工具 (`knip`、`oxlint`、`cargo-machete`、`cargo clippy`、`periphery`、`lipo`、`otool`、`footprint`) 承担, 主体本质是跨平台子进程编排、JSON 聚合与极薄盲区扫描; 采用与 `rim`/`rig` 一致的 TS/Bun 对称双包可直接复用 `@iyowei/cli-i18n`、`@iyowei/cli-updater`、`new:tool`、`lint:cli` 及 npm/Homebrew 流水线, 且 Phase 2 接入 Node/Bun 0 GC 波动探针更天然。

## 决策与理由 (Decision & Why)

1. **独立新增 `taut` 对称双包 (`@iyowei/taut` + `@iyowei/taut-cli`)**:
   - 与 `rim` (外缘)、`rig` (运维) 组成 `clis` 确定性体检三支柱, 主包保持零运行期外部依赖 (`sideEffects: false`) 与原生双语 (`locale: 'zh' | 'en'`), CLI 薄壳复用全仓统一契约 (`--json` / `--strict` / `--diff` / `--lang` / 自更新与自卸载)。
2. **确立「第三方优先 + 极薄盲区探针」分层原则**:
   - `dead` 优先编排 `knip`、`oxlint` (含 `deprecated`)、`cargo-machete`、`cargo clippy` (含 `dead_code`/`unused_imports`/`deprecated`) 与 `periphery`, 仅补充第三方缺失的 `Cargo.toml` 符号特性零引用检查 (`dead/rust-unused-feature`) 与重型多编解码默认特性膨胀检查 (`dead/rust-default-features-bloat`);
   - `copy` 聚焦第三方 linter 空白区 (CoreAnimation `removeFromSuperlayer` 缺 `setContents(None)`、热路径 JSON/大缓冲拷贝、macOS 无条件跨端兜底依赖、TS 循环 `.slice()`), 并提供行内 `taut-ignore` 豁免;
   - `artifact` 封装 `lipo -info` / `otool -L` (放行 `/System/Library/*`、`/usr/lib/*` 与 `@rpath/libswift*`) 并强制校验 `target/release/<bin>` `mtime >= 最新源码` 与本地入口软链一致性。
3. **诚实跳过与严格退出码**:
   - 缺失可选第三方工具时输出明确安装命令, 绝不静默伪绿; `--strict` 下存在缺失必需工具返回退出码 `3`, 校验失败返回 `1`, 用法错误返回 `2`。

## 后果与权衡取舍 (Consequences & Trade-offs)

**正面收益**

- **人机同源确定性闭环**: 人类本地运行与 AI Agent (含未来 `dotAI` 闭环工作流) 消费完全一致的 `--json` / `--diff` 报告;
- **立即可用且低维护税**: Phase 1 零外部运行时依赖, 实测可在毫秒级检出 `packages/snap` 真实 `CALayer` 泄漏、未用特性与陈旧 release 产物。

**代价与风险**

- **部分深度能力依赖宿主机安装对应第三方工具**: 如 `cargo-machete`、`knip`、`periphery`, 需通过 `taut doctor` 清晰提示安装路径;
- **静态 `copy` 与 `feature` 规则存在少量启发式边界**: 通过词边界匹配、跳过测试文件/`#[cfg(test)]` 及 `taut-ignore` 豁免将误报压至最低。

## 验证方式与关联引用 (Validation & References)

- 架构与探针矩阵详述见 [系统架构、三支柱边界与第三方优先探针协议](../designs/taut-architecture.md);
- `packages/taut/src/index.test.ts` 与 `packages/taut-cli/src/cli.test.ts` 覆盖技术栈探测、`copy` 探针、`artifact` 新鲜度与 `lipo`/`otool`、`dead` 废弃 API 与未引用 Cargo feature、`--strict` 退出码 `3` 与 `--lang en` 零 CJK;
- 全仓闸门 `lint:tools`、`lint:deps`、`lint:cli`、`lint:platform`、`lint:lockfile` 与 `lint:refs` 持续守卫。
