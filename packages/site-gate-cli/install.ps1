$ErrorActionPreference = 'Stop'
$Tool = 'site-gate'
$AllowedTools = @('site-gate', 'site-gate-cli', '@iyowei/site-gate-cli')
$InstallerUrl = 'https://raw.githubusercontent.com/iyowei/clis/main/install.ps1'
$HasCustomInstaller = $false
if ($env:SITE_GATE_INSTALLER_URL) {
  $InstallerUrl = $env:SITE_GATE_INSTALLER_URL.Trim()
  $HasCustomInstaller = $true
}

$wantHelp = $false
$forwardArgs = @()
for ($i = 0; $i -lt $args.Count; $i += 1) {
  $a = [string]$args[$i]
  if ($a -in @('-Help', '-h', '--help')) {
    $wantHelp = $true
    $forwardArgs += '-Help'
    continue
  }
  if ($a -eq '-Tool') {
    if (($i + 1) -ge $args.Count) {
      [Console]::Error.WriteLine('错误: -Tool 需要参数值')
      exit 1
    }
    $tVal = ([string]$args[$i + 1]).Trim()
    if ($tVal -notin $AllowedTools) {
      [Console]::Error.WriteLine("错误: 当前是 $Tool 专属安装脚本, 不能指定其他工具 ($tVal); 如需安装其他工具请使用根安装脚本")
      exit 1
    }
    $i += 1
    continue
  }
  if ($a -like '-Tool:*') {
    $tVal = $a.Substring('-Tool:'.Length).Trim()
    if ($tVal -notin $AllowedTools) {
      [Console]::Error.WriteLine("错误: 当前是 $Tool 专属安装脚本, 不能指定其他工具 ($tVal); 如需安装其他工具请使用根安装脚本")
      exit 1
    }
    continue
  }
  if ($a -eq '-InstallerUrl') {
    if (($i + 1) -ge $args.Count -or [string]::IsNullOrWhiteSpace([string]$args[$i + 1])) {
      [Console]::Error.WriteLine('错误: -InstallerUrl 需要参数值')
      exit 1
    }
    $InstallerUrl = ([string]$args[$i + 1]).Trim()
    $HasCustomInstaller = $true
    $forwardArgs += $args[$i]
    $forwardArgs += $args[$i + 1]
    $i += 1
    continue
  }
  if ($a -like '-InstallerUrl:*') {
    $InstallerUrl = $a.Substring('-InstallerUrl:'.Length).Trim()
    if ([string]::IsNullOrWhiteSpace($InstallerUrl)) {
      [Console]::Error.WriteLine('错误: -InstallerUrl 需要参数值')
      exit 1
    }
    $HasCustomInstaller = $true
  }
  $forwardArgs += $args[$i]
}

if ($InstallerUrl -notmatch '^https?://' -or $InstallerUrl -match '[\s"'']') {
  [Console]::Error.WriteLine("错误: 非法的安装脚本 URL (仅支持无空白与引号的 http/https URL): $InstallerUrl")
  exit 1
}

$prevWrap = $env:CLIS_INVOKED_BY_WRAPPER
try {
  $env:CLIS_INVOKED_BY_WRAPPER = '1'
  $localRoot = if ($PSScriptRoot) { Join-Path (Split-Path -Parent (Split-Path -Parent $PSScriptRoot)) 'install.ps1' } else { '' }
  if (-not $HasCustomInstaller -and $localRoot -and (Test-Path -LiteralPath $localRoot -PathType Leaf)) {
    & $localRoot -Tool $Tool @forwardArgs
    exit $LASTEXITCODE
  }

  try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 -bor [Net.SecurityProtocolType]::SecurityProtocol
  } catch {}

  if (-not $wantHelp) {
    Write-Output "→ 正在获取 $Tool 主安装脚本 ($InstallerUrl)..."
  }
  try {
    $requireHttps = $InstallerUrl -like 'https://*'
    $currentUri = $InstallerUrl
    $scriptText = $null
    for ($hop = 0; $hop -le 5; $hop++) {
      $req = [System.Net.HttpWebRequest]::Create($currentUri)
      $req.Method = 'GET'
      $req.AllowAutoRedirect = $false
      $req.Timeout = 30000
      $req.ReadWriteTimeout = 30000
      $req.UserAgent = 'clis-installer'
      $req.AutomaticDecompression = [System.Net.DecompressionMethods]::GZip -bor [System.Net.DecompressionMethods]::Deflate
      $resp = $req.GetResponse()
      try {
        $code = [int]$resp.StatusCode
        if ($code -in @(301, 302, 303, 307, 308)) {
          $loc = $resp.Headers['Location']
          if ([string]::IsNullOrWhiteSpace($loc)) { throw "HTTP $code redirect missing Location header" }
          if ($hop -eq 5) { throw "Too many redirects (5)" }
          $nextUri = New-Object System.Uri(([System.Uri]$currentUri), $loc)
          if ($nextUri.Scheme -notin @('http', 'https')) { throw "Refused redirect to unsupported protocol: $($nextUri.Scheme)" }
          if ($requireHttps -and $nextUri.Scheme -ne 'https') { throw "Refused HTTPS-to-$($nextUri.Scheme) downgrade redirect ($currentUri -> $($nextUri.AbsoluteUri))" }
          if ($nextUri.Scheme -eq 'https') { $requireHttps = $true }
          $currentUri = $nextUri.AbsoluteUri
          continue
        }
        $inStream = $resp.GetResponseStream()
        $reader = New-Object System.IO.StreamReader($inStream, [System.Text.Encoding]::UTF8)
        try {
          $scriptText = $reader.ReadToEnd()
        } finally {
          $reader.Dispose()
          $inStream.Dispose()
        }
        break
      } finally {
        $resp.Dispose()
      }
    }
  } catch {
    [Console]::Error.WriteLine("错误: 下载安装脚本失败 ($InstallerUrl)，可传 -InstallerUrl <url> 或设 SITE_GATE_INSTALLER_URL 自定义地址: $($_.Exception.Message)")
    exit 1
  }

  if (-not ($scriptText -is [string] -and $scriptText.Contains('Invoke-ClisInstall'))) {
    [Console]::Error.WriteLine("错误: $InstallerUrl 返回内容不是有效的安装脚本，请检查地址或 SITE_GATE_INSTALLER_URL 设置")
    exit 1
  }

  & ([scriptblock]::Create($scriptText)) -Tool $Tool @forwardArgs
} finally {
  $env:CLIS_INVOKED_BY_WRAPPER = $prevWrap
}
