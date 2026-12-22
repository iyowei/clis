# mech

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/mech/README.md) | **中文**

纯 Rust 机械公差蒙特卡洛、运动学、保持力与截面 FEA CLI (100% 纯 Rust 原生单二进制, 零外部运行时依赖)。

## 安装

### 1. Homebrew

```shell
brew install iyowei/tap/mech
```

### 2. 一键原生二进制安装脚本

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/mech/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/mech/install.ps1 | iex
```

### 3. 从源码构建

需要 Rust 1.85+:

```shell
cargo build --release -p mech
```

## 快速上手

```shell
# 诊断运行环境、多核能力与缓存状态
mech doctor
mech doctor --json

# 公差链分析 (线性 WC/RSS、Rayon 确定性蒙特卡洛、GUM 测量不确定度 TUR)
mech tolerance stackup -i stackup.json --json
mech tolerance montecarlo -i mc.json -j 0 --json
mech tolerance uncertainty -i gage.json --json

# 3-2-1 运动学自由度 / 防呆对称、紧固件/蠕变/26向跌落保持力与 2D 截面 FEA
mech kinematics dof -i locators.json --json
mech retention fastener -i insert.json --json
mech fea section -i section.json --json

# 管理有界缓存有效期 (默认 7 天过期 + 256 MB 上限)
mech cache
mech cache ttl 14d
mech cache clean
```

## 环境变量

| 环境变量            | 作用                                     |
| ------------------- | ---------------------------------------- |
| `MECH_LANG`         | 语言覆盖 (`zh`、`en`、`system`)          |
| `MECH_CACHE_DIR`    | 覆盖本地缓存目录                         |
| `MECH_CACHE_TTL`    | 覆盖缓存有效期 (如 `12h`、`7d`、`never`) |
| `MECH_CACHE_MAX_MB` | 覆盖缓存空间上限 (MB)                    |
| `NO_COLOR`          | 禁用终端 ANSI 颜色                       |

## 退出码

| 退出码 | 含义                   |
| ------ | ---------------------- |
| `0`    | 命令执行成功           |
| `1`    | 运行错误或参数无效     |
| `130`  | 收到 `SIGINT` 中断信号 |
