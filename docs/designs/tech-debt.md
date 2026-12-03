# 技术债登记 (Tech Debt Registry)

> 文档类型: 仓库级设计 (登记册)
> 适用对象: 本仓维护者与 AI Agent

## 纪律

- 每笔债必须有**可判定的解除条件**: 写不出「何时可清除」的条目不是债, 是伪装成债的永久妥协, 应把它写进[集合仓定位](collection-positioning.md)的「明确不做」, 或直接删除;
- 破例 (如依赖方向例外) 必须先在此登记再落地, 见[依赖方向纪律](dependency-direction.md);
- 解除后移入「已偿付」区, 保留原条目一行 (含解除日期与处置), 偿付历史不删除。

## 未偿付

| 编号  | 内容                                                                                                                  | 登记日期   | 解除条件 (触发则必须处理)                                                                                                      |
| ----- | --------------------------------------------------------------------------------------------------------------------- | ---------- | ------------------------------------------------------------------------------------------------------------------------------ |
| TD-09 | `@iyowei/cli-updater` 集成了包管理器升级、tarball/checksum 校验与独立安装卸载状态机, 编译后全量内联进每个 `-cli` 产物 | 2026-12-03 | 当需要显著压低 `-cli` 单文件分发体积或新增第 2 个复用仅探针/卸载能力而无需下载器的工具时, 按轻探针/子路径拆出独立入口 (零外依) |
| TD-10 | `packages/fan/native/ipc.c` 的 `ipc_server_thread` 采用单连接顺序 `accept` + 读写循环处理客户端请求                   | 2026-12-03 | 若实测出现多客户端并发查询超时或协议扩展长流式请求导致队列排队, 迁往非阻塞多路复用 (`poll`/`kqueue`) 或短连接超时断开守卫      |

## 已偿付

| 编号  | 内容                                                                                                                                                                                              | 偿付日期   | 处置                                                                                                                                                                                                                         |
| ----- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| TD-01 | 生成器包 (`create-*`) 发布一律不用 scope (unscoped 名)                                                                                                                                            | 2026-12-03 | `create-clis` 已公开发布为 unscoped 包 (`npm create clis` / `bun create clis` 生态惯例), 依「纪律」第 1 条写入[集合仓定位](collection-positioning.md)固化为永久命名契约, 不再列为待迁回的技术债                              |
| TD-02 | `scripts/transcription/` 与 `docs/transcription/` 目录名带领域色彩, 待改通用名                                                                                                                    | 2026-12-03 | 全仓重命名为 `scripts/conformance/` 与 `docs/conformance/`, 同步更新 `scripts/ci.ts`、根 `package.json`、`tsconfig.json`、忽略清单、`create-clis` 模板骨架与全部文档链接                                                     |
| TD-03 | 闸门清单没有单一来源, 散落在 5 处 (package.json / ci.ts / lefthook / 两个 workflow)                                                                                                               | 2026-09-30 | `scripts/ci.ts` 成为唯一的步骤清单 (分组入口 `--verify` / `--conformance` / `--only`); 所有使用方只调这一个入口, package.json 里的单项闸门脚本全部移除                                                                       |
| TD-04 | 既有 designs 文档的存量排版违规                                                                                                                                                                   | 2026-11-22 | `scripts/lint-doc-references.ts` 新增中文非代码行字符级排版守卫 (拦截中文双破折号、西文长破折号与误用全角逗号/冒号/分号/括号, 随 `lint:refs` 常驻 CI) 并清零存量违规                                                         |
| TD-05 | 模板资产里的 `.gitignore` 与 `.npmrc` 发不进 npm 面包 (生成器发售版生成出的项目缺这两份)                                                                                                          | 2026-10-01 | 模板资产改以载体名 (`_gitignore` / `_npmrc`) 随包 + 生成期还原 (`src/template-snapshot.ts` 的 `ASSET_CARRIERS` 与 `generate.ts` 的载体还原步骤); 白名单对 npm 不可发名直接拒绝; 生成物真实名由 e2e 与 heavy-smoke 双向断言   |
| TD-06 | 终端交互适配器跨包并存 (`create-clis/src/prompt.ts`、`sweep-cli/src/init-io.ts`、`wake-cli/src/init-io.ts`、`cli-updater/src/uninstall-exec.ts`、`codd-cli/src/ui/`)                              | 2026-12-03 | 在 `@iyowei/cli-tty` (`readline-session.ts`) 提炼单源 `createReadlineSession` / `parseConfirmAnswer` / `promptConfirmOnce`, 4 处 readline 问答消费方统一收口复用; 仅剩 `codd-cli/src/ui/` 独享 raw-mode 卡片向导, 零重复维护 |
| TD-07 | `scripts/lint-doc-references.ts` 的 `DOC_ALIASES` 残留旧产品区路径并随模板泄漏                                                                                                                    | 2026-11-19 | 极简两级文档迁移 (ADR 0019) 后 `lint-doc-references.ts` 升级为同目录 → 同包 → 全仓就近消歧并经 `generalize` 泛化替换包前缀, `build-template.ts` 自动按 `exclude` 包派生禁止残留词阻断本仓非模板产品路径泄漏                  |
| TD-08 | 5 个 CLI 包 (`sweep-cli` / `codd-cli` / `fan-cli` / `wake-cli` / `create-clis`) 的多文件启动器 (`bin/*`) 长期靠手工维护 5 份副本, 其中 `@iyowei/wake-cli` 一度漏发 `bin/bunfig.toml` 且混发壳脚本 | 2026-12-03 | 提炼单一生成器 [scripts/generate-launchers.ts](../../scripts/generate-launchers.ts) 与模板原语, 5 包统一重生成且收口 `@iyowei/wake-cli` `files` 白名单, 并由 `lint:cli` 执行字节级等价门禁防止漂移                           |

## 修订记录

| 日期       | 修订                                                                                                |
| ---------- | --------------------------------------------------------------------------------------------------- |
| 2026-09-30 | 初稿: 纪律、TD-01 至 TD-03 登记                                                                     |
| 2026-09-30 | TD-03 偿付 (闸门清单单源化落地), 移入已偿付区                                                       |
| 2026-10-01 | TD-05 登记并当日偿付 (载体改名 + 生成期还原, 见已偿付区)                                            |
| 2026-10-01 | TD-06 登记 (readline 适配器跨包重复, 解除条件 = 第三个消费者时抽库)                                 |
| 2026-10-01 | TD-07 登记 (第二实例验证发现: DOC_ALIASES 残留原产品路径)                                           |
| 2026-11-19 | TD-07 偿付 (两级文档就近消歧 + 排除包禁词阻断泄漏), 移入已偿付区                                    |
| 2026-11-20 | TD-06 路径同步为 `sweep-cli/src/init-io.ts` 并纳入 `codd-cli/src/ui/` 三包并存                      |
| 2026-11-22 | TD-02 范围补入 `docs/transcription/`, TD-07 处置说明校准为 `generalize` 泛化替换                    |
| 2026-11-22 | TD-04 偿付 (排版守卫并入 `lint:refs` 常驻 CI), TD-06 解除条件校准为第 2 个卡片向导阈值              |
| 2026-12-03 | TD-06 盘点范围补入 `wake-cli/src/init-io.ts` 与 `cli-updater/src/uninstall-exec.ts`                 |
| 2026-12-03 | TD-01 固化归档、TD-02 重命名落地为 `conformance/`、TD-06 提炼入 `cli-tty`: 全部技术债清零移入已偿付 |
| 2026-12-03 | 偿付 TD-08 (5 包启动器单源化收口并由 `lint:cli` 强制校验); 登记可量化未偿付项 TD-09 与 TD-10        |
