# msh

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/msh/README.md) | **中文**

纯 Rust 3D 网格修复、流形体检、BVH 碰撞与逆向扫描计量 CLI (100% 纯 Rust 原生单二进制, 零外部运行时依赖)。

## 安装

### 1. Homebrew

```shell
brew install iyowei/tap/msh
```

### 2. 一键原生二进制安装脚本

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/msh/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/msh/install.ps1 | iex
```

### 3. 从源码构建

需要 Rust 1.85+:

```shell
cargo build --release -p msh
```

## 快速上手

```shell
# 诊断运行环境、多核能力与缓存状态
msh doctor
msh doctor --json

# 校验 STL 水密流形、悬垂面积与 3D BVH 壁厚
msh inspect part.stl --overhang --json
msh wall part.stl --json

# 双 BVH 精确间隙检测与噪点扫描网格修复
msh clearance part_a.stl part_b.stl --threshold 0.2 --json
msh repair raw_scan.stl -o clean.stl --inpaint --fair --json

# 精确 BVH SDF / 6-DOF Best-Fit 查询与常驻二进制 RPC 服务
msh sdf ref.stl -i points.json --bestfit --json
msh serve -j 0

# 管理有界缓存有效期 (默认 7 天过期 + 256 MB 上限)
msh cache
msh cache ttl 14d
msh cache clean
```

## 环境变量

| 环境变量           | 作用                                     |
| ------------------ | ---------------------------------------- |
| `MSH_LANG`         | 语言覆盖 (`zh`、`en`、`system`)          |
| `MSH_CACHE_DIR`    | 覆盖本地缓存目录                         |
| `MSH_CACHE_TTL`    | 覆盖缓存有效期 (如 `12h`、`7d`、`never`) |
| `MSH_CACHE_MAX_MB` | 覆盖缓存空间上限 (MB)                    |
| `NO_COLOR`         | 禁用终端 ANSI 颜色                       |

## 退出码

| 退出码 | 含义                   |
| ------ | ---------------------- |
| `0`    | 命令执行成功           |
| `1`    | 运行错误或参数无效     |
| `130`  | 收到 `SIGINT` 中断信号 |
