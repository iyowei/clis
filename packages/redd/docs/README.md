# redd (API 主包与产品文档)

> 文档类型: 包级文档入口 (两级分层规则见[文档分层协议](../../../docs/designs/docs-layering.md))

redd 是面向 Podman 与 Kubernetes 的模板化 Redis 8 高性能部署装配工具, 采用「API 主包 + CLI 薄壳包」双包架构:

- **API 主包 (`@iyowei/redd`)**: 维护硬件与四层内核推导公式、严格清单校验、Redis 8 ACL v2 渲染、幂等状态锁、Podman / Kubernetes 渲染引擎与唯一参数化模板源 ([包 README](../README.md) / [中文 README](../README.zh-CN.md));
- **CLI 薄壳包 (`@iyowei/redd-cli`)**: 提供 `redd` 命令行、4 步交互式向导与双运行时启动器 ([CLI 文档](../../redd-cli/docs/README.md) / [CLI README](../../redd-cli/README.zh-CN.md))。

## 产品设计

| 文档                                                                | 一句话                                                                                                  |
| ------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| [生成器、输入清单与科学公式详解](designs/generator-and-formulas.md) | 硬件推导公式、四层内核联动、`redis-*.json` 全量字段契约、无敏伴生锁、Redis 8 ACL 模型与四拓扑生成物规格 |

## 包级 ADR

| 编号                                                                    | 标题                                                                           |
| ----------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| [0038](adrs/0038-static-rendered-config-and-acl-v2.md)                  | 采用官方镜像静态渲染 redis.conf 与 Redis 7 原生 ACL v2 替代定制构建与 sed 脚本 |
| [0039](adrs/0039-hardware-derived-redis-sizing-and-kernel-alignment.md) | 按硬件与持久化模式统一推导 COW 预留 maxmemory、留核 io-threads 与四层内核参数  |
| [0040](adrs/0040-fingerprint-isolation-and-sentinel-ha-topologies.md)   | 全链路 12 位指纹隔离与四拓扑高可用 StatefulSet / 最小权限探针设计              |

## 关联入口

- 仓库级: [文档总索引](../../../docs/README.md) / [设计文档索引](../../../docs/designs/README.md) / [仓库级架构决策记录索引](../../../docs/adrs/README.md);
- CLI 薄壳包: [redd-cli 文档](../../redd-cli/docs/README.md) / [命令面设计](../../redd-cli/docs/designs/cli-surface.md)。
