#!/bin/sh
set -eu

TOOL='watermark'
INSTALLER_URL="https://raw.githubusercontent.com/iyowei/clis/main/install.sh"
_custom_installer=0
if [ -n "${WATERMARK_INSTALLER_URL:-}" ]; then
  INSTALLER_URL="$WATERMARK_INSTALLER_URL"
  _custom_installer=1
fi

_prev=''
_want_help=0
for _arg in "$@"; do
  case "$_prev" in
    --installer-url)
      [ -n "$_arg" ] || { printf '错误: --installer-url 需要参数值\n' >&2; exit 1; }
      INSTALLER_URL="$_arg"
      _custom_installer=1
      _prev=''
      continue
      ;;
    --tool)
      case "$_arg" in
        watermark|watermark-cli|@iyowei/watermark-cli) ;;
        *)
          printf '错误: 当前是 %s 专属安装脚本, 不能指定其他工具 (%s); 如需安装其他工具请使用根安装脚本\n' "$TOOL" "$_arg" >&2
          exit 1
          ;;
      esac
      _prev=''
      continue
      ;;
  esac
  case "$_arg" in
    -h|--help) _want_help=1 ;;
    --installer-url|--tool) _prev="$_arg" ;;
    --installer-url=*)
      INSTALLER_URL="${_arg#--installer-url=}"
      [ -n "$INSTALLER_URL" ] || { printf '错误: --installer-url 需要参数值\n' >&2; exit 1; }
      _custom_installer=1
      ;;
    --tool=*)
      _tval="${_arg#--tool=}"
      case "$_tval" in
        watermark|watermark-cli|@iyowei/watermark-cli) ;;
        *)
          printf '错误: 当前是 %s 专属安装脚本, 不能指定其他工具 (%s); 如需安装其他工具请使用根安装脚本\n' "$TOOL" "$_tval" >&2
          exit 1
          ;;
      esac
      ;;
  esac
done
if [ -n "$_prev" ]; then
  printf '错误: %s 需要参数值\n' "$_prev" >&2
  exit 1
fi

_url_low=$(printf '%s' "$INSTALLER_URL" | tr '[:upper:]' '[:lower:]')
case "$_url_low" in
  http://*|https://*) ;;
  *)
    printf '错误: 非法的安装脚本 URL (仅支持 http/https): %s\n' "$INSTALLER_URL" >&2
    exit 1
    ;;
esac
case "$INSTALLER_URL" in
  *[[:space:]]*|*\"*|*\'*)
    printf '错误: 非法的安装脚本 URL (禁止包含引号或空白): %s\n' "$INSTALLER_URL" >&2
    exit 1
    ;;
esac

if [ "$_custom_installer" -eq 0 ] && [ -f "$0" ]; then
  _dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
  if [ -f "$_dir/../../install.sh" ]; then
    export CLIS_INVOKED_BY_WRAPPER=1
    exec sh "$_dir/../../install.sh" --tool "$TOOL" "$@"
  fi
fi

if [ "$_want_help" -eq 0 ]; then
  printf '→ 正在获取 %s 主安装脚本 (%s)...\n' "$TOOL" "$INSTALLER_URL"
fi

_tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/clis-${TOOL}.XXXXXX")
chmod 700 "$_tmp_dir" 2>/dev/null || true
_tmp="$_tmp_dir/install.sh"
_hdr="$_tmp_dir/headers.txt"
trap 'rm -rf "$_tmp_dir"' EXIT INT TERM
if command -v curl >/dev/null 2>&1; then
  _proto="=http,https"
  case "$_url_low" in
    https://*) _proto="=https" ;;
  esac
  if curl --proto "$_proto" --proto-redir "$_proto" --version >/dev/null 2>&1; then
    curl -fsSL --max-redirs 5 --proto "$_proto" --proto-redir "$_proto" --connect-timeout 15 --max-time 60 "$INSTALLER_URL" -o "$_tmp" || {
      printf '错误: 下载安装脚本失败 (%s)，可传 --installer-url <url> 或设 WATERMARK_INSTALLER_URL 自定义地址\n' "$INSTALLER_URL" >&2
      exit 1
    }
  else
    curl -fsSL --max-redirs 5 --connect-timeout 15 --max-time 60 "$INSTALLER_URL" -o "$_tmp" || {
      printf '错误: 下载安装脚本失败 (%s)，可传 --installer-url <url> 或设 WATERMARK_INSTALLER_URL 自定义地址\n' "$INSTALLER_URL" >&2
      exit 1
    }
  fi
elif command -v wget >/dev/null 2>&1; then
  case "$_url_low" in
    https://*)
      _require_https=1
      _cur="https://${INSTALLER_URL#????????}"
      ;;
    *)
      _require_https=0
      _cur="http://${INSTALLER_URL#???????}"
      ;;
  esac
  _hop=0
  _ok=0
  while [ "$_hop" -lt 6 ]; do
    if wget -q --max-redirect=0 -T 60 -S -O "$_tmp" "$_cur" 2>"$_hdr"; then
      _ok=1
      break
    fi
    _code=$(sed -n 's/^[[:space:]]*HTTP\/[0-9.]*[[:space:]]\([0-9][0-9][0-9]\).*/\1/p' "$_hdr" | tail -n 1 || true)
    case "$_code" in
      301|302|303|307|308)
        _loc=$(sed -n 's/^[[:space:]]*[Ll][Oo][Cc][Aa][Tt][Ii][Oo][Nn]:[[:space:]]*\(.*\)/\1/p' "$_hdr" | tail -n 1 | tr -d '\r' | sed 's/[[:space:]]*$//' || true)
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
              printf '错误: 拒绝从 HTTPS 降级重定向至非 HTTPS 地址 (%s)\n' "$_loc" >&2
              exit 1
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
              printf '错误: 拒绝从 HTTPS 降级重定向至非 HTTPS 地址 (%s)\n' "$_loc" >&2
            else
              printf '错误: 拒绝重定向至非 HTTP(S) 协议地址 (%s)\n' "$_loc" >&2
            fi
            exit 1
            ;;
          *)
            _first_seg="${_loc_low%%[/?#]*}"
            case "$_first_seg" in
              *:*)
                if [ "$_require_https" -eq 1 ]; then
                  printf '错误: 拒绝从 HTTPS 降级重定向至非 HTTPS 地址 (%s)\n' "$_loc" >&2
                else
                  printf '错误: 拒绝重定向至非 HTTP(S) 协议地址 (%s)\n' "$_loc" >&2
                fi
                exit 1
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
      *) break ;;
    esac
  done
  if [ "$_ok" -ne 1 ]; then
    printf '错误: 下载安装脚本失败 (%s)，可传 --installer-url <url> 或设 WATERMARK_INSTALLER_URL 自定义地址\n' "$INSTALLER_URL" >&2
    exit 1
  fi
else
  printf '错误: 需要 curl 或 wget 来下载安装器\n' >&2
  exit 1
fi

if ! head -n 1 "$_tmp" 2>/dev/null | grep -q '^#!/bin/sh'; then
  printf '错误: %s 返回内容不是有效的安装脚本，请检查地址或 WATERMARK_INSTALLER_URL 设置\n' "$INSTALLER_URL" >&2
  exit 1
fi

_rc=0
CLIS_INVOKED_BY_WRAPPER=1 sh "$_tmp" --tool "$TOOL" "$@" || _rc=$?
exit "$_rc"
