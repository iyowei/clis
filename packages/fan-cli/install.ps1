$ErrorActionPreference = 'Stop'
$Tool = 'fan'
$rawLang = if (-not [string]::IsNullOrWhiteSpace($env:CLIS_LANG)) { $env:CLIS_LANG.Trim() } elseif (-not [string]::IsNullOrWhiteSpace($env:LC_ALL)) { $env:LC_ALL.Trim() } elseif (-not [string]::IsNullOrWhiteSpace($env:LANG)) { $env:LANG.Trim() } else { '' }
if ($rawLang -match '^(?i)en($|[_.-])') {
  [Console]::Error.WriteLine('Error: @iyowei/fan-cli (fan) is macOS only (requires AppleSMC sensor and fan hardware access). Windows is not supported.')
} else {
  [Console]::Error.WriteLine('错误: @iyowei/fan-cli (fan) 仅支持 macOS (需访问 AppleSMC 传感器与风扇硬件接口), Windows 不受支持。')
}
exit 1
