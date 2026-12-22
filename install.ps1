<#
.SYNOPSIS
clis 统一 Windows 一键安装脚本

.DESCRIPTION
自动探测系统 bun 或 node (>= 22.18.0)；若缺失，则默认下载安装隔离私有 Bun 运行时，
并完成校验解包、运行时依赖安装、命令入口封装及孤立安装自更新兼容。

.EXAMPLE
irm https://raw.githubusercontent.com/iyowei/clis/main/install.ps1 | iex
$env:CLIS_TOOL="codd"; irm https://raw.githubusercontent.com/iyowei/clis/main/install.ps1 | iex
#>
[CmdletBinding()]
param(
  [string]$Tool = $env:CLIS_TOOL,
  [string]$Version = '',
  [string]$InstallerUrl = '',
  [string]$BunUrl = '',
  [string]$Registry = '',
  [string]$FromTarball = '',
  [string]$TarballSha256 = '',
  [string]$DataDir = '',
  [string]$BinDir = '',
  [switch]$NoPath,
  [switch]$Uninstall,
  [switch]$Yes,
  [string]$Lang = '',
  [Alias('h')]
  [switch]$Help
)

$ErrorActionPreference = 'Stop'
$script:BoundParams = @{} + $PSBoundParameters

$rawLang = if (-not [string]::IsNullOrWhiteSpace($Lang)) {
  $Lang.Trim()
} elseif (-not [string]::IsNullOrWhiteSpace($env:CLIS_LANG)) {
  $env:CLIS_LANG.Trim()
} elseif (-not [string]::IsNullOrWhiteSpace($env:LC_ALL)) {
  $env:LC_ALL.Trim()
} elseif (-not [string]::IsNullOrWhiteSpace($env:LANG)) {
  $env:LANG.Trim()
} else {
  ''
}
$script:IsEn = ($rawLang -match '^(?i)en($|[_.-])')

function Write-Help {
  if ($script:IsEn) {
    @'
clis unified one-click installer (Windows PowerShell)

Usage:
  .\install.ps1 [options]
  $env:CLIS_TOOL="codd"; irm https://raw.githubusercontent.com/iyowei/clis/main/install.ps1 | iex

Supported tools:
'@ | Write-Output
    # BEGIN:GENERATED_TOOLS_HELP_TOOLS_EN
    @'
  codd         @iyowei/codd-cli       Template-driven MongoDB 9.0 provisioning generator (Podman / K8s Helm)
  create-clis  create-clis            Standalone clis collection repository scaffolder
  sweep        @iyowei/sweep-cli      Multi-toolchain workspace cleaner
  fan          @iyowei/fan-cli        macOS only (exits with unsupported platform message on Windows)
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
'@ | Write-Output
    # END:GENERATED_TOOLS_HELP_TOOLS_EN
    @'

Options:
  -Tool <name>                CLI tool to install (or set CLIS_TOOL env var)
  -Version <ver>              Target CLI version or dist-tag (default: latest)
  -InstallerUrl <url>         Custom URL for the unified installer script (used by per-tool wrappers)
  -BunUrl <url>               Custom private Bun download URL (.zip URL / release dir / {file} template)
  -Registry <url>             Custom npm registry URL for CLI & deps (default: https://registry.npmjs.org)
  -FromTarball <path|url>     Skip registry and install from a local .tgz or direct tarball URL
  -TarballSha256 <hex>        Expected SHA-256 hex digest for -FromTarball archive
  -DataDir <dir>              Custom install data directory (default: %LOCALAPPDATA%\clis)
  -BinDir <dir>               Custom shim executable directory (default: <DataDir>\bin)
  -NoPath                     Skip updating user PATH
  -Uninstall                  Uninstall the specified tool (delegates to `<cli> uninstall --yes` when available)
  -Lang <zh|en>               Installer output language (default: auto from CLIS_LANG / LANG)
  -Yes                        Non-interactive confirmation
  -Help                       Show this help message

'@ | Write-Output
    # BEGIN:GENERATED_TOOLS_HELP_ENV_EN
    @'
Environment variables (<TOOL>: CODD / CREATE_CLIS / SWEEP / WAKE / RIM / DOZE / WATERMARK / REDD / RIG / REEL / SLIM / TAUT / M3F / MSH / MECH; also supports CLIS_* / NPM_CONFIG_REGISTRY):
'@ | Write-Output
    # END:GENERATED_TOOLS_HELP_ENV_EN
    @'
  <TOOL>_BUN_URL / <TOOL>_REGISTRY / NPM_CONFIG_REGISTRY /
  <TOOL>_VERSION / <TOOL>_INSTALL_HOME / <TOOL>_BIN_DIR / <TOOL>_NO_MODIFY_PATH / CLIS_LANG
  (Per-tool wrappers also support <TOOL>_INSTALLER_URL; no CLIS_INSTALLER_URL fallback)
'@ | Write-Output
    return
  }
  @'
clis 统一一键安装脚本 (Windows PowerShell)

用法:
  .\install.ps1 [选项]
  $env:CLIS_TOOL="codd"; irm https://raw.githubusercontent.com/iyowei/clis/main/install.ps1 | iex

支持工具:
'@ | Write-Output
  # BEGIN:GENERATED_TOOLS_HELP_TOOLS_ZH
  @'
  codd         @iyowei/codd-cli       模板化 MongoDB 9.0 部署装配器 (Podman / K8s Helm)
  create-clis  create-clis            独立 clis 集合仓脚手架生成器
  sweep        @iyowei/sweep-cli      通用多技术栈工作区清理器
  fan          @iyowei/fan-cli        仅支持 macOS (Windows 将直接提示不支持并中止)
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
'@ | Write-Output
  # END:GENERATED_TOOLS_HELP_TOOLS_ZH
  @'

选项:
  -Tool <name>                要安装的 CLI 工具名 (或设环境变量 CLIS_TOOL)
  -Version <ver>              指定目标 CLI 的版本或标签 (默认: latest)
  -InstallerUrl <url>         自定义主安装脚本本身的完整下载地址 (包入口脚本拉取主脚本时使用)
  -BunUrl <url>               自定义私有 Bun 运行时下载地址 (.zip 完整直链 / Release 目录 / {file} 模板)
  -Registry <url>             自定义 npm 软件源地址, 用于下载目标 CLI 及依赖 (默认: https://registry.npmjs.org)
  -FromTarball <path|url>     跳过 npm 源, 直接从本地 .tgz 文件或下载直链安装目标 CLI 压缩包 (如 npm pack 产物)
  -TarballSha256 <hex>        搭配 -FromTarball 校验外层压缩包的 SHA-256 十六进制摘要
  -DataDir <dir>              自定义数据与运行目录 (默认: %LOCALAPPDATA%\clis)
  -BinDir <dir>               自定义可执行入口目录 (默认: <DataDir>\bin)
  -NoPath                     跳过写入用户环境变量 PATH
  -Uninstall                  卸载指定工具 (优先委托 `<cli> uninstall --yes` 完整清理配置)
  -Lang <zh|en>               安装脚本界面语言 (默认按 CLIS_LANG / LANG 自动检测)
  -Yes                        非交互自动确认
  -Help                       显示帮助

'@ | Write-Output
  # BEGIN:GENERATED_TOOLS_HELP_ENV_ZH
  @'
环境变量 (<TOOL> 可为 CODD / CREATE_CLIS / SWEEP / WAKE / RIM / DOZE / WATERMARK / REDD / RIG / REEL / SLIM / TAUT / M3F / MSH / MECH, 亦兼容 CLIS_* / NPM_CONFIG_REGISTRY):
'@ | Write-Output
  # END:GENERATED_TOOLS_HELP_ENV_ZH
  @'
  <TOOL>_BUN_URL / <TOOL>_REGISTRY / NPM_CONFIG_REGISTRY /
  <TOOL>_VERSION / <TOOL>_INSTALL_HOME / <TOOL>_BIN_DIR / <TOOL>_NO_MODIFY_PATH / CLIS_LANG
  (单工具入口脚本另支持 <TOOL>_INSTALLER_URL, 不读取共享 CLIS_INSTALLER_URL)
'@ | Write-Output
}

function Fail-Install {
  param([string]$Message)
  if ($script:IsEn) {
    [Console]::Error.WriteLine("Error: $Message")
  } else {
    [Console]::Error.WriteLine("错误: $Message")
  }
  exit 1
}

function Assert-HttpUrl {
  param([string]$FlagName, [string]$UrlValue)
  if ([string]::IsNullOrWhiteSpace($UrlValue)) {
    return
  }
  if ($UrlValue -notmatch '^https?://' -or $UrlValue -match '[\s"'']') {
    Fail-Install "非法的 $FlagName 地址 (仅支持无空白与引号的 http/https URL): $UrlValue"
  }
}

function Resolve-ToolSpec {
  param([string]$RawTool)
  switch ($RawTool) {
    # BEGIN:GENERATED_TOOLS_RESOLVE_TOOL_SPEC
    { $_ -in @('codd', 'codd-cli', '@iyowei/codd-cli') } {
      return @{
        Key = 'codd'
        EnvPrefix = 'CODD'
        PackageName = '@iyowei/codd-cli'
        BinName = 'codd'
        EntryFile = 'codd.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    'create-clis' {
      return @{
        Key = 'create-clis'
        EnvPrefix = 'CREATE_CLIS'
        PackageName = 'create-clis'
        BinName = 'create-clis'
        EntryFile = 'create-clis.mjs'
        DistFile = 'create-clis.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('sweep', 'sweep-cli', '@iyowei/sweep-cli') } {
      return @{
        Key = 'sweep'
        EnvPrefix = 'SWEEP'
        PackageName = '@iyowei/sweep-cli'
        BinName = 'sweep'
        EntryFile = 'sweep.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('fan', 'fan-cli', '@iyowei/fan-cli') } {
      return @{
        Key = 'fan'
        EnvPrefix = 'FAN'
        PackageName = '@iyowei/fan-cli'
        BinName = 'fan'
        EntryFile = 'fan.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'darwin'
      }
    }
    { $_ -in @('wake', 'wake-cli', '@iyowei/wake-cli') } {
      return @{
        Key = 'wake'
        EnvPrefix = 'WAKE'
        PackageName = '@iyowei/wake-cli'
        BinName = 'wake'
        EntryFile = 'wake.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('rim', 'rim-cli', '@iyowei/rim-cli') } {
      return @{
        Key = 'rim'
        EnvPrefix = 'RIM'
        PackageName = '@iyowei/rim-cli'
        BinName = 'rim'
        EntryFile = 'rim.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('doze', 'doze-cli', '@iyowei/doze-cli') } {
      return @{
        Key = 'doze'
        EnvPrefix = 'DOZE'
        PackageName = '@iyowei/doze-cli'
        BinName = 'doze'
        EntryFile = 'doze.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('watermark', 'watermark-cli', '@iyowei/watermark-cli') } {
      return @{
        Key = 'watermark'
        EnvPrefix = 'WATERMARK'
        PackageName = '@iyowei/watermark-cli'
        BinName = 'watermark'
        EntryFile = 'watermark.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('redd', 'redd-cli', '@iyowei/redd-cli') } {
      return @{
        Key = 'redd'
        EnvPrefix = 'REDD'
        PackageName = '@iyowei/redd-cli'
        BinName = 'redd'
        EntryFile = 'redd.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('rig', 'rig-cli', '@iyowei/rig-cli') } {
      return @{
        Key = 'rig'
        EnvPrefix = 'RIG'
        PackageName = '@iyowei/rig-cli'
        BinName = 'rig'
        EntryFile = 'rig.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('reel', 'reel-cli', '@iyowei/reel-cli') } {
      return @{
        Key = 'reel'
        EnvPrefix = 'REEL'
        PackageName = '@iyowei/reel-cli'
        BinName = 'reel'
        EntryFile = 'reel.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('slim', 'slim-cli', '@iyowei/slim-cli') } {
      return @{
        Key = 'slim'
        EnvPrefix = 'SLIM'
        PackageName = '@iyowei/slim-cli'
        BinName = 'slim'
        EntryFile = 'slim.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    { $_ -in @('taut', 'taut-cli', '@iyowei/taut-cli') } {
      return @{
        Key = 'taut'
        EnvPrefix = 'TAUT'
        PackageName = '@iyowei/taut-cli'
        BinName = 'taut'
        EntryFile = 'taut.mjs'
        DistFile = 'cli.js'
        Runtime = 'bun'
        OnlyOs = 'all'
      }
    }
    'm3f' {
      return @{
        Key = 'm3f'
        EnvPrefix = 'M3F'
        PackageName = 'm3f'
        BinName = 'm3f'
        EntryFile = 'm3f'
        DistFile = 'm3f'
        Runtime = 'native-binary'
        OnlyOs = 'all'
      }
    }
    'msh' {
      return @{
        Key = 'msh'
        EnvPrefix = 'MSH'
        PackageName = 'msh'
        BinName = 'msh'
        EntryFile = 'msh'
        DistFile = 'msh'
        Runtime = 'native-binary'
        OnlyOs = 'all'
      }
    }
    'mech' {
      return @{
        Key = 'mech'
        EnvPrefix = 'MECH'
        PackageName = 'mech'
        BinName = 'mech'
        EntryFile = 'mech'
        DistFile = 'mech'
        Runtime = 'native-binary'
        OnlyOs = 'all'
      }
    }
    default {
      Fail-Install "不支持的工具: $RawTool (可选: codd, create-clis, sweep, fan, wake, rim, doze, watermark, redd, rig, reel, slim, taut, m3f, msh, mech)"
    }
    # END:GENERATED_TOOLS_RESOLVE_TOOL_SPEC
  }
}

function Get-ToolEnv {
  param([string]$EnvPrefix, [string]$Suffix, [switch]$Raw)
  $toolVal = [Environment]::GetEnvironmentVariable("${EnvPrefix}_${Suffix}")
  if ($Raw) {
    if ($null -ne $toolVal) { return $toolVal }
    if ($Suffix -eq 'INSTALLER_URL') { return $null }
    $clisVal = [Environment]::GetEnvironmentVariable("CLIS_${Suffix}")
    if ($null -ne $clisVal) { return $clisVal }
    return $null
  }
  if (-not [string]::IsNullOrWhiteSpace($toolVal)) {
    return $toolVal.Trim()
  }
  if ($Suffix -eq 'INSTALLER_URL') {
    return $null
  }
  $clisVal = [Environment]::GetEnvironmentVariable("CLIS_${Suffix}")
  if (-not [string]::IsNullOrWhiteSpace($clisVal)) {
    return $clisVal.Trim()
  }
  if ($Suffix -eq 'REGISTRY' -and -not [string]::IsNullOrWhiteSpace($env:NPM_CONFIG_REGISTRY)) {
    return $env:NPM_CONFIG_REGISTRY.Trim()
  }
  return ''
}

function Prompt-ToolIfNeeded {
  param([string]$CurrentTool, [string]$ScriptUrl, [switch]$AutoYes)
  if (-not [string]::IsNullOrWhiteSpace($CurrentTool)) {
    return $CurrentTool.Trim()
  }
  $nonInteractive = (-not [string]::IsNullOrWhiteSpace($env:CI)) -or (-not [string]::IsNullOrWhiteSpace($env:CLIS_NON_INTERACTIVE)) -or $AutoYes
  if (-not $nonInteractive) {
    try {
      if ($Host.UI -and $Host.UI.RawUI) {
        Write-Host ''
        if ($script:IsEn) {
          Write-Host 'Select a CLI tool to install:'
          # BEGIN:GENERATED_TOOLS_MENU_EN
          Write-Host '  1) codd         (Template-driven MongoDB 9.0 provisioning generator)'
          Write-Host '  2) create-clis  (Standalone clis collection repository scaffolder)'
          Write-Host '  3) sweep        (Multi-toolchain workspace cleaner)'
          Write-Host '  4) fan          (macOS only)'
          Write-Host '  5) wake         (Subnet-aware Wake-on-LAN & SSH relay CLI)'
          Write-Host '  6) rim          (All-in-one website audit & release gate)'
          Write-Host '  7) doze         (Cross-OS remote sleep CLI via SSH)'
          Write-Host '  8) watermark    (High-performance image watermarking CLI powered by libvips)'
          Write-Host '  9) redd         (Template-driven Redis 8 provisioning generator)'
          Write-Host '  10) rig          (Server & container readiness gate)'
          Write-Host '  11) reel         (HD terminal demo video & GIF renderer)'
          Write-Host '  12) slim         (Lossless-first image compressor & progressive transcoder)'
          Write-Host '  13) taut         (Code & runtime hygiene reverse checkup gate)'
          Write-Host '  14) m3f          (Pure-Rust 3MF / FDM auditor & physics solver)'
          Write-Host '  15) msh          (Pure-Rust 3D mesh repair & scan metrology)'
          Write-Host '  16) mech         (Pure-Rust mechanical tolerance, kinematics & FEA)'
          $choice = Read-Host 'Enter choice [1-16]'
          # END:GENERATED_TOOLS_MENU_EN
        } else {
          Write-Host '请选择要安装的 CLI 工具:'
          # BEGIN:GENERATED_TOOLS_MENU_ZH
          Write-Host '  1) codd         (模板化 MongoDB 9.0 部署装配器)'
          Write-Host '  2) create-clis  (独立 clis 集合仓脚手架生成器)'
          Write-Host '  3) sweep        (多技术栈工作区清理器)'
          Write-Host '  4) fan          (仅 macOS 可用)'
          Write-Host '  5) wake         (跨网段 Wake-on-LAN 与 SSH 中继唤醒器)'
          Write-Host '  6) rim          (全链路站点体检与上线门禁)'
          Write-Host '  7) doze         (跨平台 SSH 远程休眠与睡眠锁诊断)'
          Write-Host '  8) watermark    (命令行图片水印工具 (基于 libvips 的高性能贴图))'
          Write-Host '  9) redd         (模板化 Redis 8 部署装配器)'
          Write-Host '  10) rig          (服务端工程与容器就绪度门禁)'
          Write-Host '  11) reel         (高清终端演示视频与 GIF 渲染器)'
          Write-Host '  12) slim         (默认无损的图片压缩与渐进式转码器)'
          Write-Host '  13) taut         (代码与运行态反向体检门禁)'
          Write-Host '  14) m3f          (纯 Rust 3MF / FDM 工程审计与物理求解器)'
          Write-Host '  15) msh          (纯 Rust 3D 网格修复与扫描计量)'
          Write-Host '  16) mech         (纯 Rust 机械公差、运动学与截面 FEA)'
          $choice = Read-Host '输入序号 [1-16]'
          # END:GENERATED_TOOLS_MENU_ZH
        }
        switch ($choice.Trim()) {
          # BEGIN:GENERATED_TOOLS_MENU_SWITCH
          '1' { return 'codd' }
          'codd' { return 'codd' }
          '2' { return 'create-clis' }
          'create-clis' { return 'create-clis' }
          '3' { return 'sweep' }
          'sweep' { return 'sweep' }
          '4' { return 'fan' }
          'fan' { return 'fan' }
          '5' { return 'wake' }
          'wake' { return 'wake' }
          '6' { return 'rim' }
          'rim' { return 'rim' }
          '7' { return 'doze' }
          'doze' { return 'doze' }
          '8' { return 'watermark' }
          'watermark' { return 'watermark' }
          '9' { return 'redd' }
          'redd' { return 'redd' }
          '10' { return 'rig' }
          'rig' { return 'rig' }
          '11' { return 'reel' }
          'reel' { return 'reel' }
          '12' { return 'slim' }
          'slim' { return 'slim' }
          '13' { return 'taut' }
          'taut' { return 'taut' }
          '14' { return 'm3f' }
          'm3f' { return 'm3f' }
          '15' { return 'msh' }
          'msh' { return 'msh' }
          '16' { return 'mech' }
          'mech' { return 'mech' }
          # END:GENERATED_TOOLS_MENU_SWITCH
          default { Fail-Install "无效选择: $choice" }
        }
      }
    } catch {
      # 无交互终端直接落到底部清晰指引
    }
  }
  Fail-Install "未指定工具名称。请先设置 CLIS_TOOL 或传 -Tool，例如:`n  `$env:CLIS_TOOL=`"codd`"; irm $ScriptUrl | iex"
}

function Get-AbsPathDirs {
  $raw = [Environment]::GetEnvironmentVariable('PATH')
  if ([string]::IsNullOrWhiteSpace($raw)) {
    $raw = [Environment]::GetEnvironmentVariable('Path')
  }
  if ([string]::IsNullOrWhiteSpace($raw)) {
    return @()
  }
  $dirs = @()
  foreach ($part in ($raw -split ';')) {
    $clean = $part.Trim().Trim('"')
    if ([string]::IsNullOrWhiteSpace($clean)) { continue }
    if ($clean -match '^[A-Za-z]:[/\\]|^\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+') {
      $dirs += $clean
    }
  }
  return $dirs
}

function Invoke-SafeNativeCapture {
  param([string]$ExePath, [string[]]$Arguments)
  $prevPref = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  $savedOpts = @{}
  foreach ($optName in @('BUN_OPTIONS', 'BUN_INSPECT_PRELOAD', 'NODE_OPTIONS')) {
    $v = [Environment]::GetEnvironmentVariable($optName, 'Process')
    if ($null -ne $v) {
      $savedOpts[$optName] = $v
      [Environment]::SetEnvironmentVariable($optName, [NullString]::Value, 'Process')
    }
  }
  try {
    $global:LASTEXITCODE = -1
    $lines = @(& $ExePath @Arguments 2>$null)
    $code = if ($null -eq $LASTEXITCODE) { -1 } else { [int]$LASTEXITCODE }
    $first = if ($lines.Count -gt 0 -and $null -ne $lines[0]) { [string]$lines[0] } else { '' }
    return @{ ExitCode = $code; FirstLine = $first }
  } catch {
    return @{ ExitCode = -1; FirstLine = '' }
  } finally {
    foreach ($optName in $savedOpts.Keys) {
      [Environment]::SetEnvironmentVariable($optName, $savedOpts[$optName], 'Process')
    }
    $ErrorActionPreference = $prevPref
  }
}

function Test-NodeSupported {
  param([string]$NodeExe)
  $res = Invoke-SafeNativeCapture -ExePath $NodeExe -Arguments @(
    '-e',
    "var p=process.versions.node.split('.');var a=parseInt(p[0],10),b=parseInt(p[1],10);process.exit((a>22||(a===22&&b>=18))?0:1)"
  )
  return ($res.ExitCode -eq 0)
}

function Detect-ExistingRuntime {
  param([string]$RuntimeDir, [string]$ExplicitBunUrl)
  $dirs = Get-AbsPathDirs
  $hostBun = ''
  $hostBunVer = ''
  $hostNode = ''
  $hostNpm = ''
  $skippedNode = ''

  foreach ($dir in $dirs) {
    if (-not $hostBun) {
      foreach ($ext in @('.exe', '.com')) {
        $cand = Join-Path $dir "bun$ext"
        if (Test-Path -LiteralPath $cand -PathType Leaf) {
          $probe = Invoke-SafeNativeCapture -ExePath $cand -Arguments @('--version')
          if ($probe.ExitCode -eq 0) {
            $hostBun = $cand
            $hostBunVer = $probe.FirstLine
            break
          }
        }
      }
    }
    if (-not $hostNode) {
      foreach ($ext in @('.exe', '.com')) {
        $cand = Join-Path $dir "node$ext"
        if (Test-Path -LiteralPath $cand -PathType Leaf) {
          if (Test-NodeSupported -NodeExe $cand) {
            $hostNode = $cand
            break
          } elseif (-not $skippedNode) {
            $nProbe = Invoke-SafeNativeCapture -ExePath $cand -Arguments @('-v')
            $nver = if ($nProbe.FirstLine) { $nProbe.FirstLine } else { 'unknown' }
            $skippedNode = "$cand ($nver)"
          }
        }
      }
    }
    if (-not $hostNpm) {
      foreach ($ext in @('.exe', '.com', '.cmd', '.bat')) {
        $cand = Join-Path $dir "npm$ext"
        if (Test-Path -LiteralPath $cand -PathType Leaf) {
          $hostNpm = $cand
          break
        }
      }
    }
  }

  $privateBun = ''
  $privateBunVer = ''
  $privCand = Join-Path $RuntimeDir 'bun.exe'
  if (Test-Path -LiteralPath $privCand -PathType Leaf) {
    $pProbe = Invoke-SafeNativeCapture -ExePath $privCand -Arguments @('--version')
    if ($pProbe.ExitCode -eq 0) {
      $privateBun = $privCand
      $privateBunVer = $pProbe.FirstLine
    }
  }

  $active = ''
  $kind = ''
  if ($hostBun) {
    $active = $hostBun; $kind = 'system-bun'
    [Console]::Out.WriteLine("✓ 检测到系统 Bun: $hostBun ($hostBunVer)")
  } elseif ($hostNode) {
    $active = $hostNode; $kind = 'system-node'
    $nOk = Invoke-SafeNativeCapture -ExePath $hostNode -Arguments @('--version')
    [Console]::Out.WriteLine("✓ 检测到系统 Node: $hostNode ($($nOk.FirstLine))")
  } else {
    if ($skippedNode) {
      [Console]::Out.WriteLine("ℹ 检测到系统 Node 低于最低要求 (>= 22.18.0), 已跳过: $skippedNode")
    }
    if ($privateBun) {
      $active = $privateBun; $kind = 'private-bun'
      [Console]::Out.WriteLine("✓ 检测到已安装的私有隔离 Bun: $privateBun ($privateBunVer)")
    }
  }

  if ($active -and $ExplicitBunUrl) {
    [Console]::Error.WriteLine("警告: 已检测到可用运行时 ($active), 跳过私有 Bun 下载, 未使用 -BunUrl ($ExplicitBunUrl)")
  }

  return @{
    HostBun = $hostBun
    HostNode = $hostNode
    HostNpm = $hostNpm
    PrivateBun = $privateBun
    ActiveRuntime = $active
    ActiveKind = $kind
  }
}

function Select-BunWindowsZip {
  $arch = $env:PROCESSOR_ARCHITECTURE
  if ([System.Environment]::Is64BitOperatingSystem -and $env:PROCESSOR_ARCHITEW6432) {
    $arch = $env:PROCESSOR_ARCHITEW6432
  }
  if ($arch -match 'ARM64|aarch64') {
    return 'bun-windows-aarch64.zip'
  }
  $hasAvx2 = $true
  try {
    $sig = '[DllImport("kernel32.dll")] public static extern bool IsProcessorFeaturePresent(int ProcessorFeature);'
    $type = Add-Type -MemberDefinition $sig -Name 'ClisKernel32Avx2Probe' -Namespace 'ClisInstall' -PassThru -ErrorAction Stop
    # 40 = PF_AVX2_INSTRUCTIONS_AVAILABLE
    $hasAvx2 = [bool]$type::IsProcessorFeaturePresent(40)
  } catch {
    $hasAvx2 = $true
  }
  if ($hasAvx2) {
    return 'bun-windows-x64.zip'
  }
  return 'bun-windows-x64-baseline.zip'
}

function Resolve-BunUrlsFromSpec {
  param([string]$SpecUrl, [string]$DefaultZip)
  if ($SpecUrl.Contains('{file}')) {
    return @{
      ZipName = $DefaultZip
      ZipUrl = $SpecUrl.Replace('{file}', $DefaultZip)
      SumUrl = $SpecUrl.Replace('{file}', 'SHASUMS256.txt')
    }
  }
  $noFrag = ($SpecUrl -split '#', 2)[0]
  $noQuery = ($noFrag -split '\?', 2)[0]
  if ($noQuery -match '\.zip$') {
    $zipName = ($noQuery -split '/')[-1]
    if ($zipName -notmatch '^[A-Za-z0-9._-]+$' -or $zipName -in @('.', '..')) {
      Fail-Install "非法的 Bun 压缩包文件名: $zipName"
    }
    $slashIdx = $noQuery.LastIndexOf('/')
    $parentBase = if ($slashIdx -gt 0) { $noQuery.Substring(0, $slashIdx) } else { $noQuery }
    return @{
      ZipName = $zipName
      ZipUrl = $SpecUrl
      SumUrl = "$parentBase/SHASUMS256.txt"
    }
  }
  $base = $SpecUrl.TrimEnd('/')
  return @{
    ZipName = $DefaultZip
    ZipUrl = "$base/$DefaultZip"
    SumUrl = "$base/SHASUMS256.txt"
  }
}

function Find-ShaSumEntry {
  param([string]$SumText, [string]$ZipName)
  foreach ($line in ($SumText -split "`r?`n")) {
    if ($line -match '^\s*([0-9a-fA-F]{64})\s+(\./)?(.+?)\s*$') {
      if ($Matches[3] -eq $ZipName) {
        return $Matches[1].ToLowerInvariant()
      }
    }
  }
  return ''
}

function Get-FinalResponseUri {
  param($Response)
  if ($null -eq $Response) { return $null }
  try {
    if ($Response.BaseResponse -and $Response.BaseResponse.ResponseUri) {
      return $Response.BaseResponse.ResponseUri
    }
  } catch {}
  try {
    if ($Response.BaseResponse -and $Response.BaseResponse.RequestMessage -and $Response.BaseResponse.RequestMessage.RequestUri) {
      return $Response.BaseResponse.RequestMessage.RequestUri
    }
  } catch {}
  return $null
}

function Invoke-SafeHttpRequest {
  param(
    [string]$Uri,
    [string]$OutFile = '',
    [hashtable]$Headers = @{},
    [int]$TimeoutSec = 180,
    [int]$MaxRedirects = 5
  )
  $requireHttps = $Uri -like 'https://*'
  $currentUri = $Uri
  for ($hop = 0; $hop -le $MaxRedirects; $hop++) {
    $req = [System.Net.HttpWebRequest]::Create($currentUri)
    $req.Method = 'GET'
    $req.AllowAutoRedirect = $false
    $req.Timeout = $TimeoutSec * 1000
    $req.ReadWriteTimeout = $TimeoutSec * 1000
    $req.UserAgent = 'clis-installer'
    if ([string]::IsNullOrEmpty($OutFile)) {
      $req.AutomaticDecompression = [System.Net.DecompressionMethods]::GZip -bor [System.Net.DecompressionMethods]::Deflate
    }
    foreach ($k in $Headers.Keys) {
      if ($k -ieq 'Accept') {
        $req.Accept = [string]$Headers[$k]
      } else {
        $req.Headers[$k] = [string]$Headers[$k]
      }
    }
    $resp = $req.GetResponse()
    try {
      $code = [int]$resp.StatusCode
      if ($code -in @(301, 302, 303, 307, 308)) {
        $loc = $resp.Headers['Location']
        if ([string]::IsNullOrWhiteSpace($loc)) {
          throw "HTTP $code redirect missing Location header ($currentUri)"
        }
        if ($hop -eq $MaxRedirects) {
          throw "Too many redirects ($MaxRedirects) for $Uri"
        }
        $nextUri = New-Object System.Uri(([System.Uri]$currentUri), $loc)
        if ($nextUri.Scheme -notin @('http', 'https')) {
          throw "Refused redirect to unsupported protocol ($($nextUri.Scheme)): $($nextUri.AbsoluteUri)"
        }
        if ($requireHttps -and $nextUri.Scheme -ne 'https') {
          throw "Refused HTTPS-to-$($nextUri.Scheme) downgrade redirect ($currentUri -> $($nextUri.AbsoluteUri))"
        }
        if ($nextUri.Scheme -eq 'https') { $requireHttps = $true }
        $currentUri = $nextUri.AbsoluteUri
        continue
      }
      if ($OutFile) {
        $inStream = $resp.GetResponseStream()
        $outStream = [System.IO.File]::Create($OutFile)
        try {
          $inStream.CopyTo($outStream)
        } finally {
          $outStream.Dispose()
          $inStream.Dispose()
        }
        return [pscustomobject]@{ StatusCode = $code; FinalUri = $resp.ResponseUri; Content = '' }
      }
      $inStream = $resp.GetResponseStream()
      $reader = New-Object System.IO.StreamReader($inStream, [System.Text.Encoding]::UTF8)
      try {
        $text = $reader.ReadToEnd()
      } finally {
        $reader.Dispose()
        $inStream.Dispose()
      }
      return [pscustomobject]@{ StatusCode = $code; FinalUri = $resp.ResponseUri; Content = $text }
    } finally {
      $resp.Dispose()
    }
  }
  throw "Too many redirects ($MaxRedirects) for $Uri"
}

function Invoke-SafeWebDownload {
  param(
    [string]$Uri,
    [string]$OutFile,
    [int]$TimeoutSec = 180
  )
  try {
    Invoke-SafeHttpRequest -Uri $Uri -OutFile $OutFile -TimeoutSec $TimeoutSec | Out-Null
  } catch {
    if (Test-Path -LiteralPath $OutFile) { Remove-Item -LiteralPath $OutFile -Force -ErrorAction SilentlyContinue }
    throw
  }
}

function Install-PrivateBun {
  param([string]$RuntimeDir, [string]$TmpRoot, [string]$CustomBunUrl, [string]$BunVer, [string]$EnvPrefix)
  $zipName = Select-BunWindowsZip
  $bunUrlVal = if ($CustomBunUrl) { $CustomBunUrl.Trim() } else { '' }

  $dlDir = Join-Path $TmpRoot 'bun-dl'
  New-Item -ItemType Directory -Path $dlDir -Force | Out-Null
  $sumPath = Join-Path $dlDir 'SHASUMS256.txt'
  [Console]::Out.WriteLine("→ 正在下载私有隔离 Bun 运行时 ($zipName)...")

  if ($bunUrlVal) {
    $pair = Resolve-BunUrlsFromSpec -SpecUrl $bunUrlVal -DefaultZip $zipName
    $zipName = $pair.ZipName
    $zipUrl = $pair.ZipUrl
    $sumUrl = $pair.SumUrl
  } else {
    $base = if (-not [string]::IsNullOrWhiteSpace($BunVer)) {
      $cleanV = $BunVer.TrimStart('v')
      "https://github.com/oven-sh/bun/releases/download/bun-v$cleanV"
    } else {
      $latestTag = ''
      try {
        $latResp = Invoke-SafeHttpRequest -Uri 'https://github.com/oven-sh/bun/releases/latest' -TimeoutSec 20
        $latUri = $latResp.FinalUri
        if ($null -ne $latUri -and $latUri.Scheme -eq 'https' -and $latUri.AbsoluteUri -match '^https://github\.com/oven-sh/bun/releases/tag/(bun-v[A-Za-z0-9._-]+)$' -and $Matches[1] -notmatch '\.\.') {
          $latestTag = $Matches[1]
        }
      } catch {}
      if ($latestTag) {
        "https://github.com/oven-sh/bun/releases/download/$latestTag"
      } else {
        'https://github.com/oven-sh/bun/releases/latest/download'
      }
    }
    $zipUrl = "$base/$zipName"
    $sumUrl = "$base/SHASUMS256.txt"
  }

  try {
    [Console]::Out.WriteLine("→ 正在下载私有隔离 Bun 校验清单 ($sumUrl)...")
    Invoke-SafeWebDownload -Uri $sumUrl -OutFile $sumPath -TimeoutSec 30
    $sumText = Get-Content -LiteralPath $sumPath -Raw -Encoding UTF8
    $expectedSha = Find-ShaSumEntry -SumText $sumText -ZipName $zipName
  } catch {
    if (-not $bunUrlVal) {
      [Console]::Error.WriteLine("警告: 若无法直连 github.com，可传 -BunUrl <url> 或设 ${EnvPrefix}_BUN_URL 自定义完整下载地址")
    }
    Fail-Install "下载 Bun 校验清单 SHASUMS256.txt 失败 ($sumUrl): $($_.Exception.Message)"
  }
  if (-not $expectedSha) {
    Fail-Install "SHASUMS256.txt 中未找到 $zipName 的 SHA-256 摘要"
  }

  $zipPath = Join-Path $dlDir $zipName
  try {
    [Console]::Out.WriteLine("→ 正在下载私有隔离 Bun ($zipName): $zipUrl...")
    Invoke-SafeWebDownload -Uri $zipUrl -OutFile $zipPath -TimeoutSec 180
  } catch {
    Fail-Install "下载 $zipName 失败 ($zipUrl): $($_.Exception.Message)"
  }

  $actualSha = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($actualSha -ne $expectedSha) {
    Fail-Install "私有 Bun 下载包 SHA-256 校验失败 (期望: $expectedSha, 实际: $actualSha)"
  }

  [Console]::Out.WriteLine('✓ Bun SHA-256 校验通过, 正在安全预检并解压...')
  $unpackDir = Join-Path $dlDir 'unpacked'
  New-Item -ItemType Directory -Path $unpackDir -Force | Out-Null
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $unpackFull = [System.IO.Path]::GetFullPath($unpackDir)
  if (-not $unpackFull.EndsWith([System.IO.Path]::DirectorySeparatorChar)) {
    $unpackFull += [System.IO.Path]::DirectorySeparatorChar
  }
  $zipArchive = [System.IO.Compression.ZipFile]::OpenRead($zipPath)
  try {
    foreach ($entry in $zipArchive.Entries) {
      $normName = $entry.FullName.Replace('\', '/')
      if ($normName.StartsWith('/') -or ($normName -match '^[A-Za-z]:') -or (($normName -split '/') -contains '..')) {
        Fail-Install "拒绝不安全的 Bun 压缩包路径条目: $($entry.FullName)"
      }
      $unixMode = (($entry.ExternalAttributes -shr 16) -band 0xF000)
      if ($unixMode -eq 0xA000) {
        Fail-Install "拒绝包含符号链接条目的 Bun 压缩包: $($entry.FullName)"
      }
      $destPath = [System.IO.Path]::GetFullPath((Join-Path $unpackDir $entry.FullName))
      if (-not $destPath.StartsWith($unpackFull, [System.StringComparison]::OrdinalIgnoreCase)) {
        Fail-Install "Zip-Slip 拦截: $($entry.FullName)"
      }
    }
    foreach ($entry in $zipArchive.Entries) {
      $destPath = [System.IO.Path]::GetFullPath((Join-Path $unpackDir $entry.FullName))
      if ($entry.FullName.EndsWith('/') -or $entry.FullName.EndsWith('\')) {
        New-Item -ItemType Directory -Path $destPath -Force | Out-Null
        continue
      }
      $parentDir = [System.IO.Path]::GetDirectoryName($destPath)
      if ($parentDir) {
        New-Item -ItemType Directory -Path $parentDir -Force | Out-Null
      }
      [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $destPath, $true)
    }
  } finally {
    $zipArchive.Dispose()
  }
  $reparseHit = Get-ChildItem -LiteralPath $unpackDir -Recurse -Force -ErrorAction SilentlyContinue |
    Where-Object { $_.Attributes -band [System.IO.FileAttributes]::ReparsePoint } |
    Select-Object -First 1
  if ($reparseHit) {
    Remove-Item -LiteralPath $unpackDir -Recurse -Force -ErrorAction SilentlyContinue
    Fail-Install 'Bun 压缩包包含不安全的重解析点/符号链接, 已拒绝安装'
  }
  $bunFound = Get-ChildItem -LiteralPath $unpackDir -Filter 'bun.exe' -Recurse -File | Select-Object -First 1
  if (-not $bunFound) {
    Fail-Install "解压 $zipName 后未找到 bun.exe"
  }

  New-Item -ItemType Directory -Path $RuntimeDir -Force | Out-Null
  $destExe = Join-Path $RuntimeDir 'bun.exe'
  $randId = [Guid]::NewGuid().ToString('N').Substring(0, 8)
  $tmpExe = Join-Path $RuntimeDir "bun.tmp.$randId.exe"
  Copy-Item -LiteralPath $bunFound.FullName -Destination $tmpExe -Force
  Move-Item -LiteralPath $tmpExe -Destination $destExe -Force

  $destProbe = Invoke-SafeNativeCapture -ExePath $destExe -Arguments @('--version')
  if ($destProbe.ExitCode -ne 0) {
    Fail-Install "新安装的私有 Bun 无法正常启动: $destExe"
  }
  [Console]::Out.WriteLine("✓ 私有隔离 Bun 已就绪 (未修改系统全局 PATH): $destExe ($($destProbe.FirstLine))")
  return $destExe
}

function Write-Utf8NoBom {
  param([string]$Path, [string]$Text)
  $enc = New-Object System.Text.UTF8Encoding($false)
  [System.IO.File]::WriteAllText($Path, $Text, $enc)
}

function Write-ExtractScript {
  param([string]$ScriptPath)
  $js = @'
const crypto = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const zlib = require("node:zlib");

const MAX_TGZ_BYTES = 64 * 1024 * 1024;
const MAX_TAR_BYTES = 256 * 1024 * 1024;
const MAX_ENTRIES = 20000;

const [tgzPath, destDir, expectedPkg, entryFile, distFile] = process.argv.slice(2);
const integrity = (process.env.CLIS_EXTRACT_INTEGRITY || "").trim();
const shasum = (process.env.CLIS_EXTRACT_SHASUM || "").trim();
const expectedSha256 = (process.env.CLIS_EXTRACT_SHA256 || "").trim();
const requireDigest = process.env.CLIS_EXTRACT_REQUIRE_DIGEST === "1";
if (requireDigest && !integrity && !shasum) {
  console.error("Missing required registry integrity digest; aborted");
  process.exit(3);
}
const st = fs.statSync(tgzPath);
if (st.size > MAX_TGZ_BYTES) {
  console.error("Tarball exceeds 64 MiB safety limit (" + st.size + " bytes)");
  process.exit(3);
}
const bytes = fs.readFileSync(tgzPath);

if (expectedSha256) {
  if (!/^[0-9a-fA-F]{64}$/.test(expectedSha256)) {
    console.error("Tarball sha256 integrity check failed");
    process.exit(3);
  }
  const exp = Buffer.from(expectedSha256, "hex");
  const act = crypto.createHash("sha256").update(bytes).digest();
  if (exp.length !== act.length || !crypto.timingSafeEqual(exp, act)) {
    console.error("Tarball sha256 integrity check failed");
    process.exit(3);
  }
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
      console.error("Tarball " + lastIntegrityAlgo + " integrity check failed");
      process.exit(3);
    }
  }
  if (!verified && shasum) {
    if (!/^[0-9a-fA-F]{40}$/.test(shasum)) {
      console.error("Tarball shasum check failed");
      process.exit(3);
    }
    const exp = Buffer.from(shasum, "hex");
    const act = crypto.createHash("sha1").update(bytes).digest();
    if (exp.length === act.length && crypto.timingSafeEqual(exp, act)) {
      verified = true;
    } else {
      console.error("Tarball shasum check failed");
      process.exit(3);
    }
  }
  if (!verified) {
    console.error("Missing verifiable integrity digest; aborted");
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
  try { fs.chmodSync(target, hasX ? 0o755 : 0o644); } catch {}
}

const pkgPath = path.join(absRoot, "package.json");
if (!fs.existsSync(pkgPath)) throw new Error("Missing package.json in tarball");
const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
if (pkg.name !== expectedPkg) {
  throw new Error("Package name mismatch: expected " + expectedPkg + ", got " + String(pkg.name));
}
const distTarget = path.join(absRoot, "dist", distFile);
if (
  !fs.existsSync(path.join(absRoot, "bin", entryFile)) ||
  !fs.existsSync(path.join(absRoot, "bin", "bunfig.toml")) ||
  !fs.existsSync(distTarget)
) {
  throw new Error("Incomplete CLI package archive (missing bin/" + entryFile + ", bin/bunfig.toml, or dist/" + distFile + ")");
}
const manifestPath = path.join(absRoot, "dist", "manifest.json");
if (!fs.existsSync(manifestPath)) {
  throw new Error("Missing required dist/manifest.json in tarball");
}
const manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
if (!manifest || manifest.schemaVersion !== 1 || typeof manifest.cliSha256 !== "string") {
  throw new Error("Invalid dist/manifest.json schema");
}
const actualCliSha = crypto.createHash("sha256").update(fs.readFileSync(distTarget)).digest("hex");
if (actualCliSha !== manifest.cliSha256) {
  throw new Error("Artifact SHA-256 mismatch with dist/manifest.json");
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
    throw new Error("Invalid dependencies field in package.json");
  }
  for (const [depName, depSpec] of Object.entries(pkg.dependencies)) {
    if (!SAFE_PKG_NAME_RE.test(depName) || depName.split("/").some((s) => s === "." || s === "..")) {
      throw new Error("Refusing invalid dependency name: " + String(depName));
    }
    if (!isSafeRegistrySpec(depSpec)) {
      throw new Error("Refusing non-registry or unsafe dependency specifier: " + depName + "@" + String(depSpec));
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
'@
  Write-Utf8NoBom -Path $ScriptPath -Text $js
}

function Write-WindowsCmdShim {
  param(
    [string]$DataDir = '',
    [string]$BinDir,
    [string]$BinPath,
    [string]$AppDir,
    [string]$RuntimeDir,
    [string]$EntryFile,
    [string]$BinName,
    [string]$PinnedRuntime = '',
    [string]$PinnedKind = ''
  )
  foreach ($unsafeCandidate in @($AppDir, $RuntimeDir, $BinPath, $PinnedRuntime)) {
    if ($unsafeCandidate -match '[\r\n"%!;]') {
      Fail-Install "垫片路径不可包含引号、分号、百分号、感叹号或换行符: $unsafeCandidate"
    }
  }
  $isColocated = $false
  if (-not [string]::IsNullOrWhiteSpace($DataDir)) {
    $normBin = ([System.IO.Path]::GetFullPath($BinDir)).TrimEnd('\', '/').ToLowerInvariant()
    $normDefaultBin = ([System.IO.Path]::GetFullPath((Join-Path $DataDir 'bin'))).TrimEnd('\', '/').ToLowerInvariant()
    $isColocated = ($normBin -eq $normDefaultBin)
  }
  $toolKey = Split-Path -Path $AppDir -Leaf
  $appDirExpr = if ($isColocated -and $toolKey -match '^[A-Za-z0-9._-]+$') { "%~dp0..\apps\$toolKey" } else { $AppDir }
  $privateBunExpr = if ($isColocated) { '%~dp0..\runtime\bun.exe' } else { "$RuntimeDir\bun.exe" }
  $effectivePinnedRuntime = if ($PinnedRuntime -match '[^\x00-\x7F]') { '' } else { $PinnedRuntime }
  $effectivePinnedKind = if ([string]::IsNullOrEmpty($effectivePinnedRuntime)) { '' } else { $PinnedKind }
  $needsUtf8Cp = ($appDirExpr -match '[^\x00-\x7F]') -or ($privateBunExpr -match '[^\x00-\x7F]')
  New-Item -ItemType Directory -Path $BinDir -Force | Out-Null
  $cpPrologue = if ($needsUtf8Cp) {
@'
if defined SystemRoot (set "CLIS_CHCP=%SystemRoot%\System32\chcp.com") else (set "CLIS_CHCP=C:\Windows\System32\chcp.com")
set "CLIS_ORIG_CP="
if exist "%CLIS_CHCP%" for /f "usebackq tokens=2 delims=:" %%C in (`""%CLIS_CHCP%""`) do for /f "tokens=1 delims=. " %%N in ("%%C") do set "CLIS_ORIG_CP=%%N"
if defined CLIS_ORIG_CP for /f "delims=0123456789" %%X in ("0%CLIS_ORIG_CP%") do set "CLIS_ORIG_CP="
if exist "%CLIS_CHCP%" "%CLIS_CHCP%" 65001 >nul 2>nul

'@
  } else {
    ''
  }
  $cpRestoreExit = if ($needsUtf8Cp) {
@'
:exit_with_rc
set "CLIS_RC=%~1"
if defined CLIS_ORIG_CP if exist "%CLIS_CHCP%" "%CLIS_CHCP%" %CLIS_ORIG_CP% >nul 2>nul
exit /b %CLIS_RC%
'@
  } else {
    ''
  }
  $exitErr1 = if ($needsUtf8Cp) { 'goto :fail_one' } else { 'exit /b 1' }
  $exitCurrent = if ($needsUtf8Cp) { 'call :exit_with_rc %ERRORLEVEL%' } else { 'exit /b %ERRORLEVEL%' }
  $failOneLabel = if ($needsUtf8Cp) {
@"

:fail_one
call :exit_with_rc 1
exit /b 1

$cpRestoreExit
"@
  } else {
    ''
  }
  $cmdBody = @"
@echo off
setlocal EnableExtensions
set "ERRORLEVEL="
$cpPrologue
set "CLIS_APP_DIR=$appDirExpr"
set "CLIS_ENTRY=%CLIS_APP_DIR%\bin\$EntryFile"
set "CLIS_BUNFIG=%CLIS_APP_DIR%\bin\bunfig.toml"
set "CLIS_PRIVATE_BUN=$privateBunExpr"
set "CLIS_PINNED_RUNTIME=$effectivePinnedRuntime"
set "CLIS_PINNED_KIND=$effectivePinnedKind"

if not exist "%CLIS_ENTRY%" >&2 echo ${BinName}: entry not found ^("%CLIS_ENTRY%"^). Please re-run installer.
if not exist "%CLIS_ENTRY%" $exitErr1

if not exist "%CLIS_BUNFIG%" >&2 echo ${BinName}: isolated bunfig missing ^("%CLIS_BUNFIG%"^). Refusing to run.
if not exist "%CLIS_BUNFIG%" $exitErr1

set "CLIS_ENTRY_ARGV1=%~f0"

rem Fast path: pinned runtime from install time avoids per-call version probe subprocess
rem Flat single-line ifs + goto avoid cmd.exe compound-block %ERRORLEVEL% early expansion
set "CLIS_RUN="
if defined CLIS_PINNED_RUNTIME if exist "%CLIS_PINNED_RUNTIME%" set "CLIS_RUN=%CLIS_PINNED_RUNTIME%"
if defined CLIS_RUN if "%CLIS_PINNED_KIND%"=="system-node" goto :run_node
if defined CLIS_RUN goto :run_bun

set "CLIS_SYS_BUN="
for %%I in (bun.exe bun.com) do if not defined CLIS_SYS_BUN set "CLIS_SYS_BUN=%%~`$PATH:I"
if not defined CLIS_SYS_BUN goto :try_node
set "CLIS_PROBE_BIN=%CLIS_SYS_BUN%"
call :probe_bun
if errorlevel 1 goto :try_node
set "CLIS_RUN=%CLIS_SYS_BUN%"
goto :run_bun

:try_node
set "CLIS_SYS_NODE="
for %%I in (node.exe node.com) do if not defined CLIS_SYS_NODE set "CLIS_SYS_NODE=%%~`$PATH:I"
if not defined CLIS_SYS_NODE goto :try_private
set "CLIS_PROBE_BIN=%CLIS_SYS_NODE%"
call :probe_node
if errorlevel 1 goto :try_private
set "CLIS_RUN=%CLIS_SYS_NODE%"
goto :run_node

:try_private
if not exist "%CLIS_PRIVATE_BUN%" goto :no_runtime
set "CLIS_PROBE_BIN=%CLIS_PRIVATE_BUN%"
call :probe_bun
if errorlevel 1 goto :no_runtime
set "CLIS_RUN=%CLIS_PRIVATE_BUN%"
goto :run_bun

:run_bun
set "BUN_OPTIONS="
set "BUN_INSPECT_PRELOAD="
set "CLIS_BUN_ISOLATED=1"
"%CLIS_RUN%" "--config=%CLIS_BUNFIG%" --no-env-file "%CLIS_ENTRY%" -- %*
$exitCurrent
exit /b %ERRORLEVEL%

:run_node
"%CLIS_RUN%" "%CLIS_ENTRY%" %*
$exitCurrent
exit /b %ERRORLEVEL%

:no_runtime
>&2 echo ${BinName}: requires bun or node ^(^>= 22.18.0^); private Bun missing ^("%CLIS_PRIVATE_BUN%"^).
$exitErr1
$failOneLabel

:probe_bun
setlocal
set "ERRORLEVEL="
set "BUN_OPTIONS="
set "BUN_INSPECT_PRELOAD="
"%CLIS_PROBE_BIN%" --version >nul 2>nul
set "CLIS_PROBE_RC=%ERRORLEVEL%"
if not "%CLIS_PROBE_RC%"=="0" set "CLIS_PROBE_RC=1"
endlocal & exit /b %CLIS_PROBE_RC%

:probe_node
setlocal
set "ERRORLEVEL="
set "NODE_OPTIONS="
"%CLIS_PROBE_BIN%" -e "var p=process.versions.node.split('.');var a=parseInt(p[0],10),b=parseInt(p[1],10);process.exit((a>22||(a===22&&b>=18))?0:1)" >nul 2>nul
set "CLIS_PROBE_RC=%ERRORLEVEL%"
if not "%CLIS_PROBE_RC%"=="0" set "CLIS_PROBE_RC=1"
endlocal & exit /b %CLIS_PROBE_RC%
"@
  $crlf = ($cmdBody -replace "`r?`n", "`r`n")
  $shimRand = [Guid]::NewGuid().ToString('N').Substring(0, 8)
  $tmpShim = "$BinPath.tmp.$shimRand.cmd"
  Write-Utf8NoBom -Path $tmpShim -Text $crlf
  Move-Item -LiteralPath $tmpShim -Destination $BinPath -Force
}

function Add-ToUserPathIfNeeded {
  param([string]$BinDir, [bool]$SkipPathModify)
  if ($SkipPathModify) { return $false }
  $normalizedTarget = $BinDir.TrimEnd('\', '/').ToLowerInvariant()
  $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
  $existing = @()
  if ($userPath) {
    $existing = $userPath -split ';' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
  }
  foreach ($item in $existing) {
    if ($item.Trim().Trim('"').TrimEnd('\', '/').ToLowerInvariant() -eq $normalizedTarget) {
      return $false
    }
  }
  $newUserPath = if ($existing.Count -gt 0) { "$BinDir;" + ($existing -join ';') } else { $BinDir }
  [Environment]::SetEnvironmentVariable('Path', $newUserPath, 'User')

  $procPath = [Environment]::GetEnvironmentVariable('PATH')
  if ($procPath) {
    $env:PATH = "$BinDir;$procPath"
  } else {
    $env:PATH = $BinDir
  }
  return $true
}

function Invoke-ClisInstall {
  if ($Help) {
    Write-Help
    exit 0
  }

  try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 -bor [Net.ServicePointManager]::SecurityProtocol
  } catch {}

  $boundChecks = @(
    @{ Key = 'Tool'; Flag = '-Tool'; Val = $Tool },
    @{ Key = 'Version'; Flag = '-Version'; Val = $Version },
    @{ Key = 'InstallerUrl'; Flag = '-InstallerUrl'; Val = $InstallerUrl },
    @{ Key = 'BunUrl'; Flag = '-BunUrl'; Val = $BunUrl },
    @{ Key = 'Registry'; Flag = '-Registry'; Val = $Registry },
    @{ Key = 'FromTarball'; Flag = '-FromTarball'; Val = $FromTarball },
    @{ Key = 'TarballSha256'; Flag = '-TarballSha256'; Val = $TarballSha256 },
    @{ Key = 'DataDir'; Flag = '-DataDir'; Val = $DataDir },
    @{ Key = 'BinDir'; Flag = '-BinDir'; Val = $BinDir },
    @{ Key = 'Lang'; Flag = '-Lang'; Val = $Lang }
  )
  foreach ($bc in $boundChecks) {
    if ($script:BoundParams.ContainsKey($bc.Key) -and [string]::IsNullOrWhiteSpace($bc.Val)) {
      Fail-Install "$($bc.Flag) 参数值不能为空"
    }
  }

  $hintUrl = if (-not [string]::IsNullOrWhiteSpace($InstallerUrl)) { $InstallerUrl.Trim() } else { 'https://raw.githubusercontent.com/iyowei/clis/main/install.ps1' }
  $chosenTool = Prompt-ToolIfNeeded -CurrentTool $Tool -ScriptUrl $hintUrl -AutoYes:$Yes
  $spec = Resolve-ToolSpec -RawTool $chosenTool
  $prefix = $spec.EnvPrefix

  if ($spec.OnlyOs -ne 'all') {
    Fail-Install "$($spec.PackageName) ($($spec.BinName)) 仅支持 macOS (需访问 AppleSMC 传感器与风扇硬件接口), Windows 不受支持。"
  }

  if ($Uninstall) {
    if ((-not [string]::IsNullOrWhiteSpace($Version)) -or (-not [string]::IsNullOrWhiteSpace($FromTarball)) -or (-not [string]::IsNullOrWhiteSpace($TarballSha256)) -or (-not [string]::IsNullOrWhiteSpace($BunUrl)) -or (-not [string]::IsNullOrWhiteSpace($Registry))) {
      Fail-Install '参数冲突: -Uninstall 仅用于卸载, 不能与 -Version / -FromTarball / -TarballSha256 / -BunUrl / -Registry 同时使用'
    }
  } else {
    $tarballSha256Val = ''
    if (-not [string]::IsNullOrWhiteSpace($TarballSha256)) {
      if ([string]::IsNullOrWhiteSpace($FromTarball)) {
        Fail-Install '参数冲突: -TarballSha256 仅可配合 -FromTarball 使用'
      }
      $tarballSha256Val = $TarballSha256.Trim().ToLowerInvariant()
      if ($tarballSha256Val -notmatch '^[0-9a-f]{64}$') {
        Fail-Install '非法的 -TarballSha256 摘要 (须为 64 位十六进制 SHA-256)'
      }
    }
    $envInstaller = Get-ToolEnv -EnvPrefix $prefix -Suffix 'INSTALLER_URL'
    $scriptUrlVal = if (-not [string]::IsNullOrWhiteSpace($InstallerUrl)) { $InstallerUrl.Trim() } elseif ($envInstaller) { $envInstaller } else { 'https://raw.githubusercontent.com/iyowei/clis/main/install.ps1' }
    Assert-HttpUrl -FlagName '-InstallerUrl' -UrlValue $scriptUrlVal
    if ((-not [string]::IsNullOrWhiteSpace($InstallerUrl)) -and ($env:CLIS_INVOKED_BY_WRAPPER -ne '1')) {
      [Console]::Error.WriteLine("警告: 当前已在主安装脚本内运行, -InstallerUrl ($scriptUrlVal) 仅在通过包入口脚本拉取主脚本时生效")
    }

    $envBunUrl = Get-ToolEnv -EnvPrefix $prefix -Suffix 'BUN_URL'
    $bunUrlVal = if (-not [string]::IsNullOrWhiteSpace($BunUrl)) { $BunUrl.Trim() } else { $envBunUrl }
    Assert-HttpUrl -FlagName '-BunUrl' -UrlValue $bunUrlVal

    $bunVersionVal = Get-ToolEnv -EnvPrefix $prefix -Suffix 'BUN_VERSION'

    $envVer = Get-ToolEnv -EnvPrefix $prefix -Suffix 'VERSION'
    if (-not [string]::IsNullOrWhiteSpace($FromTarball)) {
      if (-not [string]::IsNullOrWhiteSpace($Version)) {
        Fail-Install '参数冲突: -FromTarball 与 -Version 不能同时指定 (压缩包内版本已由 package.json 决定)'
      }
      if ($envVer) {
        [Console]::Error.WriteLine("警告: 已指定 -FromTarball, 将以压缩包内版本为准, 忽略环境变量 ${prefix}_VERSION=$envVer")
      }
      $resolvedVersion = 'tarball'
    } else {
      $resolvedVersion = if (-not [string]::IsNullOrWhiteSpace($Version)) { $Version.Trim() } elseif ($envVer) { $envVer } else { 'latest' }
      if ($resolvedVersion -notmatch '^[A-Za-z0-9._+-]+$') {
        Fail-Install "非法的版本号或 dist-tag: $resolvedVersion"
      }
    }

    $defaultRegistry = 'https://registry.npmjs.org'
    $envRegistry = Get-ToolEnv -EnvPrefix $prefix -Suffix 'REGISTRY'
    $userRegistryVal = if (-not [string]::IsNullOrWhiteSpace($Registry)) { $Registry.Trim() } else { $envRegistry }
    $userSetRegistry = -not [string]::IsNullOrWhiteSpace($userRegistryVal)
    $rawRegistry = if ($userSetRegistry) { $userRegistryVal } else { $defaultRegistry }
    $rawRegistry = $rawRegistry.TrimEnd('/')
    Assert-HttpUrl -FlagName '-Registry' -UrlValue $rawRegistry
    if ($rawRegistry -match '[\x00-\x1f\x7f\s"''`$@?#;|&<>\\!%^()]') {
      Fail-Install "非法的 registry 地址: $rawRegistry"
    }

    $fromTarballIsUrl = $false
    if (-not [string]::IsNullOrWhiteSpace($FromTarball)) {
      if ($FromTarball -match '^https?://') {
        Assert-HttpUrl -FlagName '-FromTarball' -UrlValue $FromTarball
        $fromTarballIsUrl = $true
        if ($FromTarball -match '^http://' -and $FromTarball -notmatch '^http://(127\.0\.0\.1|localhost|\[::1\])(?::|/|$)') {
          [Console]::Error.WriteLine("警告: 正在通过非加密 HTTP 下载远程压缩包且无注册表完整性摘要, 请确认网络链路可信: $FromTarball")
        }
      } elseif (-not (Test-Path -LiteralPath $FromTarball -PathType Leaf)) {
        Fail-Install "指定的本地 tarball 不存在: $FromTarball"
      }
      if ([string]::IsNullOrWhiteSpace($tarballSha256Val)) {
        [Console]::Error.WriteLine('警告: 未提供 -TarballSha256, 仅校验压缩包内自携清单 (不校验外层 tarball 来源摘要)')
      }
    }
  }

  $envDataDir = Get-ToolEnv -EnvPrefix $prefix -Suffix 'INSTALL_HOME' -Raw
  $resolvedDataDir = if ($script:BoundParams.ContainsKey('DataDir')) { $DataDir } else { $envDataDir }
  $envBinDir = Get-ToolEnv -EnvPrefix $prefix -Suffix 'BIN_DIR' -Raw
  $resolvedBinDir = if ($script:BoundParams.ContainsKey('BinDir')) { $BinDir } else { $envBinDir }
  $envNoPath = Get-ToolEnv -EnvPrefix $prefix -Suffix 'NO_MODIFY_PATH'

  $localAppData = $env:LOCALAPPDATA
  if ([string]::IsNullOrWhiteSpace($localAppData)) {
    $localAppData = [Environment]::GetFolderPath('LocalApplicationData')
  }
  if ([string]::IsNullOrWhiteSpace($localAppData)) {
    $homeDir = if ($env:USERPROFILE) { $env:USERPROFILE } else { $HOME }
    $localAppData = Join-Path $homeDir 'AppData\Local'
  }

  if ($null -eq $resolvedDataDir -or $resolvedDataDir -eq '') {
    $DataDir = Join-Path $localAppData 'clis'
  } else {
    $DataDir = $resolvedDataDir
  }
  if ($null -eq $resolvedBinDir -or $resolvedBinDir -eq '') {
    $BinDir = Join-Path $DataDir 'bin'
  } else {
    $BinDir = $resolvedBinDir
  }
  $assertSafeRawWinPath = {
    param([string]$RawPath, [string]$Label)
    if ([string]::IsNullOrWhiteSpace($RawPath) -or $RawPath -ne $RawPath.Trim()) {
      Fail-Install "${Label}不能为空或包含首尾空白: $RawPath"
    }
    if ($RawPath -match '[\x00-\x1f\x7f]') {
      Fail-Install "${Label}禁止包含控制字符: $RawPath"
    }
    if ($RawPath -match '[*?]') {
      Fail-Install "${Label}禁止包含通配符 * 或 ?: $RawPath"
    }
    if ($RawPath -match '^[A-Za-z]:(?![\\/])') {
      Fail-Install "${Label}禁止使用盘符相对路径: $RawPath"
    }
    if ($RawPath -match '[\\/]{2,}') {
      Fail-Install "${Label}禁止包含双斜杠、设备前缀或 UNC 路径: $RawPath"
    }
    if ($RawPath -match '(?:^|[\\/])\.\.?(?:[\\/]|$)') {
      Fail-Install "${Label}禁止包含 . 或 .. 路径段: $RawPath"
    }
    foreach ($seg in ($RawPath -split '[\\/]+')) {
      if ($seg -eq '' -or $seg -match '^[A-Za-z]:$') { continue }
      if ($seg -match '[.\s]+$') {
        Fail-Install "${Label}禁止包含以点号或空白结尾的 NTFS 路径段: $RawPath"
      }
    }
  }
  $resolveFileSystemPath = {
    param([string]$RawPath)
    try {
      $prov = $null
      $drv = $null
      $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($RawPath, [ref]$prov, [ref]$drv)
      if ($null -eq $prov -or $prov.Name -ne 'FileSystem' -or $full -notmatch '^[A-Za-z]:[/\\]') {
        Fail-Install "安装或命令目录必须位于本地文件系统: $RawPath"
      }
      return $full
    } catch {
      Fail-Install "无法解析本地文件系统路径 ($RawPath): $($_.Exception.Message)"
    }
  }
  & $assertSafeRawWinPath $DataDir '安装目录路径'
  & $assertSafeRawWinPath $BinDir '命令目录路径'
  $DataDir = & $resolveFileSystemPath $DataDir
  $BinDir = & $resolveFileSystemPath $BinDir
  & $assertSafeRawWinPath $DataDir '解析后的安装目录路径'
  & $assertSafeRawWinPath $BinDir '解析后的命令目录路径'
  $RuntimeDir = Join-Path $DataDir 'runtime'
  $AppsDir = Join-Path $DataDir 'apps'
  $AppDir = Join-Path $AppsDir $spec.BinName
  $BinPath = if ($spec.Runtime -eq 'native-binary') {
    Join-Path $BinDir "$($spec.BinName).exe"
  } else {
    Join-Path $BinDir "$($spec.BinName).cmd"
  }

  $assertNoAncestorReparse = {
    param([string]$TargetPath)
    if ([string]::IsNullOrWhiteSpace($TargetPath)) { return }
    $cur = [System.IO.Path]::GetFullPath($TargetPath)
    while ($cur) {
      $ci = $null
      try {
        $ci = Get-Item -LiteralPath $cur -Force -ErrorAction Stop
      } catch [System.Management.Automation.ItemNotFoundException] {
        $ci = $null
      } catch {
        Fail-Install "无法核验卸载路径属性 (fail-closed): $cur ($($_.Exception.Message))"
      }
      if ($null -ne $ci -and ($ci.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
        Fail-Install "拒绝经由符号链接或联接点执行卸载清理: $cur"
      }
      $parent = Split-Path -Path $cur -Parent
      if (-not $parent -or $parent -eq $cur) { break }
      $cur = $parent
    }
  }
  $removeDirSafeNoReparse = {
    param([string]$DirPath)
    if (-not (Test-Path -LiteralPath $DirPath -PathType Container)) { return $false }
    try {
      $di = Get-Item -LiteralPath $DirPath -Force -ErrorAction Stop
    } catch {
      Fail-Install "无法核验待删目录属性 (fail-closed): $DirPath ($($_.Exception.Message))"
    }
    if ($null -ne $di -and ($di.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
      Fail-Install "拒绝递归删除符号链接或联接点目录: $DirPath"
    }
    $queue = New-Object 'System.Collections.Generic.Queue[string]'
    $queue.Enqueue($DirPath)
    while ($queue.Count -gt 0) {
      $node = $queue.Dequeue()
      try {
        $children = @(Get-ChildItem -LiteralPath $node -Force -ErrorAction Stop)
      } catch {
        Fail-Install "无法安全遍历待删目录 (fail-closed): $node ($($_.Exception.Message))"
      }
      foreach ($entry in $children) {
        if ($entry.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
          Fail-Install "拒绝递归删除含嵌套符号链接或联接点的目录: $($entry.FullName)"
        }
        if ($entry.PSIsContainer) {
          $queue.Enqueue($entry.FullName)
        }
      }
    }
    Remove-Item -LiteralPath $DirPath -Recurse -Force -ErrorAction Stop
    return $true
  }
  $expandWinPath = {
    param([string]$TargetPath, [bool]$FailClosedOnShortName = $false)
    $current = [System.IO.Path]::GetFullPath($TargetPath)
    $hops = 0
    while ($hops -lt 40) {
      $restarted = $false
      $parts = $current -split '[\\/]+'
      if ($parts.Count -lt 2 -or $parts[0] -notmatch '^[A-Za-z]:$') {
        return $current
      }
      $acc = "$($parts[0])\"
      for ($pi = 1; $pi -lt $parts.Count; $pi++) {
        $seg = $parts[$pi]
        if ([string]::IsNullOrWhiteSpace($seg)) { continue }
        if ($seg -match '~\d+(?:\.[^/\\]+)?$') {
          if (Test-Path -LiteralPath $acc -PathType Container) {
            try {
              $hit = Get-ChildItem -LiteralPath $acc -Force -Filter $seg -ErrorAction Stop | Select-Object -First 1
              if ($null -ne $hit) {
                $seg = $hit.Name
              } elseif ($FailClosedOnShortName -and (Test-Path -LiteralPath (Join-Path $acc $seg))) {
                Fail-Install "无法安全展开 Windows 8.3 短路径段 ($seg): $TargetPath"
              }
            } catch {
              if ($FailClosedOnShortName) {
                Fail-Install "无法列举目录以展开 Windows 8.3 短路径 ($acc): $TargetPath"
              }
            }
          }
        }
        $nextAcc = Join-Path $acc $seg
        try {
          $item = Get-Item -LiteralPath $nextAcc -Force -ErrorAction SilentlyContinue
          if ($null -ne $item -and ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -and $item.Target) {
            $rawTarget = ''
            foreach ($tCand in @($item.Target)) {
              if (-not [string]::IsNullOrWhiteSpace([string]$tCand)) {
                $rawTarget = [string]$tCand
                break
              }
            }
            if ($rawTarget) {
              $cleanTarget = $rawTarget
              if ($cleanTarget -match '^(?:\\\?\?\\|\\\\\?\\)UNC\\(.+)$') {
                $cleanTarget = '\\' + $Matches[1]
              } elseif ($cleanTarget -match '^(?:\\\?\?\\|\\\\\?\\)([A-Za-z]:[/\\].*)$') {
                $cleanTarget = $Matches[1]
              } elseif ($cleanTarget -match '^(?:\\\?\?\\|\\\\\?\\)') {
                if ($FailClosedOnShortName) {
                  Fail-Install "无法安全解析非盘符联接点或挂载卷目标 ($cleanTarget): $TargetPath"
                }
                return $current
              }
              $resolvedTarget = if ($cleanTarget -match '^[A-Za-z]:[/\\]|^\\\\') {
                [System.IO.Path]::GetFullPath($cleanTarget)
              } elseif ($cleanTarget -match '^[/\\](?![/\\])') {
                [System.IO.Path]::GetFullPath("$($parts[0])$cleanTarget")
              } else {
                [System.IO.Path]::GetFullPath((Join-Path $acc $cleanTarget))
              }
              $tailSegs = if ($pi + 1 -lt $parts.Count) {
                @($parts[($pi + 1)..($parts.Count - 1)] | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
              } else {
                @()
              }
              $current = $resolvedTarget
              foreach ($tSeg in $tailSegs) {
                $current = Join-Path $current $tSeg
              }
              $current = [System.IO.Path]::GetFullPath($current)
              $hops++
              $restarted = $true
              break
            }
          }
        } catch {
          if ($FailClosedOnShortName) {
            Fail-Install "无法安全解析路径联接点或符号链接 ($nextAcc): $($_.Exception.Message)"
          }
        }
        $acc = $nextAcc
      }
      if (-not $restarted) {
        return [System.IO.Path]::GetFullPath($acc)
      }
    }
    if ($FailClosedOnShortName) {
      Fail-Install "卸载路径符号链接或联接点层级过深 (可能存在循环): $TargetPath"
    }
    return $current
  }
  $assertSafeUninstallRoot = {
    param([string]$DirPath, [bool]$IsDataRoot)
    if ([string]::IsNullOrWhiteSpace($DirPath)) {
      Fail-Install '卸载目标目录不能为空'
    }
    $norm = ([System.IO.Path]::GetFullPath($DirPath)).Replace('\', '/').TrimEnd('/').ToLowerInvariant()
    $pattern = if ($IsDataRoot) {
      '^(?://|[a-z]:(?:$|/(?:windows|program files(?: \(x86\))?|programdata)(?:/|$)|/users(?:/[^/]+)?$|/[^/]*~\d+(?:\.[^/]+)?(?:/|$)))'
    } else {
      '^(?://|[a-z]:(?:$|/(?:windows|program files(?: \(x86\))?|programdata)(?:/|$)|/users$|/[^/]*~\d+(?:\.[^/]+)?(?:/|$)))'
    }
    if ($norm -match $pattern) {
      Fail-Install "拒绝在系统保留目录、短名根或 UNC 路径执行卸载清理: $DirPath"
    }
    # 展开深层已存在的 NTFS 8.3 短名段 (含带扩展名短名如 ALICES~1.SMI) 与祖先/叶 ReparsePoint,
    # 既保留 GitHub Actions C:\Users\RUNNER~1\AppData\Local\clis 合法安装路径, 又阻断短名/联接点绕过保护
    $expandedWinDir = & $expandWinPath $DirPath $true
    $normExpanded = ($expandedWinDir).Replace('\', '/').TrimEnd('/').ToLowerInvariant()
    if ($normExpanded -match $pattern) {
      Fail-Install "拒绝在系统保留目录、短名路径或 UNC 路径执行卸载清理: $DirPath"
    }
    if ($IsDataRoot) {
      $profileCandidates = @()
      if (Test-Path -Path 'Env:USERPROFILE') {
        $rawProfile = $env:USERPROFILE
        & $assertSafeRawWinPath $rawProfile 'USERPROFILE 环境变量'
        if ($rawProfile -notmatch '^[A-Za-z]:[/\\]') {
          Fail-Install "拒绝在非法 USERPROFILE 环境下执行卸载清理: $rawProfile"
        }
        $profileCandidates += $rawProfile
        if (-not [string]::IsNullOrWhiteSpace($env:HOMEDRIVE) -and -not [string]::IsNullOrWhiteSpace($env:HOMEPATH)) {
          $extraHome = "$($env:HOMEDRIVE)$($env:HOMEPATH)"
          if ($extraHome -match '^[A-Za-z]:[/\\]' -and $extraHome -notmatch '(?:^|[\\/])\.\.?(?:[\\/]|$)') {
            $profileCandidates += $extraHome
          }
        }
      } elseif ((Test-Path -Path 'Env:HOMEDRIVE') -or (Test-Path -Path 'Env:HOMEPATH')) {
        $combinedHome = "$($env:HOMEDRIVE)$($env:HOMEPATH)"
        & $assertSafeRawWinPath $combinedHome 'HOMEDRIVE/HOMEPATH 环境变量'
        if ($combinedHome -notmatch '^[A-Za-z]:[/\\]') {
          Fail-Install "拒绝在非法 HOMEDRIVE/HOMEPATH 环境下执行卸载清理: $combinedHome"
        }
        $profileCandidates += $combinedHome
      }
      # 始终纳入系统权威 UserProfile, 防止外部覆写 USERPROFILE 遮蔽真实非标准家目录
      $sysProfile = [Environment]::GetFolderPath('UserProfile')
      if (-not [string]::IsNullOrWhiteSpace($sysProfile)) {
        $profileCandidates += $sysProfile
      }
      $expandedProfiles = @()
      foreach ($candProfile in $profileCandidates) {
        $expandedProfiles += $candProfile
        $resolvedCand = & $expandWinPath $candProfile $true
        if (-not [string]::IsNullOrWhiteSpace($resolvedCand) -and $resolvedCand -match '^[A-Za-z]:[/\\]') {
          $expandedProfiles += $resolvedCand
        }
      }
      foreach ($candProfile in $expandedProfiles) {
        $normProfile = ([System.IO.Path]::GetFullPath($candProfile)).Replace('\', '/').TrimEnd('/').ToLowerInvariant()
        foreach ($cmpNorm in @($norm, $normExpanded)) {
          if ($cmpNorm -eq $normProfile -or $normProfile.StartsWith("$cmpNorm/")) {
            Fail-Install "拒绝以用户家目录本体或祖先目录作为卸载清理目录: $DirPath"
          }
        }
      }
    }
  }

  & $assertSafeUninstallRoot $DataDir $true
  & $assertSafeUninstallRoot $BinDir $false
  foreach ($guardTarget in @($DataDir, $AppsDir, $AppDir, $RuntimeDir, $BinDir, $BinPath)) {
    & $assertNoAncestorReparse $guardTarget
  }

  if ($Uninstall) {

    $markerFile = Join-Path $AppDir '.clis-install.json'
    $delegatedDone = $false
    if (($spec.Runtime -ne 'native-binary') -and (Test-Path -LiteralPath $BinPath -PathType Leaf) -and (Test-Path -LiteralPath $markerFile -PathType Leaf)) {
      $entryScript = Join-Path $AppDir "bin\$($spec.EntryFile)"
      $bunfigFile = Join-Path $AppDir 'bin\bunfig.toml'
      $unRt = Detect-ExistingRuntime -RuntimeDir $RuntimeDir -ExplicitBunUrl ''
      $savedEntryArgv1 = [Environment]::GetEnvironmentVariable('CLIS_ENTRY_ARGV1', 'Process')
      [Environment]::SetEnvironmentVariable('CLIS_ENTRY_ARGV1', [NullString]::Value, 'Process')
      $savedUnOpts = @{}
      foreach ($optName in @('BUN_OPTIONS', 'BUN_INSPECT_PRELOAD', 'NODE_OPTIONS')) {
        $v = [Environment]::GetEnvironmentVariable($optName, 'Process')
        if ($null -ne $v) {
          $savedUnOpts[$optName] = $v
          [Environment]::SetEnvironmentVariable($optName, [NullString]::Value, 'Process')
        }
      }
      try {
        $unArgs = if ($script:IsEn) { @('uninstall', '--yes', '--lang', 'en') } else { @('uninstall', '--yes', '--lang', 'zh') }
        if ((Test-Path -LiteralPath $entryScript -PathType Leaf) -and $unRt.ActiveRuntime) {
          # 直调运行时跑 uninstall 入口, 避免 cmd.exe 壳在 .cmd 自删后重读批处理触发「找不到文件」误返退出码 1;
          # Bun 路径一律强制传入隔离 bunfig + --no-env-file, 即使旧安装缺失 bin/bunfig.toml 也绝不加载 cwd/bunfig.toml
          if ($unRt.ActiveKind -like '*-bun') {
            $useBunfig = $bunfigFile
            $tempBunfig = ''
            if (-not (Test-Path -LiteralPath $useBunfig -PathType Leaf)) {
              $tempBunfig = Join-Path ([System.IO.Path]::GetTempPath()) ("clis-clean-bunfig-" + [Guid]::NewGuid().ToString('N').Substring(0, 8) + '.toml')
              Write-Utf8NoBom -Path $tempBunfig -Text "env = false`npreload = []`n"
              $useBunfig = $tempBunfig
            }
            [Environment]::SetEnvironmentVariable('CLIS_BUN_ISOLATED', '1', 'Process')
            try {
              & $unRt.ActiveRuntime "--config=$useBunfig" --no-env-file $entryScript @unArgs
            } finally {
              [Environment]::SetEnvironmentVariable('CLIS_BUN_ISOLATED', [NullString]::Value, 'Process')
              if ($tempBunfig) {
                Remove-Item -LiteralPath $tempBunfig -Force -ErrorAction SilentlyContinue
              }
            }
          } else {
            & $unRt.ActiveRuntime $entryScript @unArgs
          }
        } else {
          & $BinPath @unArgs
        }
      } catch {
        $global:LASTEXITCODE = 1
      } finally {
        foreach ($optName in $savedUnOpts.Keys) {
          [Environment]::SetEnvironmentVariable($optName, $savedUnOpts[$optName], 'Process')
        }
        if ($null -ne $savedEntryArgv1) {
          [Environment]::SetEnvironmentVariable('CLIS_ENTRY_ARGV1', $savedEntryArgv1, 'Process')
        } else {
          [Environment]::SetEnvironmentVariable('CLIS_ENTRY_ARGV1', [NullString]::Value, 'Process')
        }
      }
      if ($LASTEXITCODE -eq 0 -and (-not (Test-Path -LiteralPath $AppDir)) -and (-not (Test-Path -LiteralPath $BinPath))) {
        $delegatedDone = $true
      } else {
        if ($script:IsEn) {
          [Console]::Error.WriteLine("Warning: delegated '$($spec.BinName) uninstall --yes' did not finish cleanup; falling back to direct file removal.")
        } else {
          [Console]::Error.WriteLine("警告: 委托执行 $($spec.BinName) uninstall --yes 未完成清理, 回退为直接清理安装文件。")
        }
      }
    }
    if ($delegatedDone) {
      exit 0
    }

    $removed = $false
    $appFailed = $false
    $appItem = Get-Item -LiteralPath $AppDir -Force -ErrorAction SilentlyContinue
    if ($null -ne $appItem -and $appItem.PSIsContainer) {
      if (& $removeDirSafeNoReparse $AppDir) {
        if ($script:IsEn) { Write-Output "✓ Removed app directory: $AppDir" } else { Write-Output "✓ 已删除应用目录: $AppDir" }
        $removed = $true
      } else {
        $appFailed = $true
      }
    }
    if (-not $appFailed -and (Test-Path -LiteralPath $BinPath -PathType Leaf)) {
      Remove-Item -LiteralPath $BinPath -Force
      if ($script:IsEn) { Write-Output "✓ Removed command shim: $BinPath" } else { Write-Output "✓ 已删除命令入口: $BinPath" }
      $removed = $true
    }
    $shouldCleanRuntime = $false
    if ($removed) {
      if (Test-Path -LiteralPath $AppsDir -PathType Container) {
        try {
          $left = Get-ChildItem -LiteralPath $AppsDir -Force -ErrorAction Stop | Where-Object { -not $_.Name.StartsWith('.') } | Select-Object -First 1
          if (-not $left) {
            if (@(Get-ChildItem -LiteralPath $AppsDir -Force -ErrorAction Stop).Count -eq 0) {
              Remove-Item -LiteralPath $AppsDir -Force -Confirm:$false -ErrorAction SilentlyContinue
              $shouldCleanRuntime = -not (Test-Path -LiteralPath $AppsDir)
            }
          }
        } catch {
          $shouldCleanRuntime = $false
        }
      } else {
        $shouldCleanRuntime = $true
      }
      if ($shouldCleanRuntime -and (Test-Path -LiteralPath $DataDir -PathType Container)) {
        try {
          # 同步巡检 DataDir 根下是否存在并存的旧平铺布局工具, 防回退卸载误删共享私有 Bun 运行时
          $otherFlat = Get-ChildItem -LiteralPath $DataDir -Force -ErrorAction Stop |
            Where-Object {
              (-not $_.Name.StartsWith('.')) -and
              ($_.Name.ToLowerInvariant() -notin @('apps', 'runtime', 'bin'))
            } |
            Select-Object -First 1
          if ($null -ne $otherFlat) {
            $shouldCleanRuntime = $false
          }
        } catch {
          $shouldCleanRuntime = $false
        }
      }
    }
    if ($shouldCleanRuntime -and (Test-Path -LiteralPath $RuntimeDir -PathType Container)) {
      for ($attempt = 0; $attempt -lt 5; $attempt++) {
        try {
          if (& $removeDirSafeNoReparse $RuntimeDir) {
            if ($script:IsEn) { Write-Output "✓ Reclaimed unused private isolated Bun runtime: $RuntimeDir" } else { Write-Output "✓ 已回收不再使用的私有隔离 Bun 运行时: $RuntimeDir" }
          }
          break
        } catch {
          if ($attempt -eq 4) {
            [Console]::Error.WriteLine("警告: 私有运行时暂无法删除 ($RuntimeDir): $($_.Exception.Message)")
          } else {
            Start-Sleep -Milliseconds 150
          }
        }
      }
    }
    if ($shouldCleanRuntime) {
      $normData = ([System.IO.Path]::GetFullPath($DataDir)).TrimEnd('\', '/').ToLowerInvariant()
      $normBin = ([System.IO.Path]::GetFullPath($BinDir)).TrimEnd('\', '/').ToLowerInvariant()
      if ($normBin.StartsWith($normData + '\')) {
        $binDirItem = Get-Item -LiteralPath $BinDir -Force -ErrorAction SilentlyContinue
        if ($null -ne $binDirItem -and $binDirItem.PSIsContainer -and -not ($binDirItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
          if (@(Get-ChildItem -LiteralPath $BinDir -Force -ErrorAction SilentlyContinue).Count -eq 0) {
            Remove-Item -LiteralPath $BinDir -Force -Confirm:$false -ErrorAction SilentlyContinue
          }
        }
      }
      $dataDirItem = Get-Item -LiteralPath $DataDir -Force -ErrorAction SilentlyContinue
      if ($null -ne $dataDirItem -and $dataDirItem.PSIsContainer -and -not ($dataDirItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint)) {
        if (@(Get-ChildItem -LiteralPath $DataDir -Force -ErrorAction SilentlyContinue).Count -eq 0) {
          Remove-Item -LiteralPath $DataDir -Force -Confirm:$false -ErrorAction SilentlyContinue
        }
      }
    }
    if ($appFailed) {
      if ($script:IsEn) { Fail-Install "Failed to remove app directory (keeping command shim for retry): $AppDir" } else { Fail-Install "删除应用目录失败 (保留命令入口便于重试): $AppDir" }
    }
    if (-not $removed) {
      if ($script:IsEn) { Write-Output "$($spec.BinName) is not installed via the installer script at $AppDir / $BinPath" } else { Write-Output "$($spec.BinName) 尚未通过一键脚本安装在 $AppDir / $BinPath" }
    } else {
      if ($script:IsEn) { Write-Output "Done: $($spec.PackageName) ($($spec.BinName)) has been uninstalled." } else { Write-Output "完成: $($spec.PackageName) ($($spec.BinName)) 已卸载。" }
    }
    exit 0
  }

  if ($DataDir -match '[\r\n"%!;]' -or $BinDir -match '[\r\n"%!;]') {
    Fail-Install "安装目录路径不可包含引号、分号、百分号、感叹号或换行符: $DataDir"
  }

  $tmpRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("clis-install-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
  New-Item -ItemType Directory -Path $tmpRoot -Force | Out-Null
  $stagingShell = ''
  $stagingDir = ''

  try {
    if ($spec.Runtime -eq 'native-binary') {
      if ($script:IsEn) {
        Write-Output "Installing native binary CLI: $($spec.PackageName) ($($spec.BinName))..."
      } else {
        Write-Output "准备安装原生二进制 CLI: $($spec.PackageName) ($($spec.BinName))..."
      }
      if (-not [string]::IsNullOrWhiteSpace($BunUrl)) {
        if ($script:IsEn) {
          [Console]::Error.WriteLine("Warning: native binary tool ($($spec.BinName)) does not require Bun/Node; ignoring -BunUrl")
        } else {
          [Console]::Error.WriteLine("警告: 原生二进制工具 ($($spec.BinName)) 不依赖 Bun/Node 运行时, 已忽略 -BunUrl")
        }
      }
      if (-not [string]::IsNullOrWhiteSpace($Registry)) {
        if ($script:IsEn) {
          [Console]::Error.WriteLine("Warning: native binary tool ($($spec.BinName)) is distributed via GitHub Releases; ignoring -Registry")
        } else {
          [Console]::Error.WriteLine("警告: 原生二进制工具 ($($spec.BinName)) 从 GitHub Releases 分发, 已忽略 -Registry")
        }
      }

      $nativeRepo = 'iyowei/clis'
      $pkgVer = ''
      $zipFile = ''
      if (-not [string]::IsNullOrWhiteSpace($FromTarball)) {
        if ($fromTarballIsUrl) {
          $zipFile = Join-Path $tmpRoot 'native.zip'
          if ($script:IsEn) {
            Write-Output "-> Downloading native archive from URL: $FromTarball..."
          } else {
            Write-Output "→ 正在从自定义直链下载原生压缩包: $FromTarball..."
          }
          try {
            Invoke-SafeWebDownload -Uri $FromTarball -OutFile $zipFile -TimeoutSec 180
          } catch {
            Fail-Install "下载自定义原生压缩包失败 ($FromTarball): $($_.Exception.Message)"
          }
        } else {
          $zipFile = (Get-Item -LiteralPath $FromTarball -ErrorAction Stop).FullName
          if ($script:IsEn) {
            Write-Output "-> Using local offline native archive: $zipFile"
          } else {
            Write-Output "→ 使用本地离线原生压缩包: $zipFile"
          }
        }
        if (-not [string]::IsNullOrWhiteSpace($tarballSha256Val)) {
          $actualSha = (Get-FileHash -LiteralPath $zipFile -Algorithm SHA256).Hash.ToLowerInvariant()
          if ($actualSha -ne $tarballSha256Val) {
            Fail-Install "原生压缩包 SHA-256 校验失败 (期望: $tarballSha256Val, 实际: $actualSha)"
          }
          if ($script:IsEn) {
            Write-Output '✓ Verified native archive SHA-256'
          } else {
            Write-Output '✓ 原生压缩包 SHA-256 校验通过'
          }
        }
      } else {
        $arch = $env:PROCESSOR_ARCHITECTURE
        if ([System.Environment]::Is64BitOperatingSystem -and $env:PROCESSOR_ARCHITEW6432) {
          $arch = $env:PROCESSOR_ARCHITEW6432
        }
        $triple = if ($arch -match 'ARM64|aarch64') { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
        $tag = ''
        $cleanVer = ''
        $relApiOverride = if ($env:CLIS_NATIVE_RELEASES_API_URL) { $env:CLIS_NATIVE_RELEASES_API_URL.Trim() } else { '' }
        if ($relApiOverride) {
          Assert-HttpUrl -FlagName 'CLIS_NATIVE_RELEASES_API_URL' -UrlValue $relApiOverride
        }
        $dlBaseOverride = if ($env:CLIS_NATIVE_RELEASE_DOWNLOAD_BASE) { $env:CLIS_NATIVE_RELEASE_DOWNLOAD_BASE.Trim().TrimEnd('/') } else { '' }
        if ($dlBaseOverride) {
          Assert-HttpUrl -FlagName 'CLIS_NATIVE_RELEASE_DOWNLOAD_BASE' -UrlValue $dlBaseOverride
        }
        if ($resolvedVersion -eq 'latest') {
          $relApi = if ($relApiOverride) { $relApiOverride } else { "https://api.github.com/repos/$nativeRepo/releases?per_page=30" }
          if ($script:IsEn) {
            Write-Output "-> Querying GitHub Releases for latest $($spec.BinName)@v*..."
          } else {
            Write-Output "→ 正在查询 GitHub Releases 最新版本 ($($spec.BinName)@v*)..."
          }
          try {
            $relResp = Invoke-SafeHttpRequest -Uri $relApi -Headers @{ Accept = 'application/vnd.github+json' } -TimeoutSec 20
            $releases = $relResp.Content | ConvertFrom-Json
          } catch {
            Fail-Install "查询 GitHub Releases 失败 ($relApi): $($_.Exception.Message) (可改传 -Version <ver> 或 -FromTarball <path|url>)"
          }
          $tagPrefix = "$($spec.BinName)@v"
          foreach ($rel in @($releases)) {
            if ($null -ne $rel -and -not $rel.draft -and -not $rel.prerelease -and ($rel.tag_name -is [string]) -and $rel.tag_name.StartsWith($tagPrefix)) {
              $tag = $rel.tag_name
              $cleanVer = $tag.Substring($tagPrefix.Length)
              break
            }
          }
          if ([string]::IsNullOrWhiteSpace($tag)) {
            if ($script:IsEn) {
              Fail-Install "No published stable $($spec.BinName)@v* release found on GitHub Releases ($nativeRepo). Use -FromTarball <path|url> or build from source via cargo."
            } else {
              Fail-Install "GitHub Releases ($nativeRepo) 尚未公开发布 $($spec.BinName)@v* 原生二进制。可传 -FromTarball <path|url> 离线安装, 或通过 cargo 源码编译安装。"
            }
          }
        } else {
          $cleanVer = $resolvedVersion
          if ($cleanVer.StartsWith("$($spec.BinName)@")) { $cleanVer = $cleanVer.Substring($spec.BinName.Length + 1) }
          $cleanVer = $cleanVer.TrimStart('v')
          $tag = "$($spec.BinName)@v$cleanVer"
        }
        $pkgVer = $cleanVer
        $assetName = "$($spec.BinName)-$cleanVer-$triple.zip"
        $releaseBase = if ($dlBaseOverride) { "$dlBaseOverride/$tag" } else { "https://github.com/$nativeRepo/releases/download/$tag" }
        $sumUrl = "$releaseBase/SHA256SUMS"
        $assetUrl = "$releaseBase/$assetName"
        $sumPath = Join-Path $tmpRoot 'SHA256SUMS'
        if ($script:IsEn) {
          Write-Output "-> Downloading checksum manifest ($sumUrl)..."
        } else {
          Write-Output "→ 正在下载校验清单 ($sumUrl)..."
        }
        try {
          Invoke-SafeWebDownload -Uri $sumUrl -OutFile $sumPath -TimeoutSec 30
          $sumText = Get-Content -LiteralPath $sumPath -Raw -Encoding UTF8
          $expectedSha = Find-ShaSumEntry -SumText $sumText -ZipName $assetName
        } catch {
          Fail-Install "下载 SHA256SUMS 失败 ($sumUrl): $($_.Exception.Message)"
        }
        if (-not $expectedSha) {
          Fail-Install "SHA256SUMS 中未找到 $assetName 的 SHA-256 摘要"
        }
        $zipFile = Join-Path $tmpRoot 'native.zip'
        if ($script:IsEn) {
          Write-Output "-> Downloading $assetName..."
        } else {
          Write-Output "→ 正在下载 $assetName..."
        }
        try {
          Invoke-SafeWebDownload -Uri $assetUrl -OutFile $zipFile -TimeoutSec 180
        } catch {
          Fail-Install "下载 $assetName 失败 ($assetUrl): $($_.Exception.Message)"
        }
        $actualSha = (Get-FileHash -LiteralPath $zipFile -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actualSha -ne $expectedSha) {
          Fail-Install "原生二进制下载包 SHA-256 校验失败 (期望: $expectedSha, 实际: $actualSha)"
        }
        if ($script:IsEn) {
          Write-Output "✓ Verified $assetName SHA-256"
        } else {
          Write-Output "✓ $assetName SHA-256 校验通过"
        }
      }

      $zipInfo = Get-Item -LiteralPath $zipFile -ErrorAction Stop
      if ($zipInfo.Length -gt 134217728) {
        Fail-Install "原生二进制压缩包体积超出 128 MiB 安全上限 ($($zipInfo.Length) bytes)"
      }

      $unpackDir = Join-Path $tmpRoot 'native-unpacked'
      New-Item -ItemType Directory -Path $unpackDir -Force | Out-Null
      Add-Type -AssemblyName System.IO.Compression.FileSystem
      $unpackFull = [System.IO.Path]::GetFullPath($unpackDir)
      if (-not $unpackFull.EndsWith([System.IO.Path]::DirectorySeparatorChar)) {
        $unpackFull += [System.IO.Path]::DirectorySeparatorChar
      }
      $zipArchive = [System.IO.Compression.ZipFile]::OpenRead($zipFile)
      try {
        if ($zipArchive.Entries.Count -gt 500) {
          Fail-Install "原生二进制压缩包条目数超出 500 安全上限 ($($zipArchive.Entries.Count))"
        }
        [long]$maxUncompressedBytes = 268435456
        [long]$totalDeclared = 0
        [long]$totalActual = 0
        $copyBuf = New-Object byte[] 65536
        foreach ($entry in $zipArchive.Entries) {
          $normName = $entry.FullName.Replace('\', '/')
          if ($normName.StartsWith('/') -or ($normName -match '^[A-Za-z]:') -or (($normName -split '/') -contains '..')) {
            Fail-Install "拒绝不安全的压缩包路径条目: $($entry.FullName)"
          }
          $unixMode = ([int]($entry.ExternalAttributes -shr 16)) -band 0xF000
          if ($unixMode -eq 0xA000) {
            Fail-Install "拒绝包含符号链接条目的压缩包: $($entry.FullName)"
          }
          $totalDeclared += $entry.Length
          if ($totalDeclared -gt $maxUncompressedBytes) {
            Fail-Install '原生二进制压缩包解压体积超出 256 MiB 安全上限'
          }
          $destPath = [System.IO.Path]::GetFullPath((Join-Path $unpackDir $normName))
          if (-not $destPath.StartsWith($unpackFull, [System.StringComparison]::OrdinalIgnoreCase)) {
            Fail-Install "拦截压缩包 Zip-Slip 路径穿越: $($entry.FullName)"
          }
          if ($normName.EndsWith('/')) {
            New-Item -ItemType Directory -Path $destPath -Force | Out-Null
          } else {
            $parentDir = Split-Path -Path $destPath -Parent
            if (-not [string]::IsNullOrWhiteSpace($parentDir)) {
              New-Item -ItemType Directory -Path $parentDir -Force | Out-Null
            }
            $inStream = $entry.Open()
            $outStream = [System.IO.File]::Create($destPath)
            try {
              while ($true) {
                $nRead = $inStream.Read($copyBuf, 0, $copyBuf.Length)
                if ($nRead -le 0) { break }
                $totalActual += $nRead
                if ($totalActual -gt $maxUncompressedBytes) {
                  Fail-Install '原生二进制压缩包实际解压体积超出 256 MiB 安全上限'
                }
                $outStream.Write($copyBuf, 0, $nRead)
              }
            } finally {
              $outStream.Dispose()
              $inStream.Dispose()
            }
          }
        }
      } finally {
        $zipArchive.Dispose()
      }

      $exeName = "$($spec.BinName).exe"
      $foundExe = Get-ChildItem -LiteralPath $unpackDir -Recurse -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -ieq $exeName } |
        Select-Object -First 1
      if ($null -eq $foundExe) {
        Fail-Install "解压原生压缩包后未找到可执行文件: $exeName"
      }

      New-Item -ItemType Directory -Path $AppsDir -Force | Out-Null
      New-Item -ItemType Directory -Path $BinDir -Force | Out-Null
      $swapId = [Guid]::NewGuid().ToString('N').Substring(0, 8)
      $stagingShell = Join-Path $AppsDir ".staging-$($spec.BinName)-$swapId"
      $stagingDir = Join-Path $stagingShell 'pkg'
      $backupDir = Join-Path $AppsDir ".backup-$($spec.BinName)-$swapId"
      if (Test-Path -LiteralPath $stagingShell) { Remove-Item -LiteralPath $stagingShell -Recurse -Force }
      if (Test-Path -LiteralPath $backupDir) { Remove-Item -LiteralPath $backupDir -Recurse -Force }
      New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null

      $stagedExe = Join-Path $stagingDir $exeName
      Copy-Item -LiteralPath $foundExe.FullName -Destination $stagedExe -Force

      $probe = Invoke-SafeNativeCapture -ExePath $stagedExe -Arguments @('--version')
      if ($probe.ExitCode -ne 0 -or [string]::IsNullOrWhiteSpace($probe.FirstLine)) {
        Remove-Item -LiteralPath $stagingShell -Recurse -Force -ErrorAction SilentlyContinue
        Fail-Install "解压得到的原生二进制无法在本机正常运行: $stagedExe"
      }
      if ([string]::IsNullOrWhiteSpace($pkgVer)) {
        if ($probe.FirstLine -match 'v?(\d+\.\d+\.\d+[A-Za-z0-9._-]*)') {
          $pkgVer = $Matches[1]
        } else {
          $pkgVer = 'tarball'
        }
      }

      $markerObj = [ordered]@{
        schemaVersion = 1
        method = 'script'
        runtime = 'native-binary'
        tool = $spec.Key
        packageName = $spec.PackageName
        dataDir = $DataDir
        appDir = $AppDir
        binPath = $BinPath
        version = $pkgVer
        updatedAt = [DateTime]::UtcNow.ToString('o')
      }
      $markerJson = ($markerObj | ConvertTo-Json -Depth 4) + "`n"
      Write-Utf8NoBom -Path (Join-Path $stagingDir '.clis-install.json') -Text $markerJson

      if (Test-Path -LiteralPath $AppDir) {
        Move-Item -LiteralPath $AppDir -Destination $backupDir -Force
      }
      try {
        Move-Item -LiteralPath $stagingDir -Destination $AppDir -Force
      } catch {
        if (Test-Path -LiteralPath $backupDir) {
          Move-Item -LiteralPath $backupDir -Destination $AppDir -Force -ErrorAction SilentlyContinue
        }
        Fail-Install "切换安装目录失败 ($AppDir): $($_.Exception.Message)"
      }
      if (Test-Path -LiteralPath $stagingShell) {
        Remove-Item -LiteralPath $stagingShell -Recurse -Force -ErrorAction SilentlyContinue
      }
      if (Test-Path -LiteralPath $backupDir) {
        try { [void](& $removeDirSafeNoReparse $backupDir) } catch {}
      }

      $tmpExe = "$BinPath.tmp.$swapId.exe"
      Copy-Item -LiteralPath (Join-Path $AppDir $exeName) -Destination $tmpExe -Force
      Move-Item -LiteralPath $tmpExe -Destination $BinPath -Force

      $skipPath = $NoPath.IsPresent -or ($envNoPath -in @('1', 'true', 'TRUE', 'yes', 'YES'))
      $pathAdded = Add-ToUserPathIfNeeded -BinDir $BinDir -SkipPathModify $skipPath

      Write-Output ''
      if ($script:IsEn) {
        Write-Output "✓ Installed: $($spec.PackageName)@$pkgVer"
        Write-Output "  Command:   $BinPath"
        Write-Output "  Directory: $AppDir"
        Write-Output '  Runtime:   native binary (zero Bun / Node / Python runtime dependency)'
        if ($pathAdded) {
          Write-Output "  PATH note: Added $BinDir to User PATH (available now; restart other open terminals)."
        }
      } else {
        Write-Output "✓ 已完成安装: $($spec.PackageName)@$pkgVer"
        Write-Output "  入口命令: $BinPath"
        Write-Output "  安装目录: $AppDir"
        Write-Output '  运行引擎: 原生二进制 (零 Bun / Node / Python 运行时依赖)'
        if ($pathAdded) {
          Write-Output "  环境提示: 已将 $BinDir 添加到用户 PATH (当前终端可直接使用；其他已开终端重开后生效)。"
        }
      }
      return
    }

    Write-Output "准备安装 $($spec.PackageName) ($($spec.BinName))..."
    $rt = Detect-ExistingRuntime -RuntimeDir $RuntimeDir -ExplicitBunUrl $(if (-not [string]::IsNullOrWhiteSpace($BunUrl)) { $BunUrl.Trim() } else { '' })
    if (-not $rt.ActiveRuntime) {
      $privExe = Install-PrivateBun -RuntimeDir $RuntimeDir -TmpRoot $tmpRoot -CustomBunUrl $bunUrlVal -BunVer $bunVersionVal -EnvPrefix $prefix
      $rt.PrivateBun = $privExe
      $rt.ActiveRuntime = $privExe
      $rt.ActiveKind = 'private-bun'
    }

    $integrity = ''
    $shasum = ''
    $requireDigest = '0'
    if (-not [string]::IsNullOrWhiteSpace($FromTarball)) {
      if ($fromTarballIsUrl) {
        $tgzFile = Join-Path $tmpRoot 'pkg.tgz'
        Write-Output "→ 正在从自定义直链下载压缩包: $FromTarball..."
        try {
          Invoke-SafeWebDownload -Uri $FromTarball -OutFile $tgzFile -TimeoutSec 180
        } catch {
          Fail-Install "下载自定义 tarball 失败 ($FromTarball): $($_.Exception.Message)"
        }
      } else {
        $tgzFile = (Get-Item -LiteralPath $FromTarball -ErrorAction Stop).FullName
        Write-Output "→ 使用本地离线压缩包: $tgzFile"
      }
    } else {
      $encodedPkg = [Uri]::EscapeDataString($spec.PackageName)
      $metaUrl = "$rawRegistry/$encodedPkg/$resolvedVersion"
      Write-Output "→ 正在查询包注册表: $rawRegistry ($($spec.PackageName)@$resolvedVersion)..."
      try {
        $metaResp = Invoke-SafeHttpRequest -Uri $metaUrl -Headers @{ Accept = 'application/vnd.npm.install-v1+json, application/json' } -TimeoutSec 20
        $meta = $metaResp.Content | ConvertFrom-Json
      } catch {
        $statusCode = $null
        $errEx = $_.Exception
        while ($null -ne $errEx -and $null -eq $statusCode) {
          try {
            if ($null -ne $errEx.Response -and $null -ne $errEx.Response.StatusCode) {
              $statusCode = [int]$errEx.Response.StatusCode
              break
            }
          } catch {}
          $errEx = $errEx.InnerException
        }
        if ($statusCode -eq 404) {
          Fail-Install "$($spec.PackageName) ($resolvedVersion) 在 $rawRegistry 尚未公开发布 (HTTP 404)。若使用私有源或自定义压缩包，请传 -Registry <url> 或 -FromTarball <path|url>。"
        } elseif ($statusCode -eq 401 -or $statusCode -eq 403) {
          Fail-Install "访问 $rawRegistry 鉴权失败 (HTTP $statusCode)"
        } else {
          Fail-Install "查询包元数据失败 ($metaUrl): $($_.Exception.Message) (如需切换源可传 -Registry <url> 或设 ${prefix}_REGISTRY / NPM_CONFIG_REGISTRY)"
        }
      }

      if (-not $meta.version -or -not $meta.dist -or -not $meta.dist.tarball) {
        Fail-Install "注册表响应缺少合法 version 或 dist.tarball 字段"
      }
      $metaVerRaw = [string]$meta.version
      $tarballUrlRaw = [string]$meta.dist.tarball
      $integrityRaw = if ($null -ne $meta.dist.integrity) { [string]$meta.dist.integrity } else { '' }
      $shasumRaw = if ($null -ne $meta.dist.shasum) { [string]$meta.dist.shasum } else { '' }
      foreach ($metaField in @($metaVerRaw, $tarballUrlRaw, $integrityRaw, $shasumRaw)) {
        if ($metaField -match '[\r\n\x00]') {
          Fail-Install "注册表元数据字段包含非法控制字符，已拒绝安装"
        }
      }
      $integrity = $integrityRaw.Trim()
      $shasum = $shasumRaw.Trim()
      if ([string]::IsNullOrWhiteSpace($integrity) -and [string]::IsNullOrWhiteSpace($shasum)) {
        Fail-Install "注册表响应缺少 dist.integrity 与 dist.shasum，已拒绝安装"
      }
      $requireDigest = '1'

      $tarballUrlStr = $tarballUrlRaw.Trim()
      Assert-HttpUrl -FlagName 'dist.tarball' -UrlValue $tarballUrlStr
      if ($rawRegistry -like 'https://*' -and $tarballUrlStr -notlike 'https://*') {
        Fail-Install "注册表返回了非 HTTPS 的 dist.tarball 地址 (拒绝降级): $tarballUrlStr"
      }
      $tgzFile = Join-Path $tmpRoot 'pkg.tgz'
      Write-Output "→ 正在下载 $($spec.PackageName)@$($meta.version)..."
      try {
        Invoke-SafeWebDownload -Uri $tarballUrlStr -OutFile $tgzFile -TimeoutSec 180
      } catch {
        Fail-Install "下载安装包失败 ($tarballUrlStr): $($_.Exception.Message)"
      }
    }

    New-Item -ItemType Directory -Path $AppsDir -Force | Out-Null
    $swapId = [Guid]::NewGuid().ToString('N').Substring(0, 8)
    $stagingShell = Join-Path $AppsDir ".staging-$($spec.BinName)-$swapId"
    $stagingDir = Join-Path $stagingShell 'node_modules\pkg'
    $backupDir = Join-Path $AppsDir ".backup-$($spec.BinName)-$swapId"
    if (Test-Path -LiteralPath $stagingShell) { Remove-Item -LiteralPath $stagingShell -Recurse -Force }
    if (Test-Path -LiteralPath $backupDir) { Remove-Item -LiteralPath $backupDir -Recurse -Force }
    New-Item -ItemType Directory -Path $stagingDir -Force | Out-Null

    $extractJs = Join-Path $tmpRoot 'extract.cjs'
    Write-ExtractScript -ScriptPath $extractJs
    $cleanBunfig = Join-Path $tmpRoot 'clean-bunfig.toml'
    Write-Utf8NoBom -Path $cleanBunfig -Text "env = false`npreload = []`n"
    $env:CLIS_EXTRACT_INTEGRITY = $integrity
    $env:CLIS_EXTRACT_SHASUM = $shasum
    $env:CLIS_EXTRACT_SHA256 = $tarballSha256Val
    $env:CLIS_EXTRACT_REQUIRE_DIGEST = $requireDigest
    $savedExtractOpts = @{}
    foreach ($optName in @('BUN_OPTIONS', 'BUN_INSPECT_PRELOAD', 'NODE_OPTIONS')) {
      $v = [Environment]::GetEnvironmentVariable($optName, 'Process')
      if ($null -ne $v) {
        $savedExtractOpts[$optName] = $v
        [Environment]::SetEnvironmentVariable($optName, [NullString]::Value, 'Process')
      }
    }
    try {
      if ($rt.ActiveKind -like '*-bun') {
        $extractLines = & $rt.ActiveRuntime "--config=$cleanBunfig" --no-env-file $extractJs $tgzFile $stagingDir $spec.PackageName $spec.EntryFile $spec.DistFile
      } else {
        $extractLines = & $rt.ActiveRuntime $extractJs $tgzFile $stagingDir $spec.PackageName $spec.EntryFile $spec.DistFile
      }
      $extractExit = $LASTEXITCODE
    } finally {
      Remove-Item -Path 'Env:CLIS_EXTRACT_INTEGRITY', 'Env:CLIS_EXTRACT_SHASUM', 'Env:CLIS_EXTRACT_SHA256', 'Env:CLIS_EXTRACT_REQUIRE_DIGEST' -ErrorAction SilentlyContinue
      foreach ($optName in $savedExtractOpts.Keys) {
        [Environment]::SetEnvironmentVariable($optName, $savedExtractOpts[$optName], 'Process')
      }
    }
    if ($extractExit -ne 0) {
      Remove-Item -LiteralPath $stagingShell -Recurse -Force -ErrorAction SilentlyContinue
      Fail-Install "校验或解包 $($spec.PackageName) 失败"
    }
    $pkgVer = ($extractLines | Select-Object -Index 0).Trim()
    $hasDeps = ($extractLines | Select-Object -Index 1).Trim()

    if ((-not [string]::IsNullOrWhiteSpace($FromTarball)) -and (-not [string]::IsNullOrWhiteSpace($Registry))) {
      if ($hasDeps -eq '1') {
        Write-Output "→ 已指定 -FromTarball, 本次 -Registry ($rawRegistry) 仅用于安装运行时依赖"
      } else {
        [Console]::Error.WriteLine("警告: 已指定 -FromTarball 且 $($spec.PackageName) 无运行时依赖, -Registry ($rawRegistry) 未被使用")
      }
    }

    if ($hasDeps -eq '1') {
      Write-Output '→ 正在补装运行时依赖 (ignore-scripts)...'
      $depExe = ''
      $depKind = ''
      if ($rt.HostBun) {
        $depExe = $rt.HostBun; $depKind = 'bun'
      } elseif ($rt.PrivateBun) {
        $depExe = $rt.PrivateBun; $depKind = 'bun'
      } elseif ($rt.HostNpm) {
        $depExe = $rt.HostNpm; $depKind = 'npm'
      } else {
        $privExe = Install-PrivateBun -RuntimeDir $RuntimeDir -TmpRoot $tmpRoot -CustomBunUrl $bunUrlVal -BunVer $bunVersionVal -EnvPrefix $prefix
        $rt.PrivateBun = $privExe
        $depExe = $privExe; $depKind = 'bun'
      }

      Push-Location -LiteralPath $stagingDir
      $savedDepEnv = @{}
      $scrubbedKeys = @()
      $procVars = [Environment]::GetEnvironmentVariables('Process')
      foreach ($entry in $procVars.GetEnumerator()) {
        $varName = [string]$entry.Key
        if ($varName -match '^(?i)(?:npm_config_|bun_config_|npm_execpath$|npm_lifecycle_|npm_package_json$|init_cwd$|bun_options$|bun_inspect_preload$|node_options$|node_tls_reject_unauthorized$)') {
          $savedDepEnv[$varName] = [string]$entry.Value
          $scrubbedKeys += $varName
        }
      }
      try {
        foreach ($k in $scrubbedKeys) {
          [Environment]::SetEnvironmentVariable($k, [NullString]::Value, 'Process')
        }
        if ($depKind -eq 'bun') {
          $emptyBunHome = Join-Path $tmpRoot 'empty-bun-home'
          New-Item -ItemType Directory -Path $emptyBunHome -Force | Out-Null
          $savedBunHome = $env:HOME
          $savedBunXdg = $env:XDG_CONFIG_HOME
          $savedBunProfile = $env:USERPROFILE
          $env:HOME = $emptyBunHome
          $env:XDG_CONFIG_HOME = $emptyBunHome
          $env:USERPROFILE = $emptyBunHome
          try {
            $depArgs = @('install', "--config=$cleanBunfig", '--no-env-file', '--production', '--ignore-scripts', '--no-save', '--no-cache', "--registry=$rawRegistry")
            & $depExe @depArgs
          } finally {
            if ($null -ne $savedBunHome) { $env:HOME = $savedBunHome } else { Remove-Item -Path 'Env:HOME' -ErrorAction SilentlyContinue }
            if ($null -ne $savedBunXdg) { $env:XDG_CONFIG_HOME = $savedBunXdg } else { Remove-Item -Path 'Env:XDG_CONFIG_HOME' -ErrorAction SilentlyContinue }
            if ($null -ne $savedBunProfile) { $env:USERPROFILE = $savedBunProfile } else { Remove-Item -Path 'Env:USERPROFILE' -ErrorAction SilentlyContinue }
          }
        } else {
          $emptyUserNpmrc = Join-Path $tmpRoot 'empty-user.npmrc'
          $emptyGlobalNpmrc = Join-Path $tmpRoot 'empty-global.npmrc'
          Write-Utf8NoBom -Path $emptyUserNpmrc -Text ''
          Write-Utf8NoBom -Path $emptyGlobalNpmrc -Text ''
          $env:NPM_CONFIG_USERCONFIG = $emptyUserNpmrc
          $env:NPM_CONFIG_GLOBALCONFIG = $emptyGlobalNpmrc
          try {
            $depArgs = @('install', "--userconfig=$emptyUserNpmrc", "--globalconfig=$emptyGlobalNpmrc", '--workspaces=false', '--global=false', '--no-package-lock', '--omit=dev', '--ignore-scripts', '--no-audit', '--no-fund', "--registry=$rawRegistry")
            $npmCliJs = ''
            if ($rt.HostNode) {
              $candNpmJs = Join-Path (Split-Path -Path $rt.HostNode -Parent) 'node_modules\npm\bin\npm-cli.js'
              if (Test-Path -LiteralPath $candNpmJs -PathType Leaf) { $npmCliJs = $candNpmJs }
            }
            if ($npmCliJs) {
              & $rt.HostNode $npmCliJs @depArgs
            } else {
              & $depExe @depArgs
            }
          } finally {
            Remove-Item -Path 'Env:NPM_CONFIG_USERCONFIG', 'Env:NPM_CONFIG_GLOBALCONFIG' -ErrorAction SilentlyContinue
          }
        }
        if ($LASTEXITCODE -ne 0) {
          Remove-Item -LiteralPath $stagingShell -Recurse -Force -ErrorAction SilentlyContinue
          Fail-Install "使用 $depKind 安装运行时依赖失败 (退出码 $LASTEXITCODE)"
        }
      } finally {
        foreach ($k in $savedDepEnv.Keys) {
          [Environment]::SetEnvironmentVariable($k, $savedDepEnv[$k], 'Process')
        }
        Pop-Location
      }
    }

    $markerObj = [ordered]@{
      schemaVersion = 1
      method = 'script'
      tool = $spec.Key
      packageName = $spec.PackageName
      dataDir = $DataDir
      appDir = $AppDir
      runtimeDir = $RuntimeDir
      binPath = $BinPath
      version = $pkgVer
      updatedAt = [DateTime]::UtcNow.ToString('o')
    }
    $markerJson = ($markerObj | ConvertTo-Json -Depth 4) + "`n"
    Write-Utf8NoBom -Path (Join-Path $stagingDir '.clis-install.json') -Text $markerJson

    if (Test-Path -LiteralPath $AppDir) {
      Move-Item -LiteralPath $AppDir -Destination $backupDir -Force
    }
    try {
      Move-Item -LiteralPath $stagingDir -Destination $AppDir -Force
    } catch {
      if (Test-Path -LiteralPath $backupDir) {
        Move-Item -LiteralPath $backupDir -Destination $AppDir -Force -ErrorAction SilentlyContinue
      }
      Fail-Install "切换安装目录失败 ($AppDir): $($_.Exception.Message)"
    }
    if (Test-Path -LiteralPath $stagingShell) {
      Remove-Item -LiteralPath $stagingShell -Recurse -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $backupDir) {
      try { [void](& $removeDirSafeNoReparse $backupDir) } catch {}
    }

    Write-WindowsCmdShim -DataDir $DataDir -BinDir $BinDir -BinPath $BinPath -AppDir $AppDir -RuntimeDir $RuntimeDir -EntryFile $spec.EntryFile -BinName $spec.BinName -PinnedRuntime $rt.ActiveRuntime -PinnedKind $rt.ActiveKind

    $skipPath = $NoPath.IsPresent -or ($envNoPath -in @('1', 'true', 'TRUE', 'yes', 'YES'))
    $pathAdded = Add-ToUserPathIfNeeded -BinDir $BinDir -SkipPathModify $skipPath

    Write-Output ''
    Write-Output "✓ 已完成安装: $($spec.PackageName)@$pkgVer"
    Write-Output "  入口命令: $BinPath"
    Write-Output "  安装目录: $AppDir"
    if ($rt.ActiveKind -eq 'private-bun') {
      Write-Output "  运行引擎: 隔离私有 Bun ($($rt.PrivateBun))"
    } else {
      Write-Output "  运行引擎: 系统 $($rt.ActiveKind) ($($rt.ActiveRuntime))"
    }
    Write-Output "  后续升级: $($spec.BinName) update"
    if ($pathAdded) {
      Write-Output "  环境提示: 已将 $BinDir 添加到用户 PATH (当前终端可直接使用；其他已开终端重开后生效)。"
    }
  } finally {
    if (-not [string]::IsNullOrWhiteSpace($stagingShell) -and (Test-Path -LiteralPath $stagingShell)) {
      Remove-Item -LiteralPath $stagingShell -Recurse -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $tmpRoot) {
      Remove-Item -LiteralPath $tmpRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
  }
}

Invoke-ClisInstall
