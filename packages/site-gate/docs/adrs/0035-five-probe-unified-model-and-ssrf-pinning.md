# ADR 0035: 五大统一探针模型、DNS IP 钉选防 SSRF 与基线水位线契约

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-06
> **决策者**: 沈委
> **标签**: [产品, 架构, 安全]
> **影响范围**: [packages/site-gate, packages/site-gate-cli]

## 上下文与问题

在 `site-gate` 初版落地 (HTTP + Lighthouse + CDP 冒烟三段门禁) 后, 面向真实生产站点 (`qipao.world`、`fdm.qipao.world/bridge/`) 与 AI Agent 自动化闭环暴露出四个结构性需求:

1. **探针模型碎片化与命令面过载**: 初版将 `--preset` 过载为 `mobile | desktop | both`, 且协议/首包/缓存/H2-H3 与安全头/CSP 混在单一 `http` 块中, 缺乏死链/锚点与受控短时压测探针, 无法按 `quick | ci | full` 分档执行。
2. **公网黑盒审计的 SSRF 与线缆字节失真风险**: Web `fetch()` 会自动解压 `br`/`gzip` 响应体导致 chunked 响应无法精确测量压缩后线缆字节, 且自动跟随重定向可能被公网目标经 `302` 或 DNS Rebinding 重定向至回环/内网/云元数据 (`169.254.169.254`)。
3. **可控豁免与历史基线趋势缺失**: 部分站点按产品规范主动禁用缩放 (`meta-viewport`), 需在报告中显式标记 `WAIVED` 及理由而非默默调低阈值; 连续迭代时需要按域名存档 JSONL 水位线并做回归 delta 对比。
4. **公网压测防误打爆生产**: 压测探针若无硬编码并发/时长上限与非回环目标显式授权, 容易在 AI 或脚本误触发下对公网服务造成流量冲击。

## 放弃掉的替代方案

**[方案 A: 在 `http` 门禁内无限堆叠字段, 保留 `--preset mobile|desktop` 过载]**

放弃理由: 协议、安全、性能、质量与压测各自具备独立的配置、豁免与裁剪维度; 将设备档位与探针档位混在同一旗标会让命令面与 `--json` 载荷难以扩展和理解。

**[方案 B: 仅依赖标准 `fetch()` 探测公网与依赖 `Content-Length` 估算首包体积]**

放弃理由: 现代边缘反代与流式响应常采用 `Transfer-Encoding: chunked` 不下发 `Content-Length`, 且 `fetch()` 无法在套接字层钉选已校验 IP (存在 DNS Rebinding TOCTOU 窗口)。

## 决策与理由

1. **统一五大 `Probe` 模型与 `ProbeResult` 载荷**:
   - 全部审计能力收敛为 `proto` / `sec` / `perf` / `quality` / `load` 五大探针, 统一输出 `{ id, status: PASS|WARN|FAIL|WAIVED|SKIP, durationMs, metrics, findings[], evidence }`。
   - 严格分离 `--preset <quick|ci|full>` (探针档位: `quick` 跑零浏览器 `proto+sec`, `ci` 跑 `proto+sec+perf` 及已配置冒烟, `full` 跑全量已就绪探针) 与 `--device <mobile|desktop|both>` (浏览器设备档位), 支持可重复 `--path <route>`。
   - 保留 `waivers[]` (`{ ruleId, reason, probe? }`) 统一豁免通道, 命中的规则在终端、`--json` 与 `--html` 报告中显式标记 `WAIVED` 并输出豁免理由, 不阻断 `--strict`。
2. **原生 `node:http`/`node:https` IP 钉选客户端 (`security.ts`)**:
   - 对非回环公网目标先解析全部 DNS 记录, 拒收 loopback / RFC1918 / link-local / 云元数据 (`169.254.169.254`) / CGNAT (`100.64.0.0/10`) / IPv4-mapped IPv6 / NAT64 (`64:ff9b::/96`) / 6to4 / Teredo 地址, 经自定义 `lookup` 钉选已校验 IP 消除 DNS Rebinding TOCTOU, 并手动逐跳校权重定向 (`maxRedirects = 5`)。
   - 直接计量响应流原始线缆字节, 精确对比 `raw` / `gzip` / `br` 体积与 `budgets.htmlBrBytes` / `budgets.totalCriticalBrBytes`, 解压正文设置 4 MiB 硬上限防 zip-bomb OOM。
   - 所有派生子进程统一经 `buildSanitizedChildEnv` 剔除 `BUN_OPTIONS` / `NODE_OPTIONS` / `LD_PRELOAD` / `DYLD_*` / `npm_config_*`, 并经 `LifecycleGuard` LIFO 清理栈与收尾期冻结防子进程泄漏。
3. **默认内置零外依实现 + 可选外部适配器**:
   - `proto` 内置三编码/304/预加载/预算与原生 Chrome CDP H2 vs H3 路径 MTU 黑洞探针;
   - `sec` 内置 CSP3 规则引擎 (区分 `script-src` 与 `style-src` `'unsafe-inline'`, 放行 `'wasm-unsafe-eval'`, 检查指纹头泄漏), `full` 档位可选桥接 `testssl.sh`;
   - `perf` 内置锁定版可编程 `lighthouse@13.7.0` 并预留 `PerfRunnerAdapter` 扩展接口 (`sitespeed.io` / `Browsertime`);
   - `quality` 内置 CDP 冒烟 + 零外依死链/重定向链/页内 `#anchor` 扫描, `full` 档位可选桥接 `lychee` / `axe`;
   - `load` 内置受控短时并发压测 (硬编码并发 `<= 20`、时长 `<= 15s`、总请求 `<= 500`、禁用重定向; 非回环目标按真实 DNS 解析 IP 强制要求 `--allow-load`), 可选桥接 `oha` / `h2load`。
4. **按域名基线水位线与自包含 HTML 报告**:
   - 基线存档于 `~/.cache/site-gate/<safe-host-slug>/history.jsonl` (Windows 安全 slug + `realpathSync` 根围栏防符号链接逃逸), 提供 `--save-baseline`、`--diff` 与 `site-gate baseline list|diff|prune`。
   - `--html <path>` 输出零外链自包含 HTML 摘要报告, 强制内嵌严格 `<meta http-equiv="Content-Security-Policy">` 并对全部动态字段执行 `escapeHtml`。

## 后果与权衡取舍

**正面收益**:

- 单条命令覆盖从传输层 (H2/H3 MTU / 三编码 / 304 / 首包预算) 到安全层 (CSP3 / 安全头 / TLS) 再到渲染与质量层 (Lighthouse / 冒烟 / 死链 / 压测) 的全链路确定性取证;
- 所有高风险能力 (公网压测、重定向、外部工具调用、HTML 输出与基线落盘) 均有物理硬护栏和可审计单测;
- `blank` 与 `fdm` 均可通过极简 `.site-gate.json` 100% 承接原有门禁与首包体积/豁免契约。

**代价与边界**:

- `--preset` 从初版 `mobile|desktop|both` 切换为 `quick|ci|full`, 设备档位独立为 `--device mobile|desktop|both` (`site-gate` 仍处于 `"private": true` 未首发阶段, 无外部破坏性升级负担);
- 对公网 HTTPS 站点的 H2 vs H3 探针需两次无头 Chrome 隔离加载, 在 `quick` 档位默认关闭以保持极速零浏览器体验。

## 关联引用

- 内置可编程 Lighthouse 与 Bun 优先桥接: [ADR 0033](0033-bundled-programmatic-lighthouse-and-bun-first-bridges.md)
- strict 防假绿 SKIP 策略与 `--lang` 锁定: [ADR 0034](0034-strict-anti-false-green-skip-and-lang-lock.md)
- 架构与 API 面设计: [架构、桥接与 API 面设计](../designs/site-gate-architecture.md)
