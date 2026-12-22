#!/bin/sh
set -eu

# clis 统一 POSIX 一键安装器 (macOS / Linux)
# 自动探测系统 bun / node (>= 22.18.0); 未满足时默认下载安装隔离私有 Bun 运行时。

DEFAULT_REGISTRY="https://registry.npmjs.org"
DEFAULT_INSTALLER_URL="https://raw.githubusercontent.com/iyowei/clis/main/install.sh"
DEFAULT_GITHUB_REPO="iyowei/clis"
TOOL_RUNTIME="bun"

TOOL_ARG="${CLIS_TOOL:-}"
POSITIONAL_TOOL_SEEN=0
EXPLICIT_VERSION=""
EXPLICIT_INSTALLER_URL=""
EXPLICIT_BUN_URL=""
EXPLICIT_REGISTRY=""
FROM_TARBALL=""
TARBALL_SHA256=""
EXPLICIT_NO_PATH=""
UNINSTALL=0
ASSUME_YES=0
SHOW_HELP=0
LANG_ARG="${CLIS_LANG:-}"
IS_EN=0

resolve_installer_lang() {
  _raw_lang=$(printf '%s' "${LANG_ARG:-${LC_ALL:-${LANG:-}}}" | tr '[:upper:]' '[:lower:]')
  case "$_raw_lang" in
    en|en_*|en-*|en.*) IS_EN=1 ;;
    *) IS_EN=0 ;;
  esac
}

resolve_installer_lang

say() {
  printf '%s\n' "$*"
}

warn() {
  if [ "$IS_EN" -eq 1 ]; then
    printf 'Warning: %s\n' "$*" >&2
  else
    printf '警告: %s\n' "$*" >&2
  fi
}

die() {
  if [ "$IS_EN" -eq 1 ]; then
    printf 'Error: %s\n' "$*" >&2
  else
    printf '错误: %s\n' "$*" >&2
  fi
  exit 1
}

print_help() {
  if [ "$IS_EN" -eq 1 ]; then
    cat <<'EOF'
clis unified one-click installer (macOS / Linux)

Usage:
  install.sh [tool] [options]
  curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/install.sh | sh -s -- codd

Supported tools:
EOF
    # BEGIN:GENERATED_TOOLS_HELP_TOOLS_EN
    cat <<'EOF'
  codd         @iyowei/codd-cli       Template-driven MongoDB 9.0 provisioning generator (Podman / K8s Helm)
  create-clis  create-clis            Standalone clis collection repository scaffolder
  sweep        @iyowei/sweep-cli      Multi-toolchain workspace cleaner
  fan          @iyowei/fan-cli        macOS AppleSMC fan monitor & controller (macOS only)
  wake         @iyowei/wake-cli       Subnet-aware Wake-on-LAN & SSH relay CLI
  rim          @iyowei/rim-cli        All-in-one website audit & release gate (proto, sec, perf, quality, load)
  doze         @iyowei/doze-cli       Cross-OS remote sleep CLI via SSH (Windows / Linux / macOS)
  watermark    @iyowei/watermark-cli  High-performance image watermarking CLI powered by libvips
  redd         @iyowei/redd-cli       Template-driven Redis 8 provisioning generator (Podman / K8s Helm)
  rig          @iyowei/rig-cli        Server engineering & container readiness gate (12-Factor, container, compose, stack)
  reel         @iyowei/reel-cli       HD terminal demo video & GIF renderer (VHS, 1080p, centered frame)
  slim         @iyowei/slim-cli       Lossless-first image compressor (PNG, JPEG, AVIF, WebP)
  taut         @iyowei/taut-cli       Code & runtime hygiene gate (zero dead code, memory, zero-copy, artifacts)
  m3f          m3f                    Pure-Rust deterministic 3MF / FDM auditor, physics solver & preflight CLI
  msh          msh                    Pure-Rust 3D mesh repair, manifold/wall audit, BVH SDF & scan metrology CLI
  mech         mech                   Pure-Rust mechanical tolerance stackup, kinematics, retention & section FEA CLI
EOF
    # END:GENERATED_TOOLS_HELP_TOOLS_EN
    cat <<'EOF'

Options:
  --tool <name>             CLI tool to install (or pass as first positional arg, e.g. install.sh codd)
  --version <ver>           Target CLI version or dist-tag (default: latest)
  --installer-url <url>     Custom URL for the unified installer script (used by per-tool wrappers)
  --bun-url <url>           Custom private Bun download URL (.zip URL / release dir / {file} template)
  --registry <url>          Custom npm registry URL for CLI & deps (default: https://registry.npmjs.org)
  --from-tarball <path|url> Skip registry and install from a local .tgz or direct tarball URL
  --tarball-sha256 <hex>    Expected SHA-256 hex digest for --from-tarball package archive
  --no-path                 Skip PATH guidance output
  --uninstall               Uninstall the specified tool (delegates to `<cli> uninstall --yes` when available)
  --lang <zh|en>            Installer output language (default: auto from CLIS_LANG / LANG)
  -y, --yes                 Non-interactive confirmation
  -h, --help                Show this help message

EOF
    # BEGIN:GENERATED_TOOLS_HELP_ENV_EN
    cat <<'EOF'
Environment variables (<TOOL>: CODD / CREATE_CLIS / SWEEP / FAN / WAKE / RIM / DOZE / WATERMARK / REDD / RIG / REEL / SLIM / TAUT / M3F / MSH / MECH; also supports CLIS_* / NPM_CONFIG_REGISTRY):
EOF
    # END:GENERATED_TOOLS_HELP_ENV_EN
    cat <<'EOF'
  <TOOL>_BUN_URL / <TOOL>_REGISTRY / NPM_CONFIG_REGISTRY /
  <TOOL>_VERSION / <TOOL>_INSTALL_HOME / <TOOL>_BIN_DIR / <TOOL>_NO_MODIFY_PATH / CLIS_LANG
  (Per-tool wrappers also support <TOOL>_INSTALLER_URL; no CLIS_INSTALLER_URL fallback)
EOF
    return 0
  fi
  cat <<'EOF'
clis 统一一键安装脚本 (macOS / Linux)

用法:
  install.sh [工具名] [选项]
  curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/install.sh | sh -s -- codd

支持工具:
EOF
  # BEGIN:GENERATED_TOOLS_HELP_TOOLS_ZH
  cat <<'EOF'
  codd         @iyowei/codd-cli       模板化 MongoDB 9.0 部署装配器 (Podman / K8s Helm)
  create-clis  create-clis            独立 clis 集合仓脚手架生成器
  sweep        @iyowei/sweep-cli      通用多技术栈工作区清理器
  fan          @iyowei/fan-cli        macOS 风扇查看与手动控制器 (仅 macOS)
  wake         @iyowei/wake-cli       跨网段 Wake-on-LAN 与 SSH 中继远程唤醒器
  rim          @iyowei/rim-cli        开箱即用的站点体检与上线门禁 (协议 / 安全 / 性能 / 质量 / 压测)
  doze         @iyowei/doze-cli       跨平台远程休眠与睡眠锁诊断工具 (Windows / Linux / macOS)
  watermark    @iyowei/watermark-cli  命令行图片水印工具 (基于 libvips 的高性能贴图)
  redd         @iyowei/redd-cli       模板化 Redis 8 部署装配器 (Podman / K8s Helm)
  rig          @iyowei/rig-cli        服务端工程与容器就绪度门禁 (12-Factor / 容器 / 编排 / 技术栈)
  reel         @iyowei/reel-cli       高清终端演示视频与 GIF 渲染器 (VHS / 1080P / 居中浮窗)
  slim         @iyowei/slim-cli       默认 100% 数学无损的图片压缩工具 (PNG / JPEG / AVIF / WebP)
  taut         @iyowei/taut-cli       代码与运行态极客体检门禁 (0 死代码 / 内存稳态 / 0 拷贝 / 产物纯净)
  m3f          m3f                    纯 Rust 3MF / FDM 确定性工程审计、物理闭式求解与打印前置体检 CLI
  msh          msh                    纯 Rust 3D 网格修复、流形体检、BVH 碰撞与逆向扫描计量 CLI
  mech         mech                   纯 Rust 机械公差蒙特卡洛、运动学、保持力与截面 FEA CLI
EOF
  # END:GENERATED_TOOLS_HELP_TOOLS_ZH
  cat <<'EOF'

选项:
  --tool <name>             要安装的 CLI 工具名 (也可直接作为首参数, 如 install.sh codd)
  --version <ver>           指定目标 CLI 的版本或标签 (默认: latest)
  --installer-url <url>     自定义主安装脚本本身的完整下载地址 (包入口脚本拉取主脚本时使用)
  --bun-url <url>           自定义私有 Bun 运行时下载地址 (支持 .zip 完整直链 / Release 目录 / {file} 模板)
  --registry <url>          自定义 npm 软件源地址, 用于下载目标 CLI 及依赖 (默认: https://registry.npmjs.org)
  --from-tarball <path|url> 跳过 npm 源, 直接从本地 .tgz 文件或下载直链安装目标 CLI 压缩包 (如 npm pack 产物)
  --tarball-sha256 <hex>    搭配 --from-tarball 校验外层压缩包的 SHA-256 十六进制摘要
  --no-path                 跳过 PATH 配置引导提示
  --uninstall               卸载指定工具 (优先委托 `<cli> uninstall --yes` 完整清理守护与配置)
  --lang <zh|en>            安装脚本界面语言 (默认按 CLIS_LANG / LANG 自动检测)
  -y, --yes                 非交互自动确认
  -h, --help                显示此帮助信息

EOF
  # BEGIN:GENERATED_TOOLS_HELP_ENV_ZH
  cat <<'EOF'
环境变量 (支持 <TOOL> 为 CODD / CREATE_CLIS / SWEEP / FAN / WAKE / RIM / DOZE / WATERMARK / REDD / RIG / REEL / SLIM / TAUT / M3F / MSH / MECH, 亦兼容共享 CLIS_* / NPM_CONFIG_REGISTRY):
EOF
  # END:GENERATED_TOOLS_HELP_ENV_ZH
  cat <<'EOF'
  <TOOL>_BUN_URL / <TOOL>_REGISTRY / NPM_CONFIG_REGISTRY /
  <TOOL>_VERSION / <TOOL>_INSTALL_HOME / <TOOL>_BIN_DIR / <TOOL>_NO_MODIFY_PATH / CLIS_LANG
  (单工具入口脚本另支持 <TOOL>_INSTALLER_URL, 不读取共享 CLIS_INSTALLER_URL)
EOF
}

require_nonempty_opt() {
  _opt_name="$1"
  _opt_val="$2"
  _opt_trimmed=$(printf '%s' "$_opt_val" | tr -d ' \t\r\n')
  [ -n "$_opt_trimmed" ] || die "${_opt_name} 参数值不能为空"
}

has_ctrl_char() {
  _ctrl_raw="${1}x"
  _ctrl_clean=$(LC_ALL=C printf '%s' "$_ctrl_raw" | LC_ALL=C tr -d '\001-\037\177')
  [ "$_ctrl_raw" != "$_ctrl_clean" ]
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      -h|--help)
        SHOW_HELP=1
        shift
        ;;
      --tool)
        [ "$#" -ge 2 ] || die "--tool 需要参数值"
        require_nonempty_opt "--tool" "$2"
        TOOL_ARG="$2"
        shift 2
        ;;
      --tool=*)
        TOOL_ARG="${1#--tool=}"
        require_nonempty_opt "--tool" "$TOOL_ARG"
        shift
        ;;
      --version)
        [ "$#" -ge 2 ] || die "--version 需要参数值"
        require_nonempty_opt "--version" "$2"
        EXPLICIT_VERSION="$2"
        shift 2
        ;;
      --version=*)
        EXPLICIT_VERSION="${1#--version=}"
        require_nonempty_opt "--version" "$EXPLICIT_VERSION"
        shift
        ;;
      --installer-url)
        [ "$#" -ge 2 ] || die "--installer-url 需要参数值"
        require_nonempty_opt "--installer-url" "$2"
        EXPLICIT_INSTALLER_URL="$2"
        shift 2
        ;;
      --installer-url=*)
        EXPLICIT_INSTALLER_URL="${1#--installer-url=}"
        require_nonempty_opt "--installer-url" "$EXPLICIT_INSTALLER_URL"
        shift
        ;;
      --bun-url)
        [ "$#" -ge 2 ] || die "--bun-url 需要参数值"
        require_nonempty_opt "--bun-url" "$2"
        EXPLICIT_BUN_URL="$2"
        shift 2
        ;;
      --bun-url=*)
        EXPLICIT_BUN_URL="${1#--bun-url=}"
        require_nonempty_opt "--bun-url" "$EXPLICIT_BUN_URL"
        shift
        ;;
      --registry)
        [ "$#" -ge 2 ] || die "--registry 需要参数值"
        require_nonempty_opt "--registry" "$2"
        EXPLICIT_REGISTRY="$2"
        shift 2
        ;;
      --registry=*)
        EXPLICIT_REGISTRY="${1#--registry=}"
        require_nonempty_opt "--registry" "$EXPLICIT_REGISTRY"
        shift
        ;;
      --from-tarball)
        [ "$#" -ge 2 ] || die "--from-tarball 需要参数值"
        require_nonempty_opt "--from-tarball" "$2"
        FROM_TARBALL="$2"
        shift 2
        ;;
      --from-tarball=*)
        FROM_TARBALL="${1#--from-tarball=}"
        require_nonempty_opt "--from-tarball" "$FROM_TARBALL"
        shift
        ;;
      --tarball-sha256)
        [ "$#" -ge 2 ] || die "--tarball-sha256 需要参数值"
        require_nonempty_opt "--tarball-sha256" "$2"
        TARBALL_SHA256="$2"
        shift 2
        ;;
      --tarball-sha256=*)
        TARBALL_SHA256="${1#--tarball-sha256=}"
        require_nonempty_opt "--tarball-sha256" "$TARBALL_SHA256"
        shift
        ;;
      --no-path)
        EXPLICIT_NO_PATH="1"
        shift
        ;;
      --uninstall)
        UNINSTALL=1
        shift
        ;;
      --lang)
        [ "$#" -ge 2 ] || die "--lang requires a value (zh | en)"
        require_nonempty_opt "--lang" "$2"
        LANG_ARG="$2"
        resolve_installer_lang
        shift 2
        ;;
      --lang=*)
        LANG_ARG="${1#--lang=}"
        require_nonempty_opt "--lang" "$LANG_ARG"
        resolve_installer_lang
        shift
        ;;
      -y|--yes)
        ASSUME_YES=1
        shift
        ;;
      --)
        shift
        break
        ;;
      -*)
        die "未知选项: $1 (传 --help 查看帮助)"
        ;;
      *)
        if [ -z "$TOOL_ARG" ]; then
          TOOL_ARG="$1"
          POSITIONAL_TOOL_SEEN=1
          shift
        elif [ "$POSITIONAL_TOOL_SEEN" -eq 0 ] && [ "$1" = "$TOOL_ARG" ]; then
          POSITIONAL_TOOL_SEEN=1
          shift
        else
          die "多余或冲突的位置参数: $1 (已指定工具 $TOOL_ARG; 传 --help 查看帮助)"
        fi
        ;;
    esac
  done
}

prompt_tool_if_needed() {
  [ -n "$TOOL_ARG" ] && return 0

  if [ -z "${CI:-}" ] && [ -z "${CLIS_NON_INTERACTIVE:-}" ] && [ "$ASSUME_YES" -eq 0 ]; then
    _tty_out=""
    if [ -t 0 ]; then
      _tty_out="stdout"
    elif [ -r /dev/tty ]; then
      _tty_out="/dev/tty"
    fi

    if [ -n "$_tty_out" ]; then
      if [ "$IS_EN" -eq 1 ]; then
        # BEGIN:GENERATED_TOOLS_MENU_EN
        _menu_text="
Select a CLI tool to install:
  1) codd         (Template-driven MongoDB 9.0 provisioning generator)
  2) create-clis  (Standalone clis collection repository scaffolder)
  3) sweep        (Multi-toolchain workspace cleaner)
  4) fan          (macOS AppleSMC fan monitor & controller)
  5) wake         (Subnet-aware Wake-on-LAN & SSH relay CLI)
  6) rim          (All-in-one website audit & release gate)
  7) doze         (Cross-OS remote sleep CLI via SSH)
  8) watermark    (High-performance image watermarking CLI powered by libvips)
  9) redd         (Template-driven Redis 8 provisioning generator)
  10) rig          (Server & container readiness gate)
  11) reel         (HD terminal demo video & GIF renderer)
  12) slim         (Lossless-first image compressor & progressive transcoder)
  13) taut         (Code & runtime hygiene reverse checkup gate)
  14) m3f          (Pure-Rust 3MF / FDM auditor & physics solver)
  15) msh          (Pure-Rust 3D mesh repair & scan metrology)
  16) mech         (Pure-Rust mechanical tolerance, kinematics & FEA)
Enter choice [1-16]: "
        # END:GENERATED_TOOLS_MENU_EN
      else
        # BEGIN:GENERATED_TOOLS_MENU_ZH
        _menu_text="
请选择要安装的 CLI 工具:
  1) codd         (模板化 MongoDB 9.0 部署装配器)
  2) create-clis  (独立 clis 集合仓脚手架生成器)
  3) sweep        (多技术栈工作区清理器)
  4) fan          (macOS 风扇查看与手动控制)
  5) wake         (跨网段 Wake-on-LAN 与 SSH 中继唤醒器)
  6) rim          (全链路站点体检与上线门禁)
  7) doze         (跨平台 SSH 远程休眠与睡眠锁诊断)
  8) watermark    (命令行图片水印工具 (基于 libvips 的高性能贴图))
  9) redd         (模板化 Redis 8 部署装配器)
  10) rig          (服务端工程与容器就绪度门禁)
  11) reel         (高清终端演示视频与 GIF 渲染器)
  12) slim         (默认无损的图片压缩与渐进式转码器)
  13) taut         (代码与运行态反向体检门禁)
  14) m3f          (纯 Rust 3MF / FDM 工程审计与物理求解器)
  15) msh          (纯 Rust 3D 网格修复与扫描计量)
  16) mech         (纯 Rust 机械公差、运动学与截面 FEA)
输入序号 [1-16]: "
        # END:GENERATED_TOOLS_MENU_ZH
      fi
      if [ "$_tty_out" = "stdout" ]; then
        printf '%s' "$_menu_text"
        read -r _choice || true
      else
        printf '%s' "$_menu_text" >/dev/tty
        read -r _choice </dev/tty || true
      fi
    else
      _choice=""
    fi

    case "${_choice:-}" in
      # BEGIN:GENERATED_TOOLS_MENU_CASE
      1|codd) TOOL_ARG="codd" ;;
      2|create-clis) TOOL_ARG="create-clis" ;;
      3|sweep) TOOL_ARG="sweep" ;;
      4|fan) TOOL_ARG="fan" ;;
      5|wake) TOOL_ARG="wake" ;;
      6|rim) TOOL_ARG="rim" ;;
      7|doze) TOOL_ARG="doze" ;;
      8|watermark) TOOL_ARG="watermark" ;;
      9|redd) TOOL_ARG="redd" ;;
      10|rig) TOOL_ARG="rig" ;;
      11|reel) TOOL_ARG="reel" ;;
      12|slim) TOOL_ARG="slim" ;;
      13|taut) TOOL_ARG="taut" ;;
      14|m3f) TOOL_ARG="m3f" ;;
      15|msh) TOOL_ARG="msh" ;;
      16|mech) TOOL_ARG="mech" ;;
      # END:GENERATED_TOOLS_MENU_CASE
      "") ;;
      *)
        if [ "$IS_EN" -eq 1 ]; then
          die "Invalid selection: $_choice"
        else
          die "无效选择: $_choice"
        fi
        ;;
    esac
  fi

  if [ -z "$TOOL_ARG" ]; then
    _hint_url="${EXPLICIT_INSTALLER_URL:-$DEFAULT_INSTALLER_URL}"
    if [ "$IS_EN" -eq 1 ]; then
      # BEGIN:GENERATED_TOOLS_NO_TOOL_EN
      die "No tool specified. Pass --tool <codd|create-clis|sweep|fan|wake|rim|doze|watermark|redd|rig|reel|slim|taut|m3f|msh|mech>, for example:
  curl -fsSL ${_hint_url} | sh -s -- --tool codd"
      # END:GENERATED_TOOLS_NO_TOOL_EN
    fi
    # BEGIN:GENERATED_TOOLS_NO_TOOL_ZH
    die "未指定工具名称。请传 --tool <codd|create-clis|sweep|fan|wake|rim|doze|watermark|redd|rig|reel|slim|taut|m3f|msh|mech>, 例如:
  curl -fsSL ${_hint_url} | sh -s -- --tool codd"
    # END:GENERATED_TOOLS_NO_TOOL_ZH
  fi
}

resolve_tool_spec() {
  case "$TOOL_ARG" in
    # BEGIN:GENERATED_TOOLS_RESOLVE_TOOL_SPEC
    codd|codd-cli|@iyowei/codd-cli)
      TOOL_KEY="codd"
      TOOL_PREFIX="CODD"
      PKG_NAME="@iyowei/codd-cli"
      BIN_NAME="codd"
      ENTRY_FILE="codd.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    create-clis)
      TOOL_KEY="create-clis"
      TOOL_PREFIX="CREATE_CLIS"
      PKG_NAME="create-clis"
      BIN_NAME="create-clis"
      ENTRY_FILE="create-clis.mjs"
      DIST_FILE="create-clis.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    sweep|sweep-cli|@iyowei/sweep-cli)
      TOOL_KEY="sweep"
      TOOL_PREFIX="SWEEP"
      PKG_NAME="@iyowei/sweep-cli"
      BIN_NAME="sweep"
      ENTRY_FILE="sweep.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    fan|fan-cli|@iyowei/fan-cli)
      TOOL_KEY="fan"
      TOOL_PREFIX="FAN"
      PKG_NAME="@iyowei/fan-cli"
      BIN_NAME="fan"
      ENTRY_FILE="fan.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="darwin"
      ;;
    wake|wake-cli|@iyowei/wake-cli)
      TOOL_KEY="wake"
      TOOL_PREFIX="WAKE"
      PKG_NAME="@iyowei/wake-cli"
      BIN_NAME="wake"
      ENTRY_FILE="wake.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    rim|rim-cli|@iyowei/rim-cli)
      TOOL_KEY="rim"
      TOOL_PREFIX="RIM"
      PKG_NAME="@iyowei/rim-cli"
      BIN_NAME="rim"
      ENTRY_FILE="rim.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    doze|doze-cli|@iyowei/doze-cli)
      TOOL_KEY="doze"
      TOOL_PREFIX="DOZE"
      PKG_NAME="@iyowei/doze-cli"
      BIN_NAME="doze"
      ENTRY_FILE="doze.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    watermark|watermark-cli|@iyowei/watermark-cli)
      TOOL_KEY="watermark"
      TOOL_PREFIX="WATERMARK"
      PKG_NAME="@iyowei/watermark-cli"
      BIN_NAME="watermark"
      ENTRY_FILE="watermark.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    redd|redd-cli|@iyowei/redd-cli)
      TOOL_KEY="redd"
      TOOL_PREFIX="REDD"
      PKG_NAME="@iyowei/redd-cli"
      BIN_NAME="redd"
      ENTRY_FILE="redd.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    rig|rig-cli|@iyowei/rig-cli)
      TOOL_KEY="rig"
      TOOL_PREFIX="RIG"
      PKG_NAME="@iyowei/rig-cli"
      BIN_NAME="rig"
      ENTRY_FILE="rig.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    reel|reel-cli|@iyowei/reel-cli)
      TOOL_KEY="reel"
      TOOL_PREFIX="REEL"
      PKG_NAME="@iyowei/reel-cli"
      BIN_NAME="reel"
      ENTRY_FILE="reel.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    slim|slim-cli|@iyowei/slim-cli)
      TOOL_KEY="slim"
      TOOL_PREFIX="SLIM"
      PKG_NAME="@iyowei/slim-cli"
      BIN_NAME="slim"
      ENTRY_FILE="slim.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    taut|taut-cli|@iyowei/taut-cli)
      TOOL_KEY="taut"
      TOOL_PREFIX="TAUT"
      PKG_NAME="@iyowei/taut-cli"
      BIN_NAME="taut"
      ENTRY_FILE="taut.mjs"
      DIST_FILE="cli.js"
      TOOL_RUNTIME="bun"
      ONLY_OS="all"
      ;;
    m3f)
      TOOL_KEY="m3f"
      TOOL_PREFIX="M3F"
      PKG_NAME="m3f"
      BIN_NAME="m3f"
      ENTRY_FILE="m3f"
      DIST_FILE="m3f"
      TOOL_RUNTIME="native-binary"
      ONLY_OS="all"
      ;;
    msh)
      TOOL_KEY="msh"
      TOOL_PREFIX="MSH"
      PKG_NAME="msh"
      BIN_NAME="msh"
      ENTRY_FILE="msh"
      DIST_FILE="msh"
      TOOL_RUNTIME="native-binary"
      ONLY_OS="all"
      ;;
    mech)
      TOOL_KEY="mech"
      TOOL_PREFIX="MECH"
      PKG_NAME="mech"
      BIN_NAME="mech"
      ENTRY_FILE="mech"
      DIST_FILE="mech"
      TOOL_RUNTIME="native-binary"
      ONLY_OS="all"
      ;;
    *)
      die "不支持的工具: $TOOL_ARG (可选: codd, create-clis, sweep, fan, wake, rim, doze, watermark, redd, rig, reel, slim, taut, m3f, msh, mech)"
      ;;
    # END:GENERATED_TOOLS_RESOLVE_TOOL_SPEC
  esac
}

get_tool_env() {
  _suffix="$1"
  case "${TOOL_KEY}:${_suffix}" in
    # BEGIN:GENERATED_TOOLS_GET_TOOL_ENV
    codd:INSTALLER_URL)          printf '%s' "${CODD_INSTALLER_URL:-}" ;;
    create-clis:INSTALLER_URL)   printf '%s' "${CREATE_CLIS_INSTALLER_URL:-}" ;;
    sweep:INSTALLER_URL)         printf '%s' "${SWEEP_INSTALLER_URL:-}" ;;
    fan:INSTALLER_URL)           printf '%s' "${FAN_INSTALLER_URL:-}" ;;
    wake:INSTALLER_URL)          printf '%s' "${WAKE_INSTALLER_URL:-}" ;;
    rim:INSTALLER_URL)           printf '%s' "${RIM_INSTALLER_URL:-}" ;;
    doze:INSTALLER_URL)          printf '%s' "${DOZE_INSTALLER_URL:-}" ;;
    watermark:INSTALLER_URL)     printf '%s' "${WATERMARK_INSTALLER_URL:-}" ;;
    redd:INSTALLER_URL)          printf '%s' "${REDD_INSTALLER_URL:-}" ;;
    rig:INSTALLER_URL)           printf '%s' "${RIG_INSTALLER_URL:-}" ;;
    reel:INSTALLER_URL)          printf '%s' "${REEL_INSTALLER_URL:-}" ;;
    slim:INSTALLER_URL)          printf '%s' "${SLIM_INSTALLER_URL:-}" ;;
    taut:INSTALLER_URL)          printf '%s' "${TAUT_INSTALLER_URL:-}" ;;
    m3f:INSTALLER_URL)           printf '%s' "${M3F_INSTALLER_URL:-}" ;;
    msh:INSTALLER_URL)           printf '%s' "${MSH_INSTALLER_URL:-}" ;;
    mech:INSTALLER_URL)          printf '%s' "${MECH_INSTALLER_URL:-}" ;;
    codd:BUN_URL)                printf '%s' "${CODD_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    create-clis:BUN_URL)         printf '%s' "${CREATE_CLIS_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    sweep:BUN_URL)               printf '%s' "${SWEEP_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    fan:BUN_URL)                 printf '%s' "${FAN_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    wake:BUN_URL)                printf '%s' "${WAKE_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    rim:BUN_URL)                 printf '%s' "${RIM_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    doze:BUN_URL)                printf '%s' "${DOZE_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    watermark:BUN_URL)           printf '%s' "${WATERMARK_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    redd:BUN_URL)                printf '%s' "${REDD_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    rig:BUN_URL)                 printf '%s' "${RIG_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    reel:BUN_URL)                printf '%s' "${REEL_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    slim:BUN_URL)                printf '%s' "${SLIM_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    taut:BUN_URL)                printf '%s' "${TAUT_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    m3f:BUN_URL)                 printf '%s' "${M3F_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    msh:BUN_URL)                 printf '%s' "${MSH_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    mech:BUN_URL)                printf '%s' "${MECH_BUN_URL:-${CLIS_BUN_URL:-}}" ;;
    codd:BUN_VERSION)            printf '%s' "${CODD_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    create-clis:BUN_VERSION)     printf '%s' "${CREATE_CLIS_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    sweep:BUN_VERSION)           printf '%s' "${SWEEP_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    fan:BUN_VERSION)             printf '%s' "${FAN_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    wake:BUN_VERSION)            printf '%s' "${WAKE_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    rim:BUN_VERSION)             printf '%s' "${RIM_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    doze:BUN_VERSION)            printf '%s' "${DOZE_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    watermark:BUN_VERSION)       printf '%s' "${WATERMARK_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    redd:BUN_VERSION)            printf '%s' "${REDD_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    rig:BUN_VERSION)             printf '%s' "${RIG_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    reel:BUN_VERSION)            printf '%s' "${REEL_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    slim:BUN_VERSION)            printf '%s' "${SLIM_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    taut:BUN_VERSION)            printf '%s' "${TAUT_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    m3f:BUN_VERSION)             printf '%s' "${M3F_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    msh:BUN_VERSION)             printf '%s' "${MSH_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    mech:BUN_VERSION)            printf '%s' "${MECH_BUN_VERSION:-${CLIS_BUN_VERSION:-}}" ;;
    codd:REGISTRY)               printf '%s' "${CODD_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    create-clis:REGISTRY)        printf '%s' "${CREATE_CLIS_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    sweep:REGISTRY)              printf '%s' "${SWEEP_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    fan:REGISTRY)                printf '%s' "${FAN_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    wake:REGISTRY)               printf '%s' "${WAKE_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    rim:REGISTRY)                printf '%s' "${RIM_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    doze:REGISTRY)               printf '%s' "${DOZE_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    watermark:REGISTRY)          printf '%s' "${WATERMARK_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    redd:REGISTRY)               printf '%s' "${REDD_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    rig:REGISTRY)                printf '%s' "${RIG_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    reel:REGISTRY)               printf '%s' "${REEL_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    slim:REGISTRY)               printf '%s' "${SLIM_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    taut:REGISTRY)               printf '%s' "${TAUT_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    m3f:REGISTRY)                printf '%s' "${M3F_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    msh:REGISTRY)                printf '%s' "${MSH_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    mech:REGISTRY)               printf '%s' "${MECH_REGISTRY:-${CLIS_REGISTRY:-${NPM_CONFIG_REGISTRY:-}}}" ;;
    codd:VERSION)                printf '%s' "${CODD_VERSION:-${CLIS_VERSION:-}}" ;;
    create-clis:VERSION)         printf '%s' "${CREATE_CLIS_VERSION:-${CLIS_VERSION:-}}" ;;
    sweep:VERSION)               printf '%s' "${SWEEP_VERSION:-${CLIS_VERSION:-}}" ;;
    fan:VERSION)                 printf '%s' "${FAN_VERSION:-${CLIS_VERSION:-}}" ;;
    wake:VERSION)                printf '%s' "${WAKE_VERSION:-${CLIS_VERSION:-}}" ;;
    rim:VERSION)                 printf '%s' "${RIM_VERSION:-${CLIS_VERSION:-}}" ;;
    doze:VERSION)                printf '%s' "${DOZE_VERSION:-${CLIS_VERSION:-}}" ;;
    watermark:VERSION)           printf '%s' "${WATERMARK_VERSION:-${CLIS_VERSION:-}}" ;;
    redd:VERSION)                printf '%s' "${REDD_VERSION:-${CLIS_VERSION:-}}" ;;
    rig:VERSION)                 printf '%s' "${RIG_VERSION:-${CLIS_VERSION:-}}" ;;
    reel:VERSION)                printf '%s' "${REEL_VERSION:-${CLIS_VERSION:-}}" ;;
    slim:VERSION)                printf '%s' "${SLIM_VERSION:-${CLIS_VERSION:-}}" ;;
    taut:VERSION)                printf '%s' "${TAUT_VERSION:-${CLIS_VERSION:-}}" ;;
    m3f:VERSION)                 printf '%s' "${M3F_VERSION:-${CLIS_VERSION:-}}" ;;
    msh:VERSION)                 printf '%s' "${MSH_VERSION:-${CLIS_VERSION:-}}" ;;
    mech:VERSION)                printf '%s' "${MECH_VERSION:-${CLIS_VERSION:-}}" ;;
    codd:INSTALL_HOME)           printf '%s' "${CODD_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    create-clis:INSTALL_HOME)    printf '%s' "${CREATE_CLIS_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    sweep:INSTALL_HOME)          printf '%s' "${SWEEP_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    fan:INSTALL_HOME)            printf '%s' "${FAN_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    wake:INSTALL_HOME)           printf '%s' "${WAKE_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    rim:INSTALL_HOME)            printf '%s' "${RIM_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    doze:INSTALL_HOME)           printf '%s' "${DOZE_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    watermark:INSTALL_HOME)      printf '%s' "${WATERMARK_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    redd:INSTALL_HOME)           printf '%s' "${REDD_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    rig:INSTALL_HOME)            printf '%s' "${RIG_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    reel:INSTALL_HOME)           printf '%s' "${REEL_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    slim:INSTALL_HOME)           printf '%s' "${SLIM_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    taut:INSTALL_HOME)           printf '%s' "${TAUT_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    m3f:INSTALL_HOME)            printf '%s' "${M3F_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    msh:INSTALL_HOME)            printf '%s' "${MSH_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    mech:INSTALL_HOME)           printf '%s' "${MECH_INSTALL_HOME:-${CLIS_INSTALL_HOME:-}}" ;;
    codd:BIN_DIR)                printf '%s' "${CODD_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    create-clis:BIN_DIR)         printf '%s' "${CREATE_CLIS_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    sweep:BIN_DIR)               printf '%s' "${SWEEP_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    fan:BIN_DIR)                 printf '%s' "${FAN_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    wake:BIN_DIR)                printf '%s' "${WAKE_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    rim:BIN_DIR)                 printf '%s' "${RIM_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    doze:BIN_DIR)                printf '%s' "${DOZE_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    watermark:BIN_DIR)           printf '%s' "${WATERMARK_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    redd:BIN_DIR)                printf '%s' "${REDD_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    rig:BIN_DIR)                 printf '%s' "${RIG_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    reel:BIN_DIR)                printf '%s' "${REEL_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    slim:BIN_DIR)                printf '%s' "${SLIM_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    taut:BIN_DIR)                printf '%s' "${TAUT_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    m3f:BIN_DIR)                 printf '%s' "${M3F_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    msh:BIN_DIR)                 printf '%s' "${MSH_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    mech:BIN_DIR)                printf '%s' "${MECH_BIN_DIR:-${CLIS_BIN_DIR:-}}" ;;
    codd:NO_MODIFY_PATH)         printf '%s' "${CODD_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    create-clis:NO_MODIFY_PATH)  printf '%s' "${CREATE_CLIS_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    sweep:NO_MODIFY_PATH)        printf '%s' "${SWEEP_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    fan:NO_MODIFY_PATH)          printf '%s' "${FAN_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    wake:NO_MODIFY_PATH)         printf '%s' "${WAKE_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    rim:NO_MODIFY_PATH)          printf '%s' "${RIM_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    doze:NO_MODIFY_PATH)         printf '%s' "${DOZE_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    watermark:NO_MODIFY_PATH)    printf '%s' "${WATERMARK_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    redd:NO_MODIFY_PATH)         printf '%s' "${REDD_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    rig:NO_MODIFY_PATH)          printf '%s' "${RIG_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    reel:NO_MODIFY_PATH)         printf '%s' "${REEL_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    slim:NO_MODIFY_PATH)         printf '%s' "${SLIM_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    taut:NO_MODIFY_PATH)         printf '%s' "${TAUT_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    m3f:NO_MODIFY_PATH)          printf '%s' "${M3F_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    msh:NO_MODIFY_PATH)          printf '%s' "${MSH_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    mech:NO_MODIFY_PATH)         printf '%s' "${MECH_NO_MODIFY_PATH:-${CLIS_NO_MODIFY_PATH:-}}" ;;
    # END:GENERATED_TOOLS_GET_TOOL_ENV
  esac
}

detect_host_os() {
  _raw_os=$(uname -s 2>/dev/null || printf 'unknown')
  case "$_raw_os" in
    Darwin) HOST_OS="darwin" ;;
    Linux) HOST_OS="linux" ;;
    MINGW*|MSYS*|CYGWIN*|Windows_NT)
      _ps1_url="https://raw.githubusercontent.com/iyowei/clis/main/install.ps1"
      _cur_installer="${EXPLICIT_INSTALLER_URL:-$(get_tool_env INSTALLER_URL)}"
      case "$_cur_installer" in
        */install.sh) _ps1_url="${_cur_installer%/install.sh}/install.ps1" ;;
      esac
      die "检测到 Windows 环境; 请改用 PowerShell 一键安装脚本:
  irm ${_ps1_url} | iex"
      ;;
    *)
      die "暂不支持当前操作系统: $_raw_os (支持 macOS / Linux / Windows PowerShell)"
      ;;
  esac

  if [ "$ONLY_OS" != "all" ] && [ "$HOST_OS" != "$ONLY_OS" ]; then
    die "$PKG_NAME ($BIN_NAME) 仅支持 macOS (需访问 AppleSMC 传感器与风扇硬件接口), 当前系统 $_raw_os 不可用。"
  fi
}

validate_http_url() {
  _flag_name="$1"
  _url_val="$2"
  _url_chk_low=$(printf '%s' "$_url_val" | tr '[:upper:]' '[:lower:]')
  case "$_url_chk_low" in
    http://*|https://*) ;;
    *) die "非法的 ${_flag_name} 地址 (仅支持 http/https): $_url_val" ;;
  esac
  case "$_url_val" in
    *[[:space:]]*|*\"*|*\'*)
      die "非法的 ${_flag_name} 地址 (禁止包含引号或空白): $_url_val"
      ;;
  esac
}

replace_file_token() {
  _tpl="$1"
  _rep="$2"
  _out=""
  while :; do
    case "$_tpl" in
      *"{file}"*)
        _out="${_out}${_tpl%%\{file\}*}${_rep}"
        _tpl="${_tpl#*\{file\}}"
        ;;
      *)
        _out="${_out}${_tpl}"
        break
        ;;
    esac
  done
  printf '%s\n' "$_out"
}

validate_inputs() {
  if [ "$UNINSTALL" -eq 1 ]; then
    if [ -n "$EXPLICIT_VERSION" ] || [ -n "$FROM_TARBALL" ] || [ -n "$TARBALL_SHA256" ] || [ -n "$EXPLICIT_BUN_URL" ] || [ -n "$EXPLICIT_REGISTRY" ]; then
      die "参数冲突: --uninstall 仅用于卸载, 不能与 --version / --from-tarball / --tarball-sha256 / --bun-url / --registry 同时使用"
    fi
    return 0
  fi

  if [ -n "$TARBALL_SHA256" ]; then
    [ -n "$FROM_TARBALL" ] || die "参数冲突: --tarball-sha256 仅可配合 --from-tarball 使用"
    TARBALL_SHA256=$(printf '%s' "$TARBALL_SHA256" | tr '[:upper:]' '[:lower:]')
    case "$TARBALL_SHA256" in
      *[!0-9a-f]*) die "非法的 --tarball-sha256 摘要 (须为 64 位十六进制 SHA-256)" ;;
    esac
    [ "${#TARBALL_SHA256}" -eq 64 ] || die "非法的 --tarball-sha256 摘要长度 (期望 64 位十六进制)"
  fi

  _env_ver=$(get_tool_env VERSION)
  if [ -n "$FROM_TARBALL" ]; then
    if [ -n "$EXPLICIT_VERSION" ]; then
      die "参数冲突: --from-tarball 与 --version 不能同时指定 (压缩包内版本已由 package.json 决定)"
    fi
    if [ -n "$_env_ver" ]; then
      warn "已指定 --from-tarball, 将以压缩包内版本为准, 忽略环境变量 ${TOOL_PREFIX}_VERSION=${_env_ver}"
    fi
    TARGET_VERSION="tarball"
  else
    TARGET_VERSION="${EXPLICIT_VERSION:-${_env_ver:-latest}}"
    case "$TARGET_VERSION" in
      ""|*[!A-Za-z0-9._+-]*)
        die "非法的版本号或 dist-tag: $TARGET_VERSION"
        ;;
    esac
  fi

  _env_installer=$(get_tool_env INSTALLER_URL)
  INSTALLER_URL="${EXPLICIT_INSTALLER_URL:-${_env_installer:-$DEFAULT_INSTALLER_URL}}"
  validate_http_url "--installer-url" "$INSTALLER_URL"
  if [ -n "$EXPLICIT_INSTALLER_URL" ] && [ "${CLIS_INVOKED_BY_WRAPPER:-0}" != "1" ]; then
    warn "当前已在主安装脚本内运行, --installer-url ($INSTALLER_URL) 仅在通过包入口脚本拉取主脚本时生效"
  fi

  _env_bun=$(get_tool_env BUN_URL)
  BUN_URL="${EXPLICIT_BUN_URL:-$_env_bun}"
  [ -n "$BUN_URL" ] && validate_http_url "--bun-url" "$BUN_URL"

  BUN_VERSION="$(get_tool_env BUN_VERSION)"

  USER_REGISTRY="${EXPLICIT_REGISTRY:-$(get_tool_env REGISTRY)}"
  RAW_REGISTRY="${USER_REGISTRY:-$DEFAULT_REGISTRY}"
  RAW_REGISTRY="${RAW_REGISTRY%/}"
  validate_http_url "--registry" "$RAW_REGISTRY"
  case "$RAW_REGISTRY" in
    *@*|*\?*|*\#*)
      die "非法的 registry 地址 (禁止包含凭据或查询串): $RAW_REGISTRY"
      ;;
  esac

  _raw_data_dir="$(get_tool_env INSTALL_HOME; printf 'x')"
  DATA_DIR="${_raw_data_dir%x}"
  _raw_bin_dir="$(get_tool_env BIN_DIR; printf 'x')"
  BIN_DIR="${_raw_bin_dir%x}"
  NO_PATH="${EXPLICIT_NO_PATH:-$(get_tool_env NO_MODIFY_PATH)}"
  [ -z "$NO_PATH" ] && NO_PATH=0

  FROM_TARBALL_IS_URL=0
  if [ -n "$FROM_TARBALL" ]; then
    _tb_low=$(printf '%s' "$FROM_TARBALL" | tr '[:upper:]' '[:lower:]')
    case "$_tb_low" in
      http://*|https://*)
        validate_http_url "--from-tarball" "$FROM_TARBALL"
        FROM_TARBALL_IS_URL=1
        case "$_tb_low" in
          http://127.0.0.1*|http://localhost*|http://\[::1\]*) ;;
          http://*)
            warn "正在通过非加密 HTTP 下载远程压缩包且无注册表完整性摘要, 请确认网络链路可信: $FROM_TARBALL"
            ;;
        esac
        ;;
      *)
        [ -f "$FROM_TARBALL" ] || die "指定的本地 tarball 不存在: $FROM_TARBALL"
        ;;
    esac
    if [ -z "$TARBALL_SHA256" ]; then
      warn "注意: 未提供 --tarball-sha256, 仅校验压缩包内自携清单 (不校验外层 tarball 来源摘要)"
    fi
  fi
}

to_abs_path() {
  case "$1" in
    /*) printf '%s\n' "$1" ;;
    *) printf '%s\n' "$PWD/$1" ;;
  esac
}

resolve_dirs() {
  [ -n "${HOME:-}" ] || die "环境变量 HOME 未设置"
  if [ "$UNINSTALL" -eq 1 ]; then
    _raw_data_dir="$(get_tool_env INSTALL_HOME; printf 'x')"
    DATA_DIR="${_raw_data_dir%x}"
    _raw_bin_dir="$(get_tool_env BIN_DIR; printf 'x')"
    BIN_DIR="${_raw_bin_dir%x}"
    NO_PATH=0
  fi
  if [ -z "$DATA_DIR" ]; then
    DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/clis"
  fi
  if [ -z "$BIN_DIR" ]; then
    BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
  fi
  if has_ctrl_char "$DATA_DIR" || has_ctrl_char "$BIN_DIR"; then
    die "安装目录或命令目录路径禁止包含控制字符或换行符"
  fi
  DATA_DIR=$(to_abs_path "$DATA_DIR")
  BIN_DIR=$(to_abs_path "$BIN_DIR")
  if has_ctrl_char "$DATA_DIR" || has_ctrl_char "$BIN_DIR"; then
    die "安装目录或命令目录路径禁止包含控制字符或换行符"
  fi
  if [ "$UNINSTALL" -eq 0 ]; then
    assert_safe_uninstall_paths
    mkdir -p "$DATA_DIR" "$BIN_DIR"
    DATA_DIR=$(cd "$DATA_DIR" && pwd -P)
    BIN_DIR=$(cd "$BIN_DIR" && pwd -P)
  fi
  case "$NO_PATH" in
    1|true|TRUE|yes|YES) NO_PATH=1 ;;
    *) NO_PATH=0 ;;
  esac
  RUNTIME_DIR="$DATA_DIR/runtime"
  APPS_DIR="$DATA_DIR/apps"
  APP_DIR="$APPS_DIR/$BIN_NAME"
  BIN_PATH="$BIN_DIR/$BIN_NAME"
}

check_downloader() {
  CURL_PROTO_OK=0
  if command -v curl >/dev/null 2>&1; then
    DL_TOOL="curl"
    if curl --proto '=http,https' --proto-redir '=http,https' --version >/dev/null 2>&1; then
      CURL_PROTO_OK=1
    fi
  elif command -v wget >/dev/null 2>&1; then
    DL_TOOL="wget"
  else
    DL_TOOL=""
  fi
}

# 将带 HTTP 状态码的下载封装为 (out_file) -> 返回状态码文件, 限制仅允许 http/https 重定向防跨协议探测
http_download_with_status() {
  _url="$1"
  _out="$2"
  _status_file="$3"
  _accept="${4:-application/octet-stream}"
  _conn_timeout="${5:-15}"
  _max_time="${6:-180}"

  [ -n "$DL_TOOL" ] || die "未找到 curl 或 wget, 无法执行网络下载"

  _url_low=$(printf '%s' "$_url" | tr '[:upper:]' '[:lower:]')
  if [ "$DL_TOOL" = "curl" ]; then
    if [ "${CURL_PROTO_OK:-0}" -eq 1 ]; then
      case "$_url_low" in
        https://*)
          _code=$(curl -sS -L --max-redirs 5 --proto '=https' --proto-redir '=https' --connect-timeout "$_conn_timeout" --max-time "$_max_time" -H "Accept: $_accept" -o "$_out" -w '%{http_code}' "$_url" 2>"${_out}.err" || true)
          ;;
        *)
          _code=$(curl -sS -L --max-redirs 5 --proto '=http,https' --proto-redir '=http,https' --connect-timeout "$_conn_timeout" --max-time "$_max_time" -H "Accept: $_accept" -o "$_out" -w '%{http_code}' "$_url" 2>"${_out}.err" || true)
          ;;
      esac
    else
      _code=$(curl -sS -L --max-redirs 5 --connect-timeout "$_conn_timeout" --max-time "$_max_time" -H "Accept: $_accept" -o "$_out" -w '%{http_code}' "$_url" 2>"${_out}.err" || true)
    fi
    printf '%s' "$_code" > "$_status_file"
    case "$_code" in
      2[0-9][0-9]) return 0 ;;
      *) return 1 ;;
    esac
  else
    _hdr_file="${_out}.hdr"
    # GNU wget --https-only 仅在递归 -r 模式过滤链接, 不阻断单 URL 30x 降级或跨协议重定向;
    # 统一禁用自动重定向 (--max-redirect=0) 逐跳核验 Location (最多 5 跳), 严禁 HTTPS 降级或跳转非 HTTP(S) 协议
    case "$_url_low" in
      https://*)
        _require_https=1
        _cur="https://${_url#????????}"
        ;;
      http://*)
        _require_https=0
        _cur="http://${_url#???????}"
        ;;
      *)
        printf '000' > "$_status_file"
        return 1
        ;;
    esac
    _hop=0
    while [ "$_hop" -lt 6 ]; do
      if wget -q --max-redirect=0 -T "$_max_time" -S --header="Accept: $_accept" -O "$_out" "$_cur" 2>"$_hdr_file"; then
        printf '200' > "$_status_file"
        return 0
      fi
      _code=$(sed -n 's/^[[:space:]]*HTTP\/[0-9.]*[[:space:]]\([0-9][0-9][0-9]\).*/\1/p' "$_hdr_file" | tail -n 1 || true)
      case "$_code" in
        301|302|303|307|308)
          _loc=$(sed -n 's/^[[:space:]]*[Ll][Oo][Cc][Aa][Tt][Ii][Oo][Nn]:[[:space:]]*\(.*\)/\1/p' "$_hdr_file" | tail -n 1 | tr -d '\r' | sed 's/[[:space:]]*$//' || true)
          [ -n "$_loc" ] || break
          case "$_cur" in
            https://*) _cur_scheme='https' ;;
            *) _cur_scheme='http' ;;
          esac
          _loc_low=$(printf '%s' "$_loc" | tr '[:upper:]' '[:lower:]')
          case "$_loc_low" in
            https://*)
              _require_https=1
              _cur="https://${_loc#????????}"
              ;;
            http://*)
              if [ "$_require_https" -eq 1 ]; then
                printf '拒绝从 HTTPS 降级重定向至非 HTTPS 地址: %s\n' "$_loc" > "${_out}.err"
                warn "拒绝从 HTTPS 降级重定向至非 HTTPS 地址: $_loc"
                printf '000' > "$_status_file"
                return 1
              fi
              _cur="http://${_loc#???????}"
              ;;
            //*)
              _host_chk="${_loc#//}"
              _host_chk="${_host_chk%%[/?#]*}"
              [ -n "$_host_chk" ] || break
              _cur="${_cur_scheme}:${_loc}"
              ;;
            /*)
              _no_qh="${_cur%%[?#]*}"
              _rest="${_no_qh#${_cur_scheme}://}"
              _host="${_rest%%/*}"
              [ -n "$_host" ] || break
              _cur="${_cur_scheme}://${_host}${_loc}"
              ;;
            \?*)
              _no_qh="${_cur%%[?#]*}"
              _cur="${_no_qh}${_loc}"
              ;;
            \#*)
              _no_h="${_cur%%#*}"
              _cur="${_no_h}${_loc}"
              ;;
            *://*)
              if [ "$_require_https" -eq 1 ]; then
                printf '拒绝从 HTTPS 降级重定向至非 HTTPS 地址: %s\n' "$_loc" > "${_out}.err"
                warn "拒绝从 HTTPS 降级重定向至非 HTTPS 地址: $_loc"
              else
                printf '拒绝重定向至非 HTTP(S) 协议地址: %s\n' "$_loc" > "${_out}.err"
                warn "拒绝重定向至非 HTTP(S) 协议地址: $_loc"
              fi
              printf '000' > "$_status_file"
              return 1
              ;;
            *)
              _first_seg="${_loc_low%%[/?#]*}"
              case "$_first_seg" in
                *:*)
                  if [ "$_require_https" -eq 1 ]; then
                    printf '拒绝从 HTTPS 降级重定向至非 HTTPS 地址: %s\n' "$_loc" > "${_out}.err"
                    warn "拒绝从 HTTPS 降级重定向至非 HTTPS 地址: $_loc"
                  else
                    printf '拒绝重定向至非 HTTP(S) 协议地址: %s\n' "$_loc" > "${_out}.err"
                    warn "拒绝重定向至非 HTTP(S) 协议地址: $_loc"
                  fi
                  printf '000' > "$_status_file"
                  return 1
                  ;;
              esac
              _no_qh="${_cur%%[?#]*}"
              _rest="${_no_qh#${_cur_scheme}://}"
              _host="${_rest%%/*}"
              [ -n "$_host" ] || break
              _origin="${_cur_scheme}://${_host}"
              case "$_rest" in
                */*)
                  _path="/${_rest#*/}"
                  _base="${_origin}${_path%/*}/"
                  ;;
                *)
                  _base="${_origin}/"
                  ;;
              esac
              _cur="${_base}${_loc}"
              ;;
          esac
          _hop=$((_hop + 1))
          ;;
        *)
          printf '%s' "${_code:-000}" > "$_status_file"
          return 1
          ;;
      esac
    done
    printf '000' > "$_status_file"
    return 1
  fi
}

find_abs_exec() {
  _name="$1"
  _old_ifs="$IFS"
  IFS=':'
  for _dir in ${PATH:-}; do
    case "$_dir" in
      /*)
        _cand="$_dir/$_name"
        if [ -f "$_cand" ] && [ -x "$_cand" ]; then
          IFS="$_old_ifs"
          printf '%s\n' "$_cand"
          return 0
        fi
        ;;
    esac
  done
  IFS="$_old_ifs"
  return 1
}

is_node_supported() {
  (unset NODE_OPTIONS; exec "$1" -e "var p=process.versions.node.split('.');var a=parseInt(p[0],10),b=parseInt(p[1],10);process.exit((a>22||(a===22&&b>=18))?0:1)") >/dev/null 2>&1
}

run_clean_bun_probe() {
  (unset BUN_OPTIONS BUN_INSPECT_PRELOAD; exec "$@")
}

detect_existing_runtime() {
  HOST_BUN=""
  HOST_NODE=""
  HOST_NPM=""
  PRIVATE_BUN=""
  ACTIVE_JS_RUNTIME=""
  ACTIVE_RUNTIME_KIND=""
  _skipped_node=""

  _old_ifs="$IFS"
  IFS=':'
  for _dir in ${PATH:-}; do
    case "$_dir" in
      /*)
        if [ -z "$HOST_BUN" ] && [ -f "$_dir/bun" ] && [ -x "$_dir/bun" ]; then
          if run_clean_bun_probe "$_dir/bun" --version >/dev/null 2>&1; then
            HOST_BUN="$_dir/bun"
          fi
        fi
        if [ -z "$HOST_NODE" ] && [ -f "$_dir/node" ] && [ -x "$_dir/node" ]; then
          if is_node_supported "$_dir/node"; then
            HOST_NODE="$_dir/node"
          elif [ -z "$_skipped_node" ]; then
            _nver=$("$_dir/node" -v 2>/dev/null || printf 'unknown')
            _skipped_node="$_dir/node ($_nver)"
          fi
        fi
        if [ -z "$HOST_NPM" ] && [ -f "$_dir/npm" ] && [ -x "$_dir/npm" ]; then
          HOST_NPM="$_dir/npm"
        fi
        ;;
    esac
  done
  IFS="$_old_ifs"

  if [ -f "$RUNTIME_DIR/bun" ] && [ -x "$RUNTIME_DIR/bun" ]; then
    if run_clean_bun_probe "$RUNTIME_DIR/bun" --version >/dev/null 2>&1; then
      PRIVATE_BUN="$RUNTIME_DIR/bun"
    fi
  fi

  if [ -n "$HOST_BUN" ]; then
    ACTIVE_JS_RUNTIME="$HOST_BUN"
    ACTIVE_RUNTIME_KIND="system-bun"
    say "✓ 检测到系统 Bun: $HOST_BUN ($(run_clean_bun_probe "$HOST_BUN" --version 2>/dev/null || true))"
  elif [ -n "$HOST_NODE" ]; then
    ACTIVE_JS_RUNTIME="$HOST_NODE"
    ACTIVE_RUNTIME_KIND="system-node"
    say "✓ 检测到系统 Node: $HOST_NODE ($("$HOST_NODE" --version 2>/dev/null || true))"
  else
    if [ -n "$_skipped_node" ]; then
      say "ℹ 检测到系统 Node 低于最低要求 (>= 22.18.0), 已跳过: $_skipped_node"
    fi
    if [ -n "$PRIVATE_BUN" ]; then
      ACTIVE_JS_RUNTIME="$PRIVATE_BUN"
      ACTIVE_RUNTIME_KIND="private-bun"
      say "✓ 检测到已安装的私有隔离 Bun: $PRIVATE_BUN ($(run_clean_bun_probe "$PRIVATE_BUN" --version 2>/dev/null || true))"
    fi
  fi

  if [ -n "$ACTIVE_JS_RUNTIME" ] && [ -n "$EXPLICIT_BUN_URL" ]; then
    warn "已检测到可用运行时 ($ACTIVE_JS_RUNTIME), 跳过私有 Bun 下载, 未使用 --bun-url ($BUN_URL)"
  fi
}

select_bun_zip_target() {
  _arch=$(uname -m 2>/dev/null || printf 'unknown')
  if [ "$HOST_OS" = "darwin" ]; then
    if [ "$_arch" = "arm64" ] || [ "$_arch" = "aarch64" ]; then
      printf 'bun-darwin-aarch64.zip'
      return 0
    fi
    if [ "$_arch" = "x86_64" ]; then
      # Apple Silicon 上以 Rosetta 跑 x86_64 shell 时仍优先 arm64 原生包
      if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || printf 0)" = "1" ]; then
        printf 'bun-darwin-aarch64.zip'
        return 0
      fi
      if sysctl -n hw.optional.avx2_0 2>/dev/null | grep -q '^1$' || \
         sysctl -n machdep.cpu.leaf7_features 2>/dev/null | grep -qiw 'AVX2'; then
        printf 'bun-darwin-x64.zip'
      else
        printf 'bun-darwin-x64-baseline.zip'
      fi
      return 0
    fi
    die "不支持的 macOS 架构: $_arch"
  fi

  # Linux glibc vs musl + AVX2 baseline 探测
  _libc=""
  if ldd --version 2>&1 | grep -qi musl || ls /lib/ld-musl-* >/dev/null 2>&1; then
    _libc="-musl"
  fi
  case "$_arch" in
    aarch64|arm64)
      printf 'bun-linux-aarch64%s.zip' "$_libc"
      ;;
    x86_64|amd64)
      if [ -r /proc/cpuinfo ] && grep -qiw 'avx2' /proc/cpuinfo; then
        printf 'bun-linux-x64%s.zip' "$_libc"
      else
        printf 'bun-linux-x64%s-baseline.zip' "$_libc"
      fi
      ;;
    *)
      die "不支持的 Linux 架构: $_arch (Bun 官方预编译仅覆盖 x64 / arm64)"
      ;;
  esac
}

compute_sha256_file() {
  _file="$1"
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$_file" | awk '{print tolower($1)}'
  elif command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$_file" | awk '{print tolower($1)}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$_file" | awk '{print tolower($NF)}'
  else
    die "系统缺少 shasum / sha256sum / openssl, 无法校验私有 Bun 下载包完整性"
  fi
}

extract_zip_file() {
  _zip="$1"
  _dest="$2"
  mkdir -p "$_dest"
  if command -v python3 >/dev/null 2>&1 && python3 -c 'import zipfile' >/dev/null 2>&1; then
    python3 -c '
import os, sys, zipfile
zpath, dest = sys.argv[1], os.path.realpath(sys.argv[2])
prefix = dest if dest.endswith(os.sep) else dest + os.sep
with zipfile.ZipFile(zpath) as zf:
    for info in zf.infolist():
        name = info.filename.replace("\\", "/")
        if name.startswith("/") or ".." in [p for p in name.split("/") if p]:
            raise RuntimeError("Unsafe zip path: " + info.filename)
        mode = (info.external_attr >> 16) & 0o170000
        if mode == 0o120000:
            raise RuntimeError("Refusing symlink in zip: " + info.filename)
        target = os.path.realpath(os.path.join(dest, name))
        if target != dest and not target.startswith(prefix):
            raise RuntimeError("Zip-Slip blocked: " + info.filename)
    zf.extractall(dest)
' "$_zip" "$_dest"
  elif command -v unzip >/dev/null 2>&1; then
    _listing=$(unzip -Z -l "$_zip" 2>/dev/null || true)
    if printf '%s\n' "$_listing" | awk '$1 ~ /^l/ { found=1; exit 0 } END { exit !found }'; then
      die "拒绝包含符号链接条目的 Bun 压缩包"
    fi
    _entries=$(unzip -Z1 "$_zip" 2>/dev/null || true)
    [ -n "$_entries" ] || die "无法预检 Bun 压缩包条目清单"
    printf '%s\n' "$_entries" | while IFS= read -r _entry; do
      [ -n "$_entry" ] || continue
      case "$_entry" in
        /*|\\*|..|../*|*/../*|*/..|*"\\.."*|*"..\\"*)
          die "拒绝不安全的 Bun 压缩包路径条目: $_entry"
          ;;
      esac
    done
    unzip -q -o "$_zip" -d "$_dest"
  elif command -v tar >/dev/null 2>&1; then
    _tar_v=$(tar -tvf "$_zip" 2>/dev/null || true)
    if printf '%s\n' "$_tar_v" | awk '$1 ~ /^[lh]/ { found=1; exit 0 } END { exit !found }'; then
      die "拒绝包含符号链接/硬链接条目的 Bun 压缩包"
    fi
    _tar_entries=$(tar -tf "$_zip" 2>/dev/null || true)
    [ -n "$_tar_entries" ] || die "无法预检 Bun 压缩包条目清单"
    printf '%s\n' "$_tar_entries" | while IFS= read -r _entry; do
      [ -n "$_entry" ] || continue
      case "$_entry" in
        /*|\\*|..|../*|*/../*|*/..|*"\\.."*|*"..\\"*)
          die "拒绝不安全的 Bun 压缩包路径条目: $_entry"
          ;;
      esac
    done
    tar -xf "$_zip" -C "$_dest"
  else
    die "系统缺少 python3 / unzip / tar, 无法安全预检并解压 $_zip"
  fi
  _found_link=$(find "$_dest" -type l 2>/dev/null | head -n 1 || true)
  if [ -n "$_found_link" ]; then
    rm -rf "$_dest"
    die "Bun 压缩包包含不安全的符号链接条目, 已拒绝安装"
  fi
}

parse_shasum_entry() {
  _file="$1"
  _target="$2"
  awk -v target="$_target" '
    $0 ~ /^[0-9a-fA-F]{64}[[:space:]]+/ {
      name = $2
      sub(/^\.\//, "", name)
      if (name == target) { print tolower($1); exit }
    }
  ' "$_file"
}

resolve_bun_pair_from_url() {
  _spec_url="$1"
  _default_zip="$2"
  case "$_spec_url" in
    *"{file}"*)
      _resolved_zip_name="$_default_zip"
      _zip_url=$(replace_file_token "$_spec_url" "$_resolved_zip_name")
      _sum_url=$(replace_file_token "$_spec_url" "SHASUMS256.txt")
      ;;
    *)
      _no_frag="${_spec_url%%#*}"
      _no_query="${_no_frag%%\?*}"
      case "$_no_query" in
        *.zip|*.ZIP)
          _zip_url="$_spec_url"
          _resolved_zip_name="${_no_query##*/}"
          _sum_url="${_no_query%/*}/SHASUMS256.txt"
          ;;
        *)
          _base="${_spec_url%/}"
          _resolved_zip_name="$_default_zip"
          _zip_url="${_base}/${_resolved_zip_name}"
          _sum_url="${_base}/SHASUMS256.txt"
          ;;
      esac
      ;;
  esac
  case "$_resolved_zip_name" in
    ""|.|..|*[!A-Za-z0-9._-]*)
      die "非法的 Bun 压缩包文件名: $_resolved_zip_name"
      ;;
  esac
}

ensure_private_bun_installed() {
  if [ -n "$PRIVATE_BUN" ] && [ -x "$PRIVATE_BUN" ]; then
    return 0
  fi
  check_downloader
  [ -n "$DL_TOOL" ] || die "未检测到系统 Bun / Node (>= 22.18.0), 且缺少 curl / wget 无法下载私有 Bun"

  _zip_name=$(select_bun_zip_target)
  _bun_tmp="$TMP_ROOT/bun-dl"
  mkdir -p "$_bun_tmp"

  say "→ 正在下载私有隔离 Bun 运行时 (${_zip_name})..."
  _expected_sha=""
  _zip_url=""
  _sum_url=""
  _sum_code="unknown"

  if [ -n "$BUN_URL" ]; then
    resolve_bun_pair_from_url "$BUN_URL" "$_zip_name"
    _zip_name="$_resolved_zip_name"
  else
    if [ -n "$BUN_VERSION" ]; then
      _base="https://github.com/oven-sh/bun/releases/download/bun-v${BUN_VERSION#v}"
    else
      _latest_tag=""
      if [ "$DL_TOOL" = "curl" ]; then
        _eff=""
        if [ "${CURL_PROTO_OK:-0}" -eq 1 ]; then
          _eff=$(curl -sS -L --max-redirs 5 --proto '=https' --proto-redir '=https' --connect-timeout 15 --max-time 30 -o /dev/null -w '%{url_effective}' "https://github.com/oven-sh/bun/releases/latest" 2>/dev/null || true)
        else
          _eff=$(curl -sS -L --max-redirs 5 --connect-timeout 15 --max-time 30 -o /dev/null -w '%{url_effective}' "https://github.com/oven-sh/bun/releases/latest" 2>/dev/null || true)
        fi
        case "$_eff" in
          https://github.com/oven-sh/bun/releases/tag/bun-v*)
            _cand_tag="${_eff#https://github.com/oven-sh/bun/releases/tag/}"
            _cand_tag="${_cand_tag%%[?#]*}"
            case "$_cand_tag" in
              ""|*[!A-Za-z0-9._-]*|*..*) ;;
              *) _latest_tag="$_cand_tag" ;;
            esac
            ;;
        esac
      fi
      if [ -n "$_latest_tag" ]; then
        _base="https://github.com/oven-sh/bun/releases/download/${_latest_tag}"
      else
        _base="https://github.com/oven-sh/bun/releases/latest/download"
      fi
    fi
    _zip_url="${_base}/${_zip_name}"
    _sum_url="${_base}/SHASUMS256.txt"
  fi

  say "→ 正在下载私有隔离 Bun 校验清单 (${_sum_url})..."
  if ! http_download_with_status "$_sum_url" "$_bun_tmp/SHASUMS256.txt" "$_bun_tmp/sum.code" "text/plain" 15 30; then
    _sum_code=$(cat "$_bun_tmp/sum.code" 2>/dev/null || printf unknown)
    if [ -z "$BUN_URL" ]; then
      warn "若无法直连 github.com，可传 --bun-url <url> 或设 ${TOOL_PREFIX}_BUN_URL 自定义完整下载地址"
    fi
    die "下载 Bun 校验清单 SHASUMS256.txt 失败 (HTTP $_sum_code): $_sum_url"
  fi

  _expected_sha=$(parse_shasum_entry "$_bun_tmp/SHASUMS256.txt" "$_zip_name")
  [ -n "$_expected_sha" ] || die "SHASUMS256.txt 中未找到 $_zip_name 的校验摘要"

  say "→ 正在下载私有隔离 Bun (${_zip_name}): $_zip_url..."
  http_download_with_status "$_zip_url" "$_bun_tmp/$_zip_name" "$_bun_tmp/zip.code" "application/octet-stream" 15 180 || \
    die "下载 $_zip_name 失败 (HTTP $(cat "$_bun_tmp/zip.code" 2>/dev/null || printf unknown)): $_zip_url"

  _actual_sha=$(compute_sha256_file "$_bun_tmp/$_zip_name")
  if [ "$_actual_sha" != "$_expected_sha" ]; then
    die "私有 Bun 下载包 SHA-256 校验失败 (期望: $_expected_sha, 实际: $_actual_sha)"
  fi

  say "✓ Bun SHA-256 校验通过, 正在解压..."
  extract_zip_file "$_bun_tmp/$_zip_name" "$_bun_tmp/unpacked"
  _found_bin=$(find "$_bun_tmp/unpacked" -type f -name bun | head -n 1 || true)
  [ -n "$_found_bin" ] || die "解压 $_zip_name 后未找到 bun 可执行文件"

  mkdir -p "$RUNTIME_DIR"
  _tmp_bun_bin=$(mktemp "$RUNTIME_DIR/bun.tmp.XXXXXX")
  cp "$_found_bin" "$_tmp_bun_bin"
  chmod 0755 "$_tmp_bun_bin"
  mv -f "$_tmp_bun_bin" "$RUNTIME_DIR/bun"

  run_clean_bun_probe "$RUNTIME_DIR/bun" --version >/dev/null 2>&1 || die "新安装的私有 Bun 无法正常启动: $RUNTIME_DIR/bun"
  PRIVATE_BUN="$RUNTIME_DIR/bun"
  ACTIVE_JS_RUNTIME="$PRIVATE_BUN"
  ACTIVE_RUNTIME_KIND="private-bun"
  say "✓ 私有隔离 Bun 已就绪 (未改动全局 PATH): $PRIVATE_BUN ($(run_clean_bun_probe "$PRIVATE_BUN" --version 2>/dev/null || true))"
}

write_clean_bunfig() {
  _dest="$1"
  cat > "$_dest" <<'EOF'
env = false
preload = []
EOF
}

run_js_runtime() {
  case "$ACTIVE_RUNTIME_KIND" in
    *-bun)
      _clean_bunfig="$TMP_ROOT/clean-bunfig.toml"
      if [ ! -f "$_clean_bunfig" ]; then
        write_clean_bunfig "$_clean_bunfig"
      fi
      (unset BUN_OPTIONS BUN_INSPECT_PRELOAD NODE_OPTIONS; exec "$ACTIVE_JS_RUNTIME" "--config=$_clean_bunfig" --no-env-file "$@")
      ;;
    *)
      (unset BUN_OPTIONS BUN_INSPECT_PRELOAD NODE_OPTIONS; exec "$ACTIVE_JS_RUNTIME" "$@")
      ;;
  esac
}

run_metadata_inspector_js() {
  _meta_file="$1"
  _mode="$2"
  run_js_runtime -e '
const fs = require("node:fs");
const data = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
const mode = process.argv[2];
if (mode === "meta") {
  const tar = data && data.dist && data.dist.tarball;
  const rawInt = data && data.dist && data.dist.integrity;
  const rawSha = data && data.dist && data.dist.shasum;
  const integrity = rawInt === undefined || rawInt === null ? "" : rawInt;
  const shasum = rawSha === undefined || rawSha === null ? "" : rawSha;
  const version = data && data.version;
  const badField = (v) => typeof v !== "string" || /[\0\r\n]/.test(v);
  if (badField(version) || badField(tar) || badField(integrity) || badField(shasum) || (!integrity.trim() && !shasum.trim())) {
    console.error("Invalid npm package metadata response");
    process.exit(2);
  }
  console.log(version.trim() + "\n" + tar.trim() + "\n" + integrity.trim() + "\n" + shasum.trim());
}
' -- "$_meta_file" "$_mode"
}

verify_and_extract_tarball_js() {
  _tgz="$1"
  _dest="$2"
  _integrity="$3"
  _shasum="$4"
  _expected_pkg="$5"
  _entry_file="$6"
  _dist_file="$7"
  _expected_sha256="${8:-}"
  _require_digest="${9:-0}"

  run_js_runtime -e '
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const zlib = require("node:zlib");

const MAX_TGZ_BYTES = 64 * 1024 * 1024;
const MAX_TAR_BYTES = 256 * 1024 * 1024;
const MAX_ENTRIES = 20000;

const [tgzPath, destDir, integrity, shasum, expectedPkg, entryFile, distFile, expectedSha256, requireDigest] = process.argv.slice(1);
const st = fs.statSync(tgzPath);
if (st.size > MAX_TGZ_BYTES) {
  console.error("压缩包体积超出 64 MiB 安全上限 (" + st.size + " bytes)");
  process.exit(3);
}
const bytes = fs.readFileSync(tgzPath);

if (expectedSha256) {
  if (!/^[0-9a-fA-F]{64}$/.test(expectedSha256)) {
    console.error("Tarball sha256 校验失败");
    process.exit(3);
  }
  const exp = Buffer.from(expectedSha256, "hex");
  const act = crypto.createHash("sha256").update(bytes).digest();
  if (exp.length !== act.length || !crypto.timingSafeEqual(exp, act)) {
    console.error("Tarball sha256 校验失败");
    process.exit(3);
  }
}

if (requireDigest === "1" && !integrity && !shasum) {
  console.error("缺少可验证的完整性摘要, 已拒绝解包");
  process.exit(3);
}

if (integrity || shasum) {
  let verified = false;
  let supportedIntegrityCount = 0;
  let lastIntegrityAlgo = "";
  if (integrity) {
    for (const token of integrity.split(/\s+/).filter(Boolean)) {
      const idx = token.indexOf("-");
      if (idx <= 0) continue;
      const algo = token.slice(0, idx).toLowerCase();
      if (algo !== "sha512" && algo !== "sha256") continue;
      supportedIntegrityCount += 1;
      lastIntegrityAlgo = algo;
      const rawDigest = token.slice(idx + 1);
      if (!/^[A-Za-z0-9+/]+={0,2}$/.test(rawDigest)) continue;
      const exp = Buffer.from(rawDigest, "base64");
      const act = crypto.createHash(algo).update(bytes).digest();
      if (exp.length > 0 && exp.length === act.length && crypto.timingSafeEqual(exp, act)) {
        verified = true;
        break;
      }
    }
    if (!verified && supportedIntegrityCount > 0) {
      console.error("Tarball " + lastIntegrityAlgo + " 完整性校验失败");
      process.exit(3);
    }
  }
  if (!verified && shasum) {
    if (!/^[0-9a-fA-F]{40}$/.test(shasum)) {
      console.error("Tarball shasum 校验失败");
      process.exit(3);
    }
    const exp = Buffer.from(shasum, "hex");
    const act = crypto.createHash("sha1").update(bytes).digest();
    if (exp.length === act.length && crypto.timingSafeEqual(exp, act)) {
      verified = true;
    } else {
      console.error("Tarball shasum 校验失败");
      process.exit(3);
    }
  }
  if (!verified) {
    console.error("缺少可验证的完整性摘要, 已拒绝解包");
    process.exit(3);
  }
}

const tar = zlib.gunzipSync(bytes, { maxOutputLength: MAX_TAR_BYTES });
const readStr = (b, s, l) => {
  let e = s;
  const m = Math.min(b.length, s + l);
  while (e < m && b[e] !== 0) e += 1;
  return Buffer.from(b.subarray(s, e)).toString("utf8");
};
const readNum = (b, s, l) => {
  const first = b[s] || 0;
  if (first >= 128) {
    let v = first - 128;
    for (let i = 1; i < l; i += 1) v = v * 256 + (b[s + i] || 0);
    return v;
  }
  const raw = readStr(b, s, l).trim();
  if (!raw) return 0;
  const p = Number.parseInt(raw, 8);
  if (!Number.isFinite(p) || p < 0) throw new Error("Invalid octal: " + raw);
  return p;
};
const checksumOk = (h) => {
  const exp = readNum(h, 148, 8);
  let sum = 0;
  for (let i = 0; i < 512; i += 1) sum += (i >= 148 && i < 156) ? 0x20 : (h[i] || 0);
  return sum === exp;
};
const parsePax = (d) => {
  const out = {};
  let c = 0;
  while (c < d.length) {
    let sp = c;
    while (sp < d.length && d[sp] !== 0x20) sp += 1;
    if (sp <= c || sp >= d.length) break;
    const len = Number.parseInt(Buffer.from(d.subarray(c, sp)).toString("ascii"), 10);
    if (!Number.isFinite(len) || len <= sp - c + 1) break;
    const end = Math.min(d.length, c + len);
    const rec = Buffer.from(d.subarray(sp + 1, end)).toString("utf8");
    const eq = rec.indexOf("=");
    if (eq > 0) out[rec.slice(0, eq)] = rec.slice(eq + 1).replace(/\n$/, "");
    c += len;
  }
  return out;
};
const cleanRel = (raw) => {
  if (raw.includes("\0")) throw new Error("NUL byte in tar path");
  const norm = raw.replaceAll("\\", "/").replace(/^\.\//, "");
  if (norm.startsWith("/") || /^[a-zA-Z]:/.test(norm)) throw new Error("Unsafe absolute path: " + raw);
  const segs = norm.split("/").filter((x) => x !== "" && x !== ".");
  if (segs.includes("..")) throw new Error("Unsafe traversal path: " + raw);
  if (segs.length <= 1) return null;
  return segs.slice(1).join("/") || null;
};

fs.mkdirSync(destDir, { recursive: true });
const absRoot = path.resolve(destDir);
const rootPrefix = absRoot.endsWith(path.sep) ? absRoot : absRoot + path.sep;
let off = 0, pax = null, longName = null, entryCount = 0, totalWritten = 0;
while (off + 512 <= tar.length) {
  const hdr = tar.subarray(off, off + 512);
  let zero = true;
  for (let i = 0; i < 512; i += 1) { if (hdr[i] !== 0) { zero = false; break; } }
  if (zero) break;
  if (!checksumOk(hdr)) throw new Error("Corrupt tar header at " + off);
  const tb = hdr[156] || 0;
  const tf = tb === 0 ? "0" : String.fromCharCode(tb);
  const mode = readNum(hdr, 100, 8);
  let size = readNum(hdr, 124, 12);
  const base = readStr(hdr, 0, 100);
  const prefix = readStr(hdr, 345, 155);
  let name = prefix ? prefix + "/" + base : base;
  const isMeta = tf === "x" || tf === "g" || tf === "L" || tf === "K";
  if (!isMeta && pax && typeof pax.size === "string") {
    const ps = Number.parseInt(pax.size, 10);
    if (Number.isFinite(ps) && ps >= 0) size = ps;
  }
  off += 512;
  if (off + size > tar.length) throw new Error("Truncated tar payload");
  const data = tar.subarray(off, off + size);
  off += Math.ceil(size / 512) * 512;
  if (tf === "x") { pax = parsePax(data); continue; }
  if (tf === "g" || tf === "K") continue;
  if (tf === "L") { longName = Buffer.from(data).toString("utf8").replace(/\0+$/, ""); continue; }
  if (pax) { if (pax.path) name = pax.path; pax = null; }
  if (longName !== null) { name = longName; longName = null; }
  if (name === "pax_global_header") continue;
  if (tf !== "0" && tf !== "5") throw new Error("Unsafe tar entry type: " + tf + " (" + name + ")");
  const rel = cleanRel(name);
  if (!rel) continue;
  entryCount += 1;
  if (entryCount > MAX_ENTRIES) throw new Error("Archive entry count exceeds safety limit");
  const target = path.resolve(absRoot, rel);
  if (!target.startsWith(rootPrefix)) throw new Error("Zip-Slip blocked: " + rel);
  if (tf === "5") {
    fs.mkdirSync(target, { recursive: true });
    continue;
  }
  totalWritten += data.byteLength;
  if (totalWritten > MAX_TAR_BYTES) throw new Error("Archive extracted size exceeds safety limit");
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.writeFileSync(target, data);
  const perm = mode % 512;
  const hasX = (Math.floor(perm / 64) % 2 === 1) || (Math.floor(perm / 8) % 2 === 1) || (perm % 2 === 1);
  fs.chmodSync(target, hasX ? 0o755 : 0o644);
}

const pkgPath = path.join(absRoot, "package.json");
if (!fs.existsSync(pkgPath)) throw new Error("压缩包缺少 package.json");
const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
if (pkg.name !== expectedPkg) {
  throw new Error("包名不匹配: 期望 " + expectedPkg + ", 实际为 " + String(pkg.name));
}
const distTarget = path.join(absRoot, "dist", distFile);
if (
  !fs.existsSync(path.join(absRoot, "bin", entryFile)) ||
  !fs.existsSync(path.join(absRoot, "bin", "bunfig.toml")) ||
  !fs.existsSync(distTarget)
) {
  throw new Error("压缩包结构不完整 (缺少 bin/" + entryFile + ", bin/bunfig.toml 或 dist/" + distFile + ")");
}
const manifestPath = path.join(absRoot, "dist", "manifest.json");
if (!fs.existsSync(manifestPath)) {
  throw new Error("压缩包缺少必需产物清单 dist/manifest.json");
}
const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
if (!manifest || manifest.schemaVersion !== 1 || typeof manifest.cliSha256 !== "string") {
  throw new Error("产物清单 dist/manifest.json 格式无效");
}
const actualCliSha = crypto.createHash("sha256").update(fs.readFileSync(distTarget)).digest("hex");
if (actualCliSha !== manifest.cliSha256) {
  throw new Error("产物 dist/" + distFile + " SHA-256 与 dist/manifest.json 不符");
}
for (const cfgFile of [
  "bunfig.toml",
  ".bunfig.toml",
  ".npmrc",
  ".env",
  "node_modules",
  "bun.lock",
  "bun.lockb",
  "package-lock.json",
  "npm-shrinkwrap.json",
  "yarn.lock",
  "pnpm-lock.yaml",
]) {
  const cfgPath = path.join(absRoot, cfgFile);
  if (fs.existsSync(cfgPath)) fs.rmSync(cfgPath, { recursive: true, force: true });
}
const SAFE_PKG_NAME_RE = /^(?:@[a-z0-9~_][a-z0-9._~-]*\/)?[a-z0-9~_][a-z0-9._~-]*$/i;
const SAFE_SEMVER_OR_TAG_RE = /^[a-zA-Z0-9._*xX^~<>=|+\-\s]+$/;
const LOCAL_ARCHIVE_SPEC_RE = /\.(?:tgz|tar\.gz|tar)$/i;
const isSafeVersionOrTag = (v) => {
  if (!v || v.startsWith(".") || v.startsWith("-")) return false;
  if (LOCAL_ARCHIVE_SPEC_RE.test(v)) return false;
  if (v.startsWith("~") && !/^~(?:\s*[vV]?\d|=)/.test(v)) return false;
  if (/[/:\\]/.test(v)) return false;
  if (v.split(/\s+/).some((tok) => tok.startsWith(".") || LOCAL_ARCHIVE_SPEC_RE.test(tok))) return false;
  return SAFE_SEMVER_OR_TAG_RE.test(v);
};
const isSafeRegistrySpec = (rawSpec) => {
  if (typeof rawSpec !== "string") return false;
  const spec = rawSpec.trim();
  if (!spec || spec.length > 256 || /[\x00-\x1f\x7f]/.test(spec)) return false;
  if (spec.startsWith("npm:")) {
    const rest = spec.slice(4);
    const atIdx = rest.startsWith("@") ? rest.indexOf("@", 1) : rest.indexOf("@");
    const aliasPkg = atIdx === -1 ? rest : rest.slice(0, atIdx);
    const aliasVer = atIdx === -1 ? "" : rest.slice(atIdx + 1).trim();
    if (!SAFE_PKG_NAME_RE.test(aliasPkg)) return false;
    if (aliasPkg.split("/").some((s) => s === "." || s === "..")) return false;
    if (atIdx !== -1 && !isSafeVersionOrTag(aliasVer)) return false;
    return true;
  }
  return isSafeVersionOrTag(spec);
};
if (pkg.dependencies !== undefined && pkg.dependencies !== null) {
  if (typeof pkg.dependencies !== "object" || Array.isArray(pkg.dependencies)) {
    throw new Error("package.json 中 dependencies 字段格式无效");
  }
  for (const [depName, depSpec] of Object.entries(pkg.dependencies)) {
    if (!SAFE_PKG_NAME_RE.test(depName) || depName.split("/").some((s) => s === "." || s === "..")) {
      throw new Error("拒绝非法的依赖包名: " + String(depName));
    }
    if (!isSafeRegistrySpec(depSpec)) {
      throw new Error("拒绝非注册表协议或非法依赖说明符: " + depName + "@" + String(depSpec));
    }
  }
}
const hasDeps = pkg.dependencies && typeof pkg.dependencies === "object" && Object.keys(pkg.dependencies).length > 0;
const strippedFields = [
  "devDependencies",
  "scripts",
  "overrides",
  "resolutions",
  "patchedDependencies",
  "workspaces",
  "optionalDependencies",
  "peerDependencies",
  "peerDependenciesMeta",
  "trustedDependencies",
  "catalog",
  "catalogs",
  "bundledDependencies",
  "bundleDependencies",
];
if (strippedFields.some((f) => f in pkg)) {
  const prodPkg = { ...pkg };
  for (const f of strippedFields) delete prodPkg[f];
  fs.writeFileSync(pkgPath, JSON.stringify(prodPkg, null, 2) + "\n", "utf8");
}
console.log((pkg.version || "0.0.0") + "\n" + (hasDeps ? "1" : "0"));
' -- "$_tgz" "$_dest" "$_integrity" "$_shasum" "$_expected_pkg" "$_entry_file" "$_dist_file" "$_expected_sha256" "$_require_digest"
}

write_marker_file() {
  _marker_file="$1"
  _ver="$2"
  run_js_runtime -e '
const fs = require("node:fs");
const [out, tool, packageName, dataDir, appDir, runtimeDir, binPath, version] = process.argv.slice(1);
const marker = {
  schemaVersion: 1,
  method: "script",
  tool,
  packageName,
  dataDir,
  appDir,
  runtimeDir,
  binPath,
  version,
  updatedAt: new Date().toISOString(),
};
fs.writeFileSync(out, JSON.stringify(marker, null, 2) + "\n", "utf8");
' -- "$_marker_file" "$TOOL_KEY" "$PKG_NAME" "$DATA_DIR" "$APP_DIR" "$RUNTIME_DIR" "$BIN_PATH" "$_ver"
}

sh_single_quote() {
  printf '%s' "$1" | sed "s/'/'\\\\''/g"
}

write_posix_shim() {
  mkdir -p "$BIN_DIR"
  _q_app=$(sh_single_quote "$APP_DIR")
  _q_runtime=$(sh_single_quote "$RUNTIME_DIR")
  _q_entry=$(sh_single_quote "$ENTRY_FILE")
  _q_bin=$(sh_single_quote "$BIN_NAME")
  _q_pinned=$(sh_single_quote "$ACTIVE_JS_RUNTIME")
  _q_pinned_kind=$(sh_single_quote "$ACTIVE_RUNTIME_KIND")
  _shim_tmp=$(mktemp "$BIN_DIR/.${BIN_NAME}.shim.XXXXXX")

  cat > "$_shim_tmp" <<EOF
#!/bin/sh
set -eu

APP_DIR='${_q_app}'
RUNTIME_DIR='${_q_runtime}'
ENTRY="\$APP_DIR/bin/${_q_entry}"
BUNFIG="\$APP_DIR/bin/bunfig.toml"
PRIVATE_BUN="\$RUNTIME_DIR/bun"
BIN_NAME='${_q_bin}'
PINNED_RUNTIME='${_q_pinned}'
PINNED_KIND='${_q_pinned_kind}'

find_abs_bin() {
  _name="\$1"
  _old_ifs="\$IFS"
  IFS=':'
  for _dir in \${PATH:-}; do
    case "\$_dir" in
      /*)
        _cand="\$_dir/\$_name"
        if [ -f "\$_cand" ] && [ -x "\$_cand" ]; then
          IFS="\$_old_ifs"
          printf '%s\n' "\$_cand"
          return 0
        fi
        ;;
    esac
  done
  IFS="\$_old_ifs"
  return 1
}

if [ ! -f "\$ENTRY" ]; then
  printf '%s\n' "\$BIN_NAME: 找不到 CLI 入口 (\$ENTRY), 请重新运行安装脚本。" >&2
  exit 1
fi

if [ ! -f "\$BUNFIG" ]; then
  printf '%s\n' "\$BIN_NAME: 缺少隔离配置 (\$BUNFIG), 为防外部 bunfig.toml 劫持已拒绝执行。" >&2
  exit 1
fi

export CLIS_ENTRY_ARGV1="\$0"

# 快速路径: 安装期已钉死可用运行时绝对路径, 零子进程探测直接 exec; 若后续被卸载则透明回退动态探测
if [ -n "\$PINNED_RUNTIME" ] && [ -f "\$PINNED_RUNTIME" ] && [ -x "\$PINNED_RUNTIME" ]; then
  if [ "\$PINNED_KIND" = "system-node" ]; then
    exec "\$PINNED_RUNTIME" "\$ENTRY" "\$@"
  fi
  unset BUN_OPTIONS BUN_INSPECT_PRELOAD
  export CLIS_BUN_ISOLATED=1
  if [ "\${1:-}" = "--" ]; then
    set -- -- "\$@"
  fi
  exec "\$PINNED_RUNTIME" "--config=\$BUNFIG" --no-env-file "\$ENTRY" "\$@"
fi

if _sys_bun=\$(find_abs_bin bun); then
  if (unset BUN_OPTIONS BUN_INSPECT_PRELOAD; exec "\$_sys_bun" --version) >/dev/null 2>&1; then
    unset BUN_OPTIONS BUN_INSPECT_PRELOAD
    export CLIS_BUN_ISOLATED=1
    if [ "\${1:-}" = "--" ]; then
      set -- -- "\$@"
    fi
    exec "\$_sys_bun" "--config=\$BUNFIG" --no-env-file "\$ENTRY" "\$@"
  fi
fi

if _sys_node=\$(find_abs_bin node); then
  if (unset NODE_OPTIONS; exec "\$_sys_node" -e "var p=process.versions.node.split('.');var a=parseInt(p[0],10),b=parseInt(p[1],10);process.exit((a>22||(a===22&&b>=18))?0:1)") >/dev/null 2>&1; then
    exec "\$_sys_node" "\$ENTRY" "\$@"
  fi
fi

if [ -f "\$PRIVATE_BUN" ] && [ -x "\$PRIVATE_BUN" ] && (unset BUN_OPTIONS BUN_INSPECT_PRELOAD; exec "\$PRIVATE_BUN" --version) >/dev/null 2>&1; then
  unset BUN_OPTIONS BUN_INSPECT_PRELOAD
  export CLIS_BUN_ISOLATED=1
  if [ "\${1:-}" = "--" ]; then
    set -- -- "\$@"
  fi
  exec "\$PRIVATE_BUN" "--config=\$BUNFIG" --no-env-file "\$ENTRY" "\$@"
fi

printf '%s\n' "\$BIN_NAME: 未找到可用的 bun 或 node (>= 22.18.0), 隔离 Bun (\$PRIVATE_BUN) 亦不可用; 请重新运行安装脚本修复。" >&2
exit 1
EOF

  chmod 0755 "$_shim_tmp"
  mv -f "$_shim_tmp" "$BIN_PATH"
}

assert_no_symlink_ancestors() {
  _target=$(printf '%s' "$1" | sed 's://*:/:g; s:/*$::')
  [ -z "$_target" ] && _target="/"
  _is_darwin=0
  [ "$(uname -s 2>/dev/null || true)" = "Darwin" ] && _is_darwin=1
  _cur=""
  _rest="${_target#/}"
  _old_ifs="$IFS"
  _had_noglob=0
  case "$-" in *f*) _had_noglob=1 ;; esac
  set -f
  IFS='/'
  for _seg in $_rest; do
    [ -z "$_seg" ] && continue
    _cur="$_cur/$_seg"
    if [ "$_cur" != "$_target" ] && [ "$_is_darwin" -eq 1 ]; then
      case "$_cur" in
        /var|/tmp|/etc) continue ;;
      esac
    fi
    if [ -L "$_cur" ]; then
      IFS="$_old_ifs"
      [ "$_had_noglob" -eq 0 ] && set +f
      die "拒绝经由符号链接执行卸载清理: $_cur"
    fi
  done
  IFS="$_old_ifs"
  [ "$_had_noglob" -eq 0 ] && set +f
}

assert_safe_uninstall_paths() {
  for _chk in "$DATA_DIR" "$BIN_DIR"; do
    case "$_chk" in
      /*) ;;
      *) die "卸载目标必须为绝对路径: $_chk" ;;
    esac
    case "$_chk" in
      *\\*) die "卸载目标禁止包含反斜杠: $_chk" ;;
    esac
    case "/$_chk/" in
      */./*|*/../*) die "卸载目标禁止包含 . 或 .. 路径段: $_chk" ;;
    esac
  done
  _norm_data=$(printf '%s' "$DATA_DIR" | sed 's://*:/:g; s:/*$::')
  [ -z "$_norm_data" ] && _norm_data="/"
  _norm_bin=$(printf '%s' "$BIN_DIR" | sed 's://*:/:g; s:/*$::')
  [ -z "$_norm_bin" ] && _norm_bin="/"
  _raw_home="${HOME:-}"
  if [ -n "$_raw_home" ]; then
    if has_ctrl_char "$_raw_home"; then
      die "拒绝在含控制字符的 HOME 环境下执行卸载清理"
    fi
    case "$_raw_home" in
      " "*|*" ")
        die "拒绝在含首尾空白的 HOME 环境下执行卸载清理: $HOME"
        ;;
      *\\*)
        die "拒绝在含反斜杠的 HOME 环境下执行卸载清理: $HOME"
        ;;
      *//*)
        die "拒绝在含连续斜杠的非规范 HOME 环境下执行卸载清理: $HOME"
        ;;
    esac
  fi
  _norm_home=$(printf '%s' "$_raw_home" | sed 's://*:/:g; s:/*$::')
  if [ -n "$_raw_home" ] && [ -z "$_norm_home" ]; then
    _norm_home="/"
  fi
  if [ -n "$_norm_home" ]; then
    case "$_norm_home" in
      /*) ;;
      *) die "拒绝在非绝对路径 HOME 环境下执行卸载清理: $HOME" ;;
    esac
    case "/$_norm_home/" in
      */./*|*/../*)
        die "拒绝在含 . 或 .. 路径段的非规范 HOME 环境下执行卸载清理: $HOME"
        ;;
    esac
  fi
  _low_data=$(printf '%s' "$_norm_data" | tr '[:upper:]' '[:lower:]')
  _low_bin=$(printf '%s' "$_norm_bin" | tr '[:upper:]' '[:lower:]')
  _low_home=$(printf '%s' "$_norm_home" | tr '[:upper:]' '[:lower:]')
  case "$_low_data" in
    /|/usr|/bin|/sbin|/etc|/var|/opt|/tmp|/private|/private/etc|/private/tmp|/private/var|/system|/system/*|/library|/applications|/users|/home|/root)
      die "拒绝在系统保留目录执行卸载清理: $DATA_DIR"
      ;;
    /users/*|/home/*)
      _sub="${_low_data#/users/}"
      _sub="${_sub#/home/}"
      case "$_sub" in
        */*) ;;
        *) die "拒绝以用户家目录本体作为卸载清理目录: $DATA_DIR" ;;
      esac
      ;;
  esac
  if [ -n "$_low_home" ]; then
    if [ "$_low_data" = "$_low_home" ]; then
      die "拒绝以用户家目录本体作为卸载清理目录: $DATA_DIR"
    fi
    case "$_low_home" in
      "$_low_data"/*)
        die "拒绝以用户家目录祖先目录作为卸载清理目录: $DATA_DIR"
        ;;
    esac
    _resolve_real_best() {
      _p="$1"
      _tail=""
      _hops=0
      while [ -n "$_p" ] && [ "$_p" != "/" ]; do
        if [ -L "$_p" ]; then
          _hops=$((_hops + 1))
          if [ "$_hops" -gt 40 ]; then
            return 1
          fi
          _link_target=$(readlink "$_p" 2>/dev/null || true)
          if [ -z "$_link_target" ]; then
            return 1
          fi
          _pdir="${_p%/*}"
          [ -z "$_pdir" ] && _pdir="/"
          case "$_link_target" in
            /*) _joined="$_link_target" ;;
            *)
              if [ -d "$_pdir" ]; then
                _pdir=$(CDPATH= cd -- "$_pdir" 2>/dev/null && pwd -P || printf '%s' "$_pdir")
              fi
              _joined="${_pdir%/}/$_link_target"
              ;;
          esac
          _p=$(printf '%s%s' "$_joined" "$_tail" | sed 's://*:/:g; s:/*$::')
          [ -z "$_p" ] && _p="/"
          _tail=""
          continue
        fi
        if [ -d "$_p" ]; then
          _rp=$(CDPATH= cd -- "$_p" 2>/dev/null && pwd -P || true)
          if [ -n "$_rp" ]; then
            printf '%s%s\n' "${_rp%/}" "$_tail"
            return 0
          fi
        fi
        _seg="${_p##*/}"
        _tail="/${_seg}${_tail}"
        _next="${_p%/*}"
        [ "$_next" = "$_p" ] && break
        _p="${_next:-/}"
      done
      printf '%s\n' "${_p%/}${_tail}"
    }
    _real_data=$(_resolve_real_best "$_norm_data" | tr '[:upper:]' '[:lower:]' || true)
    _real_home=$(_resolve_real_best "$_norm_home" | tr '[:upper:]' '[:lower:]' || true)
    if [ -z "$_real_home" ]; then
      die "拒绝在无法解析真实路径的 HOME 符号链接环境下执行卸载清理: $HOME"
    fi
    case "/$_real_home/" in
      */./*|*/../*)
        die "拒绝在含未折叠相对段的 HOME 符号链接环境下执行卸载清理: $HOME"
        ;;
    esac
    if [ -n "$_real_data" ]; then
      if [ "$_real_data" = "$_real_home" ]; then
        die "拒绝以用户家目录本体作为卸载清理目录: $DATA_DIR"
      fi
      case "$_real_home" in
        "$_real_data"/*)
          die "拒绝以用户家目录祖先目录作为卸载清理目录: $DATA_DIR"
          ;;
      esac
    fi
  fi
  case "$_low_bin" in
    /|/bin|/sbin|/usr|/usr/bin|/usr/sbin|/etc|/var|/private|/private/etc|/private/var|/system|/library|/applications|/system/*)
      die "拒绝在系统保留目录执行命令入口清理: $BIN_DIR"
      ;;
  esac
  for _anc in "$_norm_data" "$_norm_data/apps" "$_norm_data/apps/$BIN_NAME" "$_norm_data/runtime" "$_norm_bin" "$_norm_bin/$BIN_NAME"; do
    assert_no_symlink_ancestors "$_anc"
  done
}

perform_uninstall() {
  assert_safe_uninstall_paths
  # 优先委托已安装 CLI 自带的 `<cli> uninstall --yes`, 确保同步清理守护进程 (如 fan LaunchDaemon) 与 ~/.config/<tool>
  if [ "$TOOL_RUNTIME" != "native-binary" ] && [ -x "$BIN_PATH" ] && [ -f "$APP_DIR/.clis-install.json" ]; then
    _delegated_ok=0
    if [ "$IS_EN" -eq 1 ]; then
      (unset BUN_OPTIONS BUN_INSPECT_PRELOAD NODE_OPTIONS; CLIS_ENTRY_ARGV1="" exec "$BIN_PATH" uninstall --yes --lang en) && _delegated_ok=1
    else
      (unset BUN_OPTIONS BUN_INSPECT_PRELOAD NODE_OPTIONS; CLIS_ENTRY_ARGV1="" exec "$BIN_PATH" uninstall --yes --lang zh) && _delegated_ok=1
    fi
    if [ "$_delegated_ok" -eq 1 ] && [ ! -e "$APP_DIR" ] && [ ! -e "$BIN_PATH" ] && [ ! -L "$BIN_PATH" ]; then
      return 0
    fi
    if [ "$IS_EN" -eq 1 ]; then
      warn "Delegated '$BIN_NAME uninstall --yes' did not remove all install files; falling back to direct file cleanup (user configs or background daemons may require manual cleanup)."
    else
      warn "委托执行 $BIN_NAME uninstall --yes 未完成清理, 回退为直接清理安装文件 (用户配置或后台守护可能需要手动清理)。"
    fi
  fi

  _removed=0
  _app_failed=0
  if [ -L "$APP_DIR" ]; then
    if [ "$IS_EN" -eq 1 ]; then
      die "Refusing to recursively remove symlink app directory: $APP_DIR"
    else
      die "拒绝递归删除符号链接应用目录: $APP_DIR"
    fi
  fi
  if [ -d "$APP_DIR" ]; then
    if rm -rf "$APP_DIR"; then
      if [ "$IS_EN" -eq 1 ]; then
        say "✓ Removed app directory: $APP_DIR"
      else
        say "✓ 已删除应用目录: $APP_DIR"
      fi
      _removed=1
    else
      _app_failed=1
      if [ "$IS_EN" -eq 1 ]; then
        warn "Failed to remove app directory (keeping command shim for retry): $APP_DIR"
      else
        warn "删除应用目录失败 (保留命令入口便于重试): $APP_DIR"
      fi
    fi
  fi
  if [ "$_app_failed" -eq 0 ] && { [ -e "$BIN_PATH" ] || [ -L "$BIN_PATH" ]; }; then
    rm -f "$BIN_PATH"
    if [ "$IS_EN" -eq 1 ]; then
      say "✓ Removed command shim: $BIN_PATH"
    else
      say "✓ 已删除命令入口: $BIN_PATH"
    fi
    _removed=1
  fi

  # 仅当核心应用目录已删净且隔离区无其余嵌套或旧平铺 CLI 工具时才回收共享私有 Bun 运行时
  if [ "$_app_failed" -eq 0 ] && [ "$_removed" -eq 1 ]; then
    _can_clean_rt=0
    if [ -d "$APPS_DIR" ] && [ ! -L "$APPS_DIR" ]; then
      _find_out=""
      if _find_out=$(find "$APPS_DIR" -mindepth 1 -maxdepth 1 ! -name '.*' 2>/dev/null); then
        if [ -z "$_find_out" ] && rmdir "$APPS_DIR" 2>/dev/null; then
          _can_clean_rt=1
        fi
      fi
    elif [ ! -e "$APPS_DIR" ] && [ ! -L "$APPS_DIR" ]; then
      _can_clean_rt=1
    fi
    if [ "$_can_clean_rt" -eq 1 ]; then
      _flat_out=""
      if _flat_out=$(find "$DATA_DIR" -mindepth 1 -maxdepth 1 ! -name '.*' ! -name 'apps' ! -name 'runtime' ! -name 'bin' 2>/dev/null); then
        if [ -z "$_flat_out" ]; then
          if [ -d "$RUNTIME_DIR" ] && [ ! -L "$RUNTIME_DIR" ]; then
            rm -rf "$RUNTIME_DIR"
            if [ "$IS_EN" -eq 1 ]; then
              say "✓ Reclaimed unused private isolated Bun runtime: $RUNTIME_DIR"
            else
              say "✓ 已回收不再使用的私有隔离 Bun 运行时: $RUNTIME_DIR"
            fi
          fi
          rmdir "$DATA_DIR" 2>/dev/null || true
        fi
      fi
    fi
  fi

  if [ "$_app_failed" -ne 0 ]; then
    if [ "$IS_EN" -eq 1 ]; then
      die "Uninstall failed: $APP_DIR"
    else
      die "卸载未能完成: $APP_DIR"
    fi
  fi

  if [ "$_removed" -eq 0 ]; then
    if [ "$IS_EN" -eq 1 ]; then
      say "$BIN_NAME is not installed via the installer script at $APP_DIR / $BIN_PATH"
    else
      say "$BIN_NAME 尚未通过一键脚本安装在 $APP_DIR / $BIN_PATH"
    fi
  else
    if [ "$IS_EN" -eq 1 ]; then
      say "Done: $PKG_NAME ($BIN_NAME) has been uninstalled."
    else
      say "完成: $PKG_NAME ($BIN_NAME) 已卸载。"
    fi
  fi
}

check_path_guidance() {
  [ "$NO_PATH" -eq 1 ] && return 0
  _in_path=0
  _old_ifs="$IFS"
  IFS=':'
  for _d in ${PATH:-}; do
    [ "${_d%/}" = "${BIN_DIR%/}" ] && _in_path=1 && break
  done
  IFS="$_old_ifs"

  if [ "$_in_path" -eq 0 ]; then
    _q_bin_dir=$(sh_single_quote "$BIN_DIR")
    _inner_path="'${_q_bin_dir}'"
    _outer_path=$(sh_single_quote "$_inner_path")
    say ""
    say "注意: $BIN_DIR 尚未加入 PATH。请将以下行添加到你的 shell 配置文件:"
    case "${SHELL:-}" in
      */fish)
        _fish_bin_dir=$(printf '%s' "$BIN_DIR" | sed "s/\\\\/\\\\\\\\/g; s/'/\\\\'/g")
        say "  fish_add_path '${_fish_bin_dir}'"
        ;;
      */zsh)
        say "  printf '\\nexport PATH=%s:\$PATH\\n' '${_outer_path}' >> ~/.zshrc && . ~/.zshrc"
        ;;
      *)
        say "  printf '\\nexport PATH=%s:\$PATH\\n' '${_outer_path}' >> ~/.bashrc && . ~/.bashrc"
        ;;
    esac
  fi
}

run_clean_dep_install() {
  _cwd="$1"
  _bin="$2"
  _env_mode="$3"
  _p1="$4"
  _p2="$5"
  shift 5
  run_js_runtime -e '
const cp = require("node:child_process");
const [cwd, bin, envMode, p1, p2, ...args] = process.argv.slice(1);
const dropRe = /^(?:npm_config_|bun_config_|npm_lifecycle_|npm_package_json$|npm_execpath$|init_cwd$|bun_options$|bun_inspect_preload$|node_options$|node_tls_reject_unauthorized$)/i;
const env = {};
for (const [k, v] of Object.entries(process.env)) {
  if (v === undefined || dropRe.test(k)) continue;
  env[k] = v;
}
if (envMode === "bun") {
  env.HOME = p1;
  env.XDG_CONFIG_HOME = p2;
} else if (envMode === "npm") {
  env.NPM_CONFIG_USERCONFIG = p1;
  env.NPM_CONFIG_GLOBALCONFIG = p2;
}
const res = cp.spawnSync(bin, args, { cwd, env, stdio: "inherit" });
if (res.error) {
  console.error(res.error.message);
  process.exit(1);
}
process.exit(res.status === null ? 1 : res.status);
' -- "$_cwd" "$_bin" "$_env_mode" "$_p1" "$_p2" "$@"
}

select_native_rust_triple() {
  _arch=$(uname -m 2>/dev/null || printf 'unknown')
  if [ "$HOST_OS" = "darwin" ]; then
    if [ "$_arch" = "arm64" ] || [ "$_arch" = "aarch64" ]; then
      printf 'aarch64-apple-darwin'
      return 0
    fi
    if [ "$_arch" = "x86_64" ]; then
      if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || printf 0)" = "1" ]; then
        printf 'aarch64-apple-darwin'
      else
        printf 'x86_64-apple-darwin'
      fi
      return 0
    fi
    die "不支持的 macOS 架构: $_arch"
  fi
  case "$_arch" in
    aarch64|arm64) printf 'aarch64-unknown-linux-gnu' ;;
    x86_64|amd64) printf 'x86_64-unknown-linux-gnu' ;;
    *) die "不支持的 Linux 架构: $_arch (原生预编译仅覆盖 x86_64 / aarch64)" ;;
  esac
}

extract_native_tar_gz_safe() {
  _tgz="$1"
  _dest="$2"
  command -v tar >/dev/null 2>&1 || die "系统缺少 tar, 无法安全解包原生二进制压缩包"
  _sz=$(wc -c < "$_tgz" | tr -d '[:space:]')
  case "$_sz" in
    ""|*[!0-9]*) die "无法读取压缩包体积: $_tgz" ;;
  esac
  if [ "$_sz" -gt 134217728 ]; then
    die "原生二进制压缩包体积超出 128 MiB 安全上限 (${_sz} bytes)"
  fi
  _tar_v=$(tar -tvzf "$_tgz" 2>/dev/null || true)
  [ -n "$_tar_v" ] || die "无法预检原生二进制压缩包清单: $_tgz"
  if printf '%s\n' "$_tar_v" | awk '$1 ~ /^[lhcbps]/ { found=1; exit 0 } END { exit !found }'; then
    die "拒绝包含符号链接、硬链接或特殊设备的压缩包: $_tgz"
  fi
  _total_uncomp=$(printf '%s\n' "$_tar_v" | awk '
    {
      sz = 0
      if ($2 ~ /\// && $3 ~ /^[0-9]+$/) {
        sz = $3 + 0
      } else if ($2 ~ /^[0-9]+$/ && $5 ~ /^[0-9]+$/) {
        sz = $5 + 0
      }
      total += sz
    }
    END { printf "%.0f\n", total }
  ')
  case "$_total_uncomp" in
    ""|*[!0-9]*) die "无法解析原生压缩包解压总体积: $_tgz" ;;
  esac
  if [ "$_total_uncomp" -gt 268435456 ]; then
    die "原生二进制压缩包解压体积超出 256 MiB 安全上限 (${_total_uncomp} bytes)"
  fi
  _entries_file="$TMP_ROOT/tar-entries.txt"
  if ! tar -tzf "$_tgz" > "$_entries_file" 2>/dev/null || [ ! -s "$_entries_file" ]; then
    die "无法读取原生二进制压缩包条目列表: $_tgz"
  fi
  _entry_cnt=$(wc -l < "$_entries_file" | tr -d '[:space:]')
  if [ "$_entry_cnt" -gt 500 ]; then
    die "原生二进制压缩包条目数超出 500 安全上限 (${_entry_cnt})"
  fi
  while IFS= read -r _entry; do
    [ -n "$_entry" ] || continue
    case "$_entry" in
      /*|\\*|..|../*|*/../*|*/..|*"\\.."*|*"..\\"*)
        die "拒绝不安全的压缩包路径条目: $_entry"
        ;;
    esac
  done < "$_entries_file"
  mkdir -p "$_dest"
  tar -xzf "$_tgz" -C "$_dest"
  _found_link=$(find "$_dest" -type l 2>/dev/null | head -n 1 || true)
  if [ -n "$_found_link" ]; then
    rm -rf "$_dest"
    die "原生二进制压缩包包含符号链接条目, 已拒绝安装"
  fi
}

# Parse GitHub /releases JSON array in POSIX awk:
# selects the first non-draft, non-prerelease release whose top-level tag_name matches "<bin>@v<ver>".
parse_github_latest_release_tag() {
  _json_file="$1"
  _prefix="${2}@v"
  awk -v pfx="$_prefix" '
    function flush_release(   t, rest) {
      if (rel_tag != "" && rel_draft == 0 && rel_pre == 0) {
        if (index(rel_tag, pfx) == 1) {
          rest = substr(rel_tag, length(pfx) + 1)
          if (rest ~ /^[0-9][A-Za-z0-9._-]*$/) {
            print rel_tag
            found = 1
          }
        }
      }
      rel_tag = ""; rel_draft = 0; rel_pre = 0; pending_key = ""; expect_val = 0; raw_val = ""
    }
    function commit_scalar(key, val,   v) {
      v = val
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      if (key == "draft" && v == "true") rel_draft = 1
      else if (key == "prerelease" && v == "true") rel_pre = 1
    }
    BEGIN {
      depth = 0; in_str = 0; esc = 0; cur_str = ""
      rel_tag = ""; rel_draft = 0; rel_pre = 0
      pending_key = ""; expect_val = 0; raw_val = ""; found = 0
    }
    {
      if (found) next
      line = $0 "\n"
      n = length(line)
      for (i = 1; i <= n; i++) {
        c = substr(line, i, 1)
        if (in_str) {
          if (esc) {
            cur_str = cur_str c
            esc = 0
          } else if (c == "\\") {
            esc = 1
          } else if (c == "\"") {
            in_str = 0
            if (depth == 1) {
              if (expect_val) {
                if (pending_key == "tag_name") rel_tag = cur_str
                pending_key = ""
                expect_val = 0
                raw_val = ""
              } else {
                pending_key = cur_str
              }
            }
          } else {
            cur_str = cur_str c
          }
          continue
        }
        if (c == "\"") {
          in_str = 1
          esc = 0
          cur_str = ""
          continue
        }
        if (c == "{" || c == "[") {
          if (c == "{" && depth == 0) {
            rel_tag = ""; rel_draft = 0; rel_pre = 0; pending_key = ""; expect_val = 0; raw_val = ""
            depth = 1
          } else if (depth >= 1) {
            if (depth == 1 && expect_val) {
              pending_key = ""
              expect_val = 0
              raw_val = ""
            }
            depth++
          }
          continue
        }
        if (c == "}" || c == "]") {
          if (depth == 1 && c == "}") {
            if (expect_val && raw_val != "") {
              commit_scalar(pending_key, raw_val)
            }
            flush_release()
            depth = 0
            if (found) exit 0
          } else if (depth > 1) {
            depth--
          }
          continue
        }
        if (depth == 1) {
          if (c == ":" && pending_key != "" && !expect_val) {
            expect_val = 1
            raw_val = ""
          } else if (c == ",") {
            if (expect_val && raw_val != "") {
              commit_scalar(pending_key, raw_val)
            }
            pending_key = ""
            expect_val = 0
            raw_val = ""
          } else if (expect_val) {
            raw_val = raw_val c
          }
        }
      }
    }
  ' "$_json_file"
}

json_escape_sh() {
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'
}

write_native_marker_file() {
  _marker_file="$1"
  _ver="$2"
  _ts=$(date -u +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || printf '1970-01-01T00:00:00Z')
  cat > "$_marker_file" <<EOF
{
  "schemaVersion": 1,
  "method": "script",
  "runtime": "native-binary",
  "tool": "$(json_escape_sh "$TOOL_KEY")",
  "packageName": "$(json_escape_sh "$PKG_NAME")",
  "dataDir": "$(json_escape_sh "$DATA_DIR")",
  "appDir": "$(json_escape_sh "$APP_DIR")",
  "binPath": "$(json_escape_sh "$BIN_PATH")",
  "version": "$(json_escape_sh "$_ver")",
  "updatedAt": "$(json_escape_sh "$_ts")"
}
EOF
}

install_native_binary_tool() {
  if [ "$IS_EN" -eq 1 ]; then
    say "Installing native binary CLI: $PKG_NAME ($BIN_NAME)..."
  else
    say "准备安装原生二进制 CLI: $PKG_NAME ($BIN_NAME)..."
  fi
  if [ -n "$EXPLICIT_BUN_URL" ]; then
    if [ "$IS_EN" -eq 1 ]; then
      warn "Native binary tool ($BIN_NAME) does not require Bun/Node; ignoring --bun-url"
    else
      warn "原生二进制工具 ($BIN_NAME) 不依赖 Bun/Node 运行时, 已忽略 --bun-url"
    fi
  fi
  if [ -n "$EXPLICIT_REGISTRY" ]; then
    if [ "$IS_EN" -eq 1 ]; then
      warn "Native binary tool ($BIN_NAME) is distributed via GitHub Releases; ignoring --registry"
    else
      warn "原生二进制工具 ($BIN_NAME) 从 GitHub Releases 分发, 已忽略 --registry"
    fi
  fi

  _pkg_ver=""
  if [ -n "$FROM_TARBALL" ]; then
    if [ "$FROM_TARBALL_IS_URL" -eq 1 ]; then
      check_downloader
      [ -n "$DL_TOOL" ] || die "缺少 curl 或 wget, 无法下载原生二进制压缩包: $FROM_TARBALL"
      say "→ 正在从自定义直链下载原生压缩包: $FROM_TARBALL..."
      http_download_with_status "$FROM_TARBALL" "$TMP_ROOT/native.tar.gz" "$TMP_ROOT/tar.code" "application/octet-stream" || \
        die "下载自定义原生压缩包失败 (HTTP $(cat "$TMP_ROOT/tar.code" 2>/dev/null || printf unknown)): $FROM_TARBALL"
      _tgz_file="$TMP_ROOT/native.tar.gz"
    else
      _tgz_file="$FROM_TARBALL"
      if [ "$IS_EN" -eq 1 ]; then
        say "-> Using local offline native tarball: $_tgz_file"
      else
        say "→ 使用本地离线原生压缩包: $_tgz_file"
      fi
    fi
    if [ -n "$TARBALL_SHA256" ]; then
      _actual_sha=$(compute_sha256_file "$_tgz_file")
      if [ "$_actual_sha" != "$TARBALL_SHA256" ]; then
        die "原生压缩包 SHA-256 校验失败 (期望: $TARBALL_SHA256, 实际: $_actual_sha)"
      fi
      if [ "$IS_EN" -eq 1 ]; then
        say "✓ Verified native tarball SHA-256"
      else
        say "✓ 原生压缩包 SHA-256 校验通过"
      fi
    fi
  else
    check_downloader
    [ -n "$DL_TOOL" ] || die "缺少 curl 或 wget, 无法访问 GitHub Releases"
    _triple=$(select_native_rust_triple)
    _tag=""
    _clean_ver=""
    _rel_api_override="${CLIS_NATIVE_RELEASES_API_URL:-}"
    if [ -n "$_rel_api_override" ]; then
      validate_http_url "CLIS_NATIVE_RELEASES_API_URL" "$_rel_api_override"
    fi
    _dl_base_override="${CLIS_NATIVE_RELEASE_DOWNLOAD_BASE:-}"
    if [ -n "$_dl_base_override" ]; then
      validate_http_url "CLIS_NATIVE_RELEASE_DOWNLOAD_BASE" "$_dl_base_override"
      _dl_base_override="${_dl_base_override%/}"
    fi
    if [ "$TARGET_VERSION" = "latest" ]; then
      _rel_api="${_rel_api_override:-https://api.github.com/repos/${DEFAULT_GITHUB_REPO}/releases?per_page=30}"
      if [ "$IS_EN" -eq 1 ]; then
        say "-> Querying GitHub Releases for latest ${BIN_NAME}@v*..."
      else
        say "→ 正在查询 GitHub Releases 最新版本 (${BIN_NAME}@v*)..."
      fi
      if ! http_download_with_status "$_rel_api" "$TMP_ROOT/releases.json" "$TMP_ROOT/rel.code" "application/vnd.github+json" 15 30; then
        _rc=$(cat "$TMP_ROOT/rel.code" 2>/dev/null || printf unknown)
        die "查询 GitHub Releases 失败 (HTTP $_rc): $_rel_api (可改传 --version <ver> 或 --from-tarball <path|url>)"
      fi
      _tag=$(parse_github_latest_release_tag "$TMP_ROOT/releases.json" "$BIN_NAME" || true)
      if [ -z "$_tag" ]; then
        if [ "$IS_EN" -eq 1 ]; then
          die "No published stable ${BIN_NAME}@v* release found on GitHub Releases (${DEFAULT_GITHUB_REPO}). Use --from-tarball <path|url>, Homebrew (brew install iyowei/tap/${BIN_NAME}), or build from source."
        else
          die "GitHub Releases (${DEFAULT_GITHUB_REPO}) 尚未公开发布 ${BIN_NAME}@v* 原生二进制。可传 --from-tarball <path|url> 离线安装, 或通过 Homebrew (brew install iyowei/tap/${BIN_NAME}) / 源码编译安装。"
        fi
      fi
      _clean_ver="${_tag#${BIN_NAME}@v}"
    else
      _clean_ver="${TARGET_VERSION#${BIN_NAME}@}"
      _clean_ver="${_clean_ver#v}"
      _tag="${BIN_NAME}@v${_clean_ver}"
    fi
    _pkg_ver="$_clean_ver"
    _asset_name="${BIN_NAME}-${_clean_ver}-${_triple}.tar.gz"
    _release_base="${_dl_base_override:-https://github.com/${DEFAULT_GITHUB_REPO}/releases/download}/${_tag}"
    _sum_url="${_release_base}/SHA256SUMS"
    _asset_url="${_release_base}/${_asset_name}"

    if [ "$IS_EN" -eq 1 ]; then
      say "-> Downloading checksum manifest (${_sum_url})..."
    else
      say "→ 正在下载校验清单 (${_sum_url})..."
    fi
    http_download_with_status "$_sum_url" "$TMP_ROOT/SHA256SUMS" "$TMP_ROOT/sum.code" "text/plain" 15 30 || \
      die "下载 SHA256SUMS 失败 (HTTP $(cat "$TMP_ROOT/sum.code" 2>/dev/null || printf unknown)): $_sum_url"
    _expected_sha=$(parse_shasum_entry "$TMP_ROOT/SHA256SUMS" "$_asset_name")
    [ -n "$_expected_sha" ] || die "SHA256SUMS 中未找到 ${_asset_name} 的 SHA-256 摘要"

    if [ "$IS_EN" -eq 1 ]; then
      say "-> Downloading ${_asset_name}..."
    else
      say "→ 正在下载 ${_asset_name}..."
    fi
    http_download_with_status "$_asset_url" "$TMP_ROOT/native.tar.gz" "$TMP_ROOT/asset.code" "application/octet-stream" 15 180 || \
      die "下载 ${_asset_name} 失败 (HTTP $(cat "$TMP_ROOT/asset.code" 2>/dev/null || printf unknown)): $_asset_url"
    _actual_sha=$(compute_sha256_file "$TMP_ROOT/native.tar.gz")
    if [ "$_actual_sha" != "$_expected_sha" ]; then
      die "原生二进制下载包 SHA-256 校验失败 (期望: $_expected_sha, 实际: $_actual_sha)"
    fi
    if [ "$IS_EN" -eq 1 ]; then
      say "✓ Verified ${_asset_name} SHA-256"
    else
      say "✓ ${_asset_name} SHA-256 校验通过"
    fi
    _tgz_file="$TMP_ROOT/native.tar.gz"
  fi

  _unpack_dir="$TMP_ROOT/native-unpacked"
  extract_native_tar_gz_safe "$_tgz_file" "$_unpack_dir"
  _found_bin=$(find "$_unpack_dir" -maxdepth 2 -type f -name "$BIN_NAME" | head -n 1 || true)
  [ -n "$_found_bin" ] || die "解压原生压缩包后未找到可执行文件: $BIN_NAME"

  mkdir -p "$APPS_DIR" "$BIN_DIR"
  _staging_shell=$(mktemp -d "$APPS_DIR/.staging-${BIN_NAME}.XXXXXX")
  _staging_dir="$_staging_shell/pkg"
  mkdir -p "$_staging_dir"
  _backup_dir="$APPS_DIR/.backup-${BIN_NAME}.$$.$(date +%s 2>/dev/null || printf 0)"
  rm -rf "$_backup_dir"

  cp "$_found_bin" "$_staging_dir/$BIN_NAME"
  chmod 0755 "$_staging_dir/$BIN_NAME"

  _probe_ver=$("$_staging_dir/$BIN_NAME" --version 2>/dev/null | head -n 1 || true)
  [ -n "$_probe_ver" ] || {
    rm -rf "$_staging_shell"
    die "解压得到的原生二进制无法在本机正常运行: $_staging_dir/$BIN_NAME"
  }
  if [ -z "$_pkg_ver" ]; then
    _extracted_ver=$(printf '%s' "$_probe_ver" | awk '{for(i=1;i<=NF;i++) if ($i ~ /^v?[0-9]+\.[0-9]+\.[0-9]+/) { sub(/^v/, "", $i); print $i; exit }}')
    _pkg_ver="${_extracted_ver:-tarball}"
  fi

  write_native_marker_file "$_staging_dir/.clis-install.json" "$_pkg_ver"

  if [ -d "$APP_DIR" ]; then
    mv "$APP_DIR" "$_backup_dir"
  fi
  if ! mv "$_staging_dir" "$APP_DIR"; then
    if [ -d "$_backup_dir" ]; then
      mv "$_backup_dir" "$APP_DIR" || true
    fi
    rm -rf "$_staging_shell"
    die "切换安装目录失败: $APP_DIR"
  fi
  rm -rf "$_staging_shell" "$_backup_dir"

  _bin_tmp=$(mktemp "$BIN_DIR/.${BIN_NAME}.bin.XXXXXX")
  cp "$APP_DIR/$BIN_NAME" "$_bin_tmp"
  chmod 0755 "$_bin_tmp"
  mv -f "$_bin_tmp" "$BIN_PATH"

  say ""
  if [ "$IS_EN" -eq 1 ]; then
    say "✓ Installed: $PKG_NAME@$_pkg_ver"
    say "  Command:   $BIN_PATH"
    say "  Directory: $APP_DIR"
    say "  Runtime:   native binary (zero Bun / Node / Python runtime dependency)"
  else
    say "✓ 已完成安装: $PKG_NAME@$_pkg_ver"
    say "  入口命令: $BIN_PATH"
    say "  安装目录: $APP_DIR"
    say "  运行引擎: 原生二进制 (零 Bun / Node / Python 运行时依赖)"
  fi
  check_path_guidance
}

main() {
  parse_args "$@"
  if [ "$SHOW_HELP" -eq 1 ]; then
    print_help
    exit 0
  fi
  prompt_tool_if_needed
  resolve_tool_spec
  detect_host_os
  validate_inputs
  resolve_dirs

  if [ "$UNINSTALL" -eq 1 ]; then
    perform_uninstall
    exit 0
  fi

  TMP_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/clis-install.XXXXXX")
  trap 'rm -rf "$TMP_ROOT"' EXIT INT TERM

  if [ "$TOOL_RUNTIME" = "native-binary" ]; then
    install_native_binary_tool
    exit 0
  fi

  say "准备安装 $PKG_NAME ($BIN_NAME)..."
  detect_existing_runtime

  if [ -z "$ACTIVE_JS_RUNTIME" ]; then
    ensure_private_bun_installed
  fi

  _pkg_integrity=""
  _pkg_shasum=""
  _require_digest=0
  if [ -n "$FROM_TARBALL" ]; then
    if [ "$FROM_TARBALL_IS_URL" -eq 1 ]; then
      check_downloader
      [ -n "$DL_TOOL" ] || die "缺少 curl 或 wget, 无法下载 tarball: $FROM_TARBALL"
      say "→ 正在从自定义直链下载压缩包: $FROM_TARBALL..."
      http_download_with_status "$FROM_TARBALL" "$TMP_ROOT/pkg.tgz" "$TMP_ROOT/tar.code" "application/octet-stream" || \
        die "下载自定义 tarball 失败 (HTTP $(cat "$TMP_ROOT/tar.code" 2>/dev/null || printf unknown)): $FROM_TARBALL"
      _tgz_file="$TMP_ROOT/pkg.tgz"
    else
      _tgz_file="$FROM_TARBALL"
      say "→ 使用本地离线压缩包: $_tgz_file"
    fi
  else
    check_downloader
    [ -n "$DL_TOOL" ] || die "缺少 curl 或 wget, 无法访问包注册表 $RAW_REGISTRY"
    _encoded_pkg=$(printf '%s' "$PKG_NAME" | sed 's|/|%2F|g')
    _meta_url="${RAW_REGISTRY}/${_encoded_pkg}/${TARGET_VERSION}"
    say "→ 正在查询包注册表: $RAW_REGISTRY ($PKG_NAME@$TARGET_VERSION)..."
    if ! http_download_with_status "$_meta_url" "$TMP_ROOT/meta.json" "$TMP_ROOT/meta.code" "application/vnd.npm.install-v1+json, application/json" 15 30; then
      _http_code=$(cat "$TMP_ROOT/meta.code" 2>/dev/null || printf '000')
      if [ "$_http_code" = "404" ]; then
        die "$PKG_NAME ($TARGET_VERSION) 在 $RAW_REGISTRY 尚未公开发布 (HTTP 404)。若使用私有源或自定义压缩包, 可传 --registry <url> 或 --from-tarball <path|url>。"
      elif [ "$_http_code" = "401" ] || [ "$_http_code" = "403" ]; then
        die "访问 $RAW_REGISTRY 鉴权失败 (HTTP $_http_code)"
      else
        die "查询包元数据失败 (HTTP $_http_code): $_meta_url (如需切换源可传 --registry <url> 或设 ${TOOL_PREFIX}_REGISTRY / NPM_CONFIG_REGISTRY)"
      fi
    fi

    _meta_parsed=$(run_metadata_inspector_js "$TMP_ROOT/meta.json" meta)
    _resolved_ver=$(printf '%s\n' "$_meta_parsed" | sed -n '1p')
    _tar_url=$(printf '%s\n' "$_meta_parsed" | sed -n '2p')
    _pkg_integrity=$(printf '%s\n' "$_meta_parsed" | sed -n '3p')
    _pkg_shasum=$(printf '%s\n' "$_meta_parsed" | sed -n '4p')
    _require_digest=1
    if [ -z "$_pkg_integrity" ] && [ -z "$_pkg_shasum" ]; then
      die "注册表元数据缺少完整性摘要 (integrity/shasum), 已拒绝安装"
    fi
    validate_http_url "dist.tarball" "$_tar_url"
    _reg_low=$(printf '%s' "$RAW_REGISTRY" | tr '[:upper:]' '[:lower:]')
    _tar_low=$(printf '%s' "$_tar_url" | tr '[:upper:]' '[:lower:]')
    case "$_reg_low" in
      https://*)
        case "$_tar_low" in
          https://*) ;;
          *)
            die "注册表返回了非 HTTPS 的 dist.tarball 地址 (拒绝降级): $_tar_url"
            ;;
        esac
        ;;
    esac

    say "→ 正在下载 ${PKG_NAME}@${_resolved_ver}..."
    http_download_with_status "$_tar_url" "$TMP_ROOT/pkg.tgz" "$TMP_ROOT/tar.code" "application/octet-stream" || \
      die "下载安装包失败 (HTTP $(cat "$TMP_ROOT/tar.code" 2>/dev/null || printf unknown)): $_tar_url"
    _tgz_file="$TMP_ROOT/pkg.tgz"
  fi

  mkdir -p "$APPS_DIR"
  _staging_shell=$(mktemp -d "$APPS_DIR/.staging-${BIN_NAME}.XXXXXX")
  _staging_dir="$_staging_shell/node_modules/pkg"
  mkdir -p "$_staging_dir"
  _backup_dir="$APPS_DIR/.backup-${BIN_NAME}.$$.$(date +%s 2>/dev/null || printf 0)"
  rm -rf "$_backup_dir"

  _extract_info=$(verify_and_extract_tarball_js "$_tgz_file" "$_staging_dir" "$_pkg_integrity" "$_pkg_shasum" "$PKG_NAME" "$ENTRY_FILE" "$DIST_FILE" "$TARBALL_SHA256" "$_require_digest") || {
    rm -rf "$_staging_shell"
    die "校验或解包 $PKG_NAME 失败"
  }
  _pkg_ver=$(printf '%s\n' "$_extract_info" | sed -n '1p')
  _has_deps=$(printf '%s\n' "$_extract_info" | sed -n '2p')

  if [ -n "$FROM_TARBALL" ] && [ -n "$EXPLICIT_REGISTRY" ]; then
    if [ "$_has_deps" = "1" ]; then
      say "→ 已指定 --from-tarball, 本次 --registry ($RAW_REGISTRY) 仅用于安装运行时依赖"
    else
      warn "注意: 已指定 --from-tarball 且 $PKG_NAME 无运行时依赖, --registry ($RAW_REGISTRY) 未被使用"
    fi
  fi

  if [ "$_has_deps" = "1" ]; then
    say "→ 正在补装运行时依赖 (ignore-scripts)..."
    _dep_installer=""
    if [ -n "$HOST_BUN" ]; then
      _dep_installer="$HOST_BUN"
      _dep_kind="bun"
    elif [ -n "$PRIVATE_BUN" ]; then
      _dep_installer="$PRIVATE_BUN"
      _dep_kind="bun"
    elif [ -n "$HOST_NPM" ]; then
      _dep_installer="$HOST_NPM"
      _dep_kind="npm"
    else
      ensure_private_bun_installed
      _dep_installer="$PRIVATE_BUN"
      _dep_kind="bun"
    fi

    if [ "$_dep_kind" = "bun" ]; then
      _clean_dep_bunfig="$TMP_ROOT/clean-dep-bunfig.toml"
      _empty_bun_home="$TMP_ROOT/empty-bun-home"
      mkdir -p "$_empty_bun_home"
      printf 'env = false\npreload = []\n' > "$_clean_dep_bunfig"
      run_clean_dep_install "$_staging_dir" "$_dep_installer" bun "$_empty_bun_home" "$_empty_bun_home" install "--config=$_clean_dep_bunfig" --no-env-file --production --ignore-scripts --no-save --no-cache "--registry=$RAW_REGISTRY" || {
        rm -rf "$_staging_shell"
        die "使用 Bun 安装运行时依赖失败"
      }
    else
      _empty_user_npmrc="$TMP_ROOT/empty-user.npmrc"
      _empty_global_npmrc="$TMP_ROOT/empty-global.npmrc"
      : > "$_empty_user_npmrc"
      : > "$_empty_global_npmrc"
      run_clean_dep_install "$_staging_dir" "$_dep_installer" npm "$_empty_user_npmrc" "$_empty_global_npmrc" install "--userconfig=$_empty_user_npmrc" "--globalconfig=$_empty_global_npmrc" --workspaces=false --global=false --no-package-lock --omit=dev --ignore-scripts --no-audit --no-fund "--registry=$RAW_REGISTRY" || {
        rm -rf "$_staging_shell"
        die "使用 npm 安装运行时依赖失败"
      }
    fi
  fi

  write_marker_file "$_staging_dir/.clis-install.json" "$_pkg_ver"

  if [ -d "$APP_DIR" ]; then
    mv "$APP_DIR" "$_backup_dir"
  fi
  if ! mv "$_staging_dir" "$APP_DIR"; then
    if [ -d "$_backup_dir" ]; then
      mv "$_backup_dir" "$APP_DIR" || true
    fi
    rm -rf "$_staging_shell"
    die "切换安装目录失败: $APP_DIR"
  fi
  rm -rf "$_staging_shell" "$_backup_dir"

  write_posix_shim

  say ""
  say "✓ 已完成安装: $PKG_NAME@$_pkg_ver"
  say "  入口命令: $BIN_PATH"
  say "  安装目录: $APP_DIR"
  if [ "$ACTIVE_RUNTIME_KIND" = "private-bun" ]; then
    say "  运行引擎: 隔离私有 Bun ($PRIVATE_BUN)"
  else
    say "  运行引擎: 系统 $ACTIVE_RUNTIME_KIND ($ACTIVE_JS_RUNTIME)"
  fi
  say "  后续升级: $BIN_NAME update"
  check_path_guidance
}

main "$@"
