# `@iyowei/taut-cli` 命令面契约

> 文档类型: CLI 薄壳包文档
> 适用对象: 本仓维护者与 AI Agent
> 主包架构与产品 ADR: [packages/taut/docs/README.md](../../taut/docs/README.md)
> 返回仓库级总索引: [docs/README.md](../../../docs/README.md)

`taut` 是 `@iyowei/taut` 的薄壳命令行入口, 严格遵循全仓跨 CLI 契约 ([ADR 0028](../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md) 与 [ADR 0031](../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md))。

## 命令面与选项

| 命令 / 选项                     | 语义                                                                                                                |
| ------------------------------- | ------------------------------------------------------------------------------------------------------------------- |
| `taut [dir]` / `taut run [dir]` | 执行自动识别技术栈的反向体检 (默认 `dead,copy,artifact`)                                                            |
| `taut doctor [dir]`             | 探测目标技术栈与全部第三方工具可用性、版本及安装建议                                                                |
| `--only <dims>`                 | 按逗号筛选运行维度 (`dead`, `copy`, `artifact`)                                                                     |
| `--strict`                      | 严格门禁: 告警视同失败 (退出 `1`), 缺失必需第三方工具退出 `3`                                                       |
| `--diff <file>`                 | 与历史 `--json` 报告对比新增/已消解条目与产物体积变化 (缺值或空格后紧跟 `-` 旗标时返回 `INVALID_ARGUMENT` 退出 `2`) |
| `--`                            | 终止选项解析, 允许后续位置参数 `targetDir` 以 `-` 开头 (如 `taut -- -my-dir`)                                       |
| `--json`                        | 输出确定性 JSON 载荷 (错误写 `stderr` 且 `stdout` 置空)                                                             |
| `--lang <system\|en\|zh>`       | 单次覆盖输出语言 (`--lang en` 严格零 CJK)                                                                           |
| `lang` / `update` / `uninstall` | 全仓统一语言偏好、自更新与自卸载控制面                                                                              |

## 退出码契约

- `0`: 体检通过或控制面命令成功;
- `1`: 体检未通过 (存在 `error`, 或 `--strict` 下存在 `warn`) 或运行期异常;
- `2`: 命令行参数或维度名非法 (`INVALID_ARGUMENT`);
- `3`: `--strict` 模式下存在缺失的必需第三方体检工具;
- `130`: 用户主动中断 (`SIGINT`)。
