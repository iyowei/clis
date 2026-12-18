#!/bin/sh
# MongoDB 9.0 (Google per-CPU TCMalloc + WiredTiger) 内核检查与一键持久化调优脚本
# 适用范围:
#   - Linux 宿主机: 直接巡检或以 sudo 写入宿主机透明大页 (THP)、sysctl 与 systemd 开机服务
#   - macOS 宿主机: 容器运行在 podman machine 拉起的 Linux 虚拟机内核之上, 脚本自动通过
#                   podman machine ssh 进入该 Linux 虚拟机完成巡检或持久化调优 (无需宿主机 sudo)
# 用法:
#   sh ./tune-linux-host.sh --check [容器名] [.env路径] [.env.secrets路径]   # 只读巡检 (Linux 宿主机或 macOS Podman VM)
#   sudo sh ./tune-linux-host.sh --apply                                     # Linux 宿主机立即生效并写入开机持久化
#   sh ./tune-linux-host.sh --apply                                          # macOS 自动进入 Podman Linux VM 生效并持久化

set -eu

MODE="${1:---check}"
CONTAINER="${2:-}"
ENV_FILE="${3:-}"
SECRETS_FILE="${4:-}"

normalize_locale() {
  raw_loc="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]' | tr -d "\"' \t\r")"
  case "$raw_loc" in
    en|en-*|en_*) echo "en" ;;
    zh|zh-*|zh_*) echo "zh" ;;
    *) echo "" ;;
  esac
}

resolve_ui_lang() {
  if [ -n "${CODD_LANG:-}" ]; then
    v="$(normalize_locale "$CODD_LANG")"
    if [ -n "$v" ]; then
      echo "$v"
      return
    fi
  fi
  if [ -n "${CODD_LOCALE:-}" ]; then
    v="$(normalize_locale "$CODD_LOCALE")"
    if [ -n "$v" ]; then
      echo "$v"
      return
    fi
  fi
  env_candidate="$ENV_FILE"
  if [ -z "$env_candidate" ]; then
    if [ -f ./.env ]; then
      env_candidate="./.env"
    else
      script_dir="$(dirname "$0" 2>/dev/null || echo ".")"
      if [ -f "$script_dir/.env" ]; then
        env_candidate="$script_dir/.env"
      fi
    fi
  fi
  if [ -n "$env_candidate" ] && [ -f "$env_candidate" ]; then
    file_loc="$(awk -F= '/^CODD_LOCALE=/{print $2; exit}' "$env_candidate" 2>/dev/null || true)"
    v="$(normalize_locale "$file_loc")"
    if [ -n "$v" ]; then
      echo "$v"
      return
    fi
  fi
  echo "zh"
}

UI_LANG="$(resolve_ui_lang)"

msg() {
  if [ "$UI_LANG" = "en" ]; then
    printf '%s\n' "$2"
  else
    printf '%s\n' "$1"
  fi
}

read_active_bracket() {
  sed -n 's/.*\[\([^]]*\)\].*/\1/p' "$1" 2>/dev/null || cat "$1" 2>/dev/null || echo "unknown"
}

parse_mem_limit_mb() {
  raw="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"
  case "$raw" in
    *g)
      num="${raw%g}"
      case "$num" in ''|*[!0-9]*) echo "" ;; *) echo $((num * 1024)) ;; esac
      ;;
    *m)
      num="${raw%m}"
      case "$num" in ''|*[!0-9]*) echo "" ;; *) echo "$num" ;; esac
      ;;
    *) echo "" ;;
  esac
}

check_kernel_view() {
  vm_mem_mb=""
  if [ "$(uname -s)" = "Linux" ]; then
    thp_en="$(read_active_bracket /sys/kernel/mm/transparent_hugepage/enabled)"
    thp_df="$(read_active_bracket /sys/kernel/mm/transparent_hugepage/defrag)"
    ptes="$(cat /sys/kernel/mm/transparent_hugepage/khugepaged/max_ptes_none 2>/dev/null || echo unknown)"
    swap="$(cat /proc/sys/vm/swappiness 2>/dev/null || echo unknown)"
    maps="$(cat /proc/sys/vm/max_map_count 2>/dev/null || echo unknown)"
    overcommit="$(cat /proc/sys/vm/overcommit_memory 2>/dev/null || echo unknown)"
    cg_swap="$(cat /proc/sys/vm/force_cgroup_v2_swappiness 2>/dev/null || echo unsupported)"
    zone_reclaim="$(cat /proc/sys/vm/zone_reclaim_mode 2>/dev/null || echo unsupported)"
  elif command -v podman >/dev/null 2>&1; then
    msg \
      ">>> 当前为 macOS 宿主机, 正在读取 Podman Linux VM 内核参数..." \
      ">>> Detected macOS host; reading Podman Linux VM kernel parameters..."
    vm_out="$(podman machine ssh '
      en=$(sed -n "s/.*\[\([^]]*\)\].*/\1/p" /sys/kernel/mm/transparent_hugepage/enabled 2>/dev/null || echo unknown)
      df=$(sed -n "s/.*\[\([^]]*\)\].*/\1/p" /sys/kernel/mm/transparent_hugepage/defrag 2>/dev/null || echo unknown)
      pt=$(cat /sys/kernel/mm/transparent_hugepage/khugepaged/max_ptes_none 2>/dev/null || echo unknown)
      sw=$(cat /proc/sys/vm/swappiness 2>/dev/null || echo unknown)
      mp=$(cat /proc/sys/vm/max_map_count 2>/dev/null || echo unknown)
      oc=$(cat /proc/sys/vm/overcommit_memory 2>/dev/null || echo unknown)
      cg=$(cat /proc/sys/vm/force_cgroup_v2_swappiness 2>/dev/null || echo unsupported)
      zr=$(cat /proc/sys/vm/zone_reclaim_mode 2>/dev/null || echo unsupported)
      mt=$(awk "/MemTotal:/ {printf \"%d\", \$2/1024}" /proc/meminfo 2>/dev/null || echo "")
      printf "%s|%s|%s|%s|%s|%s|%s|%s|%s\n" "$en" "$df" "$pt" "$sw" "$mp" "$oc" "$cg" "$zr" "$mt"
    ' 2>/dev/null || echo 'unknown|unknown|unknown|unknown|unknown|unknown|unsupported|unsupported|')"
    thp_en="$(printf '%s' "$vm_out" | cut -d'|' -f1)"
    thp_df="$(printf '%s' "$vm_out" | cut -d'|' -f2)"
    ptes="$(printf '%s' "$vm_out" | cut -d'|' -f3)"
    swap="$(printf '%s' "$vm_out" | cut -d'|' -f4)"
    maps="$(printf '%s' "$vm_out" | cut -d'|' -f5)"
    overcommit="$(printf '%s' "$vm_out" | cut -d'|' -f6)"
    cg_swap="$(printf '%s' "$vm_out" | cut -d'|' -f7)"
    zone_reclaim="$(printf '%s' "$vm_out" | cut -d'|' -f8)"
    vm_mem_mb="$(printf '%s' "$vm_out" | cut -d'|' -f9)"
  else
    msg \
      "错误: 未检测到 Linux 内核或可用的 podman machine" \
      "Error: neither a Linux kernel nor an available podman machine was detected"
    exit 1
  fi

  if [ "$UI_LANG" = "en" ]; then
    cur_lbl="Current:"
    rec_lbl="Recommended:"
  else
    cur_lbl="当前:"
    rec_lbl="推荐:"
  fi

  msg \
    "=== MongoDB 9.0 (tcmalloc-google) 内核性能基线巡检 ===" \
    "=== MongoDB 9.0 (tcmalloc-google) Kernel Baseline Check ==="
  printf "  %-48s %s %-16s %s %s\n" "transparent_hugepage/enabled" "$cur_lbl" "$thp_en" "$rec_lbl" "always"
  printf "  %-48s %s %-16s %s %s\n" "transparent_hugepage/defrag" "$cur_lbl" "$thp_df" "$rec_lbl" "defer+madvise"
  printf "  %-48s %s %-16s %s %s\n" "khugepaged/max_ptes_none" "$cur_lbl" "$ptes" "$rec_lbl" "0"
  printf "  %-48s %s %-16s %s %s\n" "vm.swappiness" "$cur_lbl" "$swap" "$rec_lbl" "1"
  printf "  %-48s %s %-16s %s %s\n" "vm.overcommit_memory" "$cur_lbl" "$overcommit" "$rec_lbl" "1"
  printf "  %-48s %s %-16s %s %s\n" "vm.max_map_count" "$cur_lbl" "$maps" "$rec_lbl" ">= 262144"
  if [ "$cg_swap" != "unsupported" ]; then
    printf "  %-48s %s %-16s %s %s\n" "vm.force_cgroup_v2_swappiness" "$cur_lbl" "$cg_swap" "$rec_lbl" "1"
  fi
  if [ "$zone_reclaim" != "unsupported" ]; then
    printf "  %-48s %s %-16s %s %s\n" "vm.zone_reclaim_mode" "$cur_lbl" "$zone_reclaim" "$rec_lbl" "0"
  fi

  if [ "$(uname -s)" = "Linux" ]; then
    if [ "$(id -u)" -ne 0 ]; then
      host_hn="$(ulimit -Hn 2>/dev/null || echo 0)"
      case "$host_hn" in
        unlimited) ;;
        ''|*[!0-9]*) ;;
        *)
          if [ "$host_hn" -lt 65536 ]; then
            msg \
              "  [警告] 当前普通用户 ulimit -Hn=$host_hn (< 65536), rootless Podman 将因 RLIMIT_NOFILE 受限而拒启或报句柄不足, 请调高 /etc/security/limits.conf 或 systemd DefaultLimitNOFILE" \
              "  [warn] Non-root ulimit -Hn=$host_hn (< 65536); rootless Podman may fail to start or hit fd limits — raise /etc/security/limits.conf or systemd DefaultLimitNOFILE"
          fi
          ;;
      esac
      if command -v loginctl >/dev/null 2>&1; then
        linger_state="$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null || echo unknown)"
        if [ "$linger_state" = "no" ]; then
          msg \
            "  [提示] 当前用户 Linger=no: Podman 无后台守护进程, 如需宿主机重启后自启容器请执行 sudo loginctl enable-linger $(id -un) 并配置 systemd/Quadlet" \
            "  [info] User Linger=no: Podman is daemonless; to auto-start containers on boot, run: sudo loginctl enable-linger $(id -un) and configure systemd/Quadlet"
        fi
      fi
    fi
    if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet tuned 2>/dev/null; then
      msg \
        "  [提示] 检测到宿主机 tuned 服务正在运行, 若重启后 THP 或 vm.swappiness 被回写, 请在当前 active tuned profile 中显式对齐上述值" \
        "  [info] Host tuned service is active; if THP or vm.swappiness reverts after reboot, align these settings in the active tuned profile"
    fi
  elif [ -n "$vm_mem_mb" ]; then
    if [ "$UI_LANG" = "en" ]; then
      printf "  %-48s Current: %s MiB\n" "Podman Linux VM Physical RAM" "$vm_mem_mb"
    else
      printf "  %-48s 当前: %s MiB\n" "Podman Linux VM 物理内存" "$vm_mem_mb"
    fi
    mem_env="$ENV_FILE"
    if [ -z "$mem_env" ] && [ -f ./.env ]; then
      mem_env="./.env"
    fi
    if [ -n "$mem_env" ] && [ -f "$mem_env" ]; then
      req_mem_raw="$(awk -F= '/^MEMORY_LIMIT=/{print $2; exit}' "$mem_env" 2>/dev/null || true)"
      req_mem_mb="$(parse_mem_limit_mb "$req_mem_raw")"
      if [ -n "$req_mem_mb" ] && [ "$vm_mem_mb" -lt "$req_mem_mb" ]; then
        msg \
          "  [警告] macOS Podman VM 可用物理内存 (${vm_mem_mb} MiB) 低于容器 MEMORY_LIMIT (${req_mem_raw}), 极易导致整个 VM 内核 OOM, 请执行: podman machine stop && podman machine set --memory $((req_mem_mb + 1024)) && podman machine start" \
          "  [warn] macOS Podman VM physical RAM (${vm_mem_mb} MiB) is below container MEMORY_LIMIT (${req_mem_raw}), risking VM kernel OOM; run: podman machine stop && podman machine set --memory $((req_mem_mb + 1024)) && podman machine start"
      fi
    fi
  fi

  if [ -n "$CONTAINER" ] && [ -n "$ENV_FILE" ] && [ -f "$ENV_FILE" ]; then
    if podman container exists "$CONTAINER" 2>/dev/null; then
      eff_secrets="$SECRETS_FILE"
      if [ -z "$eff_secrets" ]; then
        env_dir="$(dirname "$ENV_FILE")"
        if [ -f "$env_dir/.env.secrets" ]; then
          eff_secrets="$env_dir/.env.secrets"
        fi
      fi
      set -a
      # shellcheck disable=SC1090
      . "$ENV_FILE"
      if [ -n "$eff_secrets" ] && [ -f "$eff_secrets" ]; then
        # shellcheck disable=SC1090
        . "$eff_secrets"
      fi
      set +a
      msg \
        "=== 容器运行态 ulimit 与 MongoDB startupWarnings ===" \
        "=== Container Runtime ulimit & MongoDB startupWarnings ==="
      podman exec "$CONTAINER" bash -c 'printf "  ulimit -n (nofile): %s | ulimit -u (nproc): %s | GLIBC_TUNABLES=%s\n" "$(ulimit -n)" "$(ulimit -u)" "${GLIBC_TUNABLES:-unset}"' 2>/dev/null || true
      MONGO_PORT="${MONGO_PORT:-27117}" \
      podman exec \
        -e MONGO_INITDB_ROOT_USERNAME \
        -e MONGO_INITDB_ROOT_PASSWORD \
        -e MONGO_PORT \
        -e "UI_LANG=$UI_LANG" \
        "$CONTAINER" mongosh --nodb --quiet --eval '
          const uri = "mongodb://" + encodeURIComponent(process.env.MONGO_INITDB_ROOT_USERNAME || "") + ":" + encodeURIComponent(process.env.MONGO_INITDB_ROOT_PASSWORD || "") + "@127.0.0.1:" + process.env.MONGO_PORT + "/admin?authSource=admin&directConnection=true";
          const admin = new Mongo(uri).getDB("admin");
          const w = admin.adminCommand({ getLog: "startupWarnings" }).log || [];
          const lbl = process.env.UI_LANG === "en" ? "  startupWarnings count: " : "  startupWarnings 数量: ";
          print(lbl + w.length);
          w.forEach((line) => print("    - " + line));
          try {
            const st = admin.serverStatus();
            const cur = st.connections ? st.connections.current : 0;
            const avail = st.connections ? st.connections.available : 0;
            const total = cur + avail;
            const pct = total > 0 ? ((cur / total) * 100).toFixed(1) : "0.0";
            const wt = st.wiredTiger && st.wiredTiger.cache ? st.wiredTiger.cache : null;
            const wtCurMb = wt ? (wt["bytes currently in the cache"] / 1048576).toFixed(1) : "n/a";
            const wtMaxMb = wt ? (wt["maximum bytes configured"] / 1048576).toFixed(1) : "n/a";
            const wtPct = wt && wt["maximum bytes configured"] > 0 ? ((wt["bytes currently in the cache"] / wt["maximum bytes configured"]) * 100).toFixed(1) : "n/a";
            if (process.env.UI_LANG === "en") {
              print("  Active connections: " + cur + " / " + total + " (" + pct + "%) | WT Cache: " + wtCurMb + " / " + wtMaxMb + " MiB (" + wtPct + "%)");
            } else {
              print("  当前连接占比: " + cur + " / " + total + " (" + pct + "%) | WT 缓存: " + wtCurMb + " / " + wtMaxMb + " MiB (" + wtPct + "%)");
            }
            const ops = (admin.aggregate([{ $currentOp: { allUsers: true, idleConnections: true } }]).toArray() || []);
            const byApp = {};
            for (const op of ops) {
              if (op.type !== "op" && op.type !== "idleSession" && !op.client) continue;
              const name = (op.appName && String(op.appName).trim()) || "(unnamed)";
              byApp[name] = (byApp[name] || 0) + 1;
            }
            const ranked = Object.entries(byApp).sort((a, b) => b[1] - a[1]).slice(0, 8);
            if (ranked.length > 0) {
              const appLbl = process.env.UI_LANG === "en" ? "  Connections by appName: " : "  按 appName 连接分布: ";
              print(appLbl + ranked.map(([k, v]) => k + "=" + v).join(", "));
            }
          } catch (_) {
            // ignore non-critical runtime stats error
          }
        ' 2>/dev/null || true
    fi
  fi
}

apply_linux_core() {
  if [ "$(id -u)" -ne 0 ]; then
    msg \
      "错误: Linux 宿主机请使用 sudo sh ./tune-linux-host.sh --apply (或 make tune-host) 以 root 权限执行" \
      "Error: on a Linux host, run with root privileges: sudo sh ./tune-linux-host.sh --apply (or make tune-host)"
    exit 1
  fi

  if [ -f /sys/kernel/mm/transparent_hugepage/enabled ]; then
    echo always > /sys/kernel/mm/transparent_hugepage/enabled
  fi
  if [ -f /sys/kernel/mm/transparent_hugepage/defrag ]; then
    echo defer+madvise > /sys/kernel/mm/transparent_hugepage/defrag
  fi
  if [ -f /sys/kernel/mm/transparent_hugepage/khugepaged/max_ptes_none ]; then
    echo 0 > /sys/kernel/mm/transparent_hugepage/khugepaged/max_ptes_none
  fi

  cur_maps="$(cat /proc/sys/vm/max_map_count 2>/dev/null || echo 0)"
  case "$cur_maps" in
    ''|*[!0-9]*) cur_maps=0 ;;
  esac

  mkdir -p /etc/sysctl.d
  {
    echo "# MongoDB 9.0 Production Kernel Tuning (Managed by Codd)"
    echo "vm.swappiness = 1"
    echo "vm.overcommit_memory = 1"
    if [ -f /proc/sys/vm/force_cgroup_v2_swappiness ]; then
      echo "vm.force_cgroup_v2_swappiness = 1"
    fi
    if [ -f /proc/sys/vm/zone_reclaim_mode ]; then
      echo "vm.zone_reclaim_mode = 0"
    fi
    if [ "$cur_maps" -gt 262144 ]; then
      msg \
        "# 当前系统 vm.max_map_count ($cur_maps) 已高于 262144, 保留原值不降配" \
        "# Current vm.max_map_count ($cur_maps) already exceeds 262144; keeping existing value"
    else
      echo "vm.max_map_count = 262144"
    fi
  } > /etc/sysctl.d/99-codd-mongodb.conf
  if [ "$cur_maps" -gt 262144 ]; then
    msg \
      ">>> 当前 vm.max_map_count=$cur_maps 已高于 262144, 保留系统原值不降配。" \
      ">>> Current vm.max_map_count=$cur_maps already exceeds 262144; keeping existing value."
  fi
  sysctl -p /etc/sysctl.d/99-codd-mongodb.conf >/dev/null

  if [ -d /run/systemd/system ] && [ -d /etc/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
    cat <<'EOF' > /etc/systemd/system/codd-mongodb-thp.service
[Unit]
Description=Configure Transparent Huge Pages for MongoDB 9.0 per-CPU TCMalloc
DefaultDependencies=no
After=sysinit.target local-fs.target
Before=podman.service docker.service

[Service]
Type=oneshot
ExecStart=/bin/sh -c '[ -f /sys/kernel/mm/transparent_hugepage/enabled ] && echo always > /sys/kernel/mm/transparent_hugepage/enabled || true; [ -f /sys/kernel/mm/transparent_hugepage/defrag ] && echo defer+madvise > /sys/kernel/mm/transparent_hugepage/defrag || true; [ -f /sys/kernel/mm/transparent_hugepage/khugepaged/max_ptes_none ] && echo 0 > /sys/kernel/mm/transparent_hugepage/khugepaged/max_ptes_none || true'

[Install]
WantedBy=basic.target
EOF
    systemctl daemon-reload >/dev/null 2>&1 || true
    systemctl enable codd-mongodb-thp.service >/dev/null 2>&1 || true
  fi
}

apply_tuning() {
  os_name="$(uname -s)"
  if [ "$os_name" = "Linux" ]; then
    apply_linux_core
    msg \
      ">>> Linux 宿主机 MongoDB 9.0 内核参数调优已立即生效并完成持久化。" \
      ">>> Linux host MongoDB 9.0 kernel tuning applied and persisted."
    check_kernel_view
  elif [ "$os_name" = "Darwin" ]; then
    if [ "$(id -u)" -eq 0 ]; then
      msg \
        "错误: macOS 下 Podman Linux 虚拟机归属当前普通用户, 请勿加 sudo, 直接执行: sh ./tune-linux-host.sh --apply (或 make tune-host)" \
        "Error: on macOS the Podman Linux VM belongs to the current non-root user; do not use sudo — run: sh ./tune-linux-host.sh --apply (or make tune-host)"
      exit 1
    fi
    if ! command -v podman >/dev/null 2>&1; then
      msg \
        "错误: 未找到 podman, 请先执行 brew install podman" \
        "Error: podman not found; run: brew install podman"
      exit 1
    fi
    if ! podman machine ssh 'true' >/dev/null 2>&1; then
      msg \
        "错误: Podman Linux 虚拟机尚未运行, 请先执行 podman machine start" \
        "Error: Podman Linux VM is not running; run: podman machine start"
      exit 1
    fi
    msg \
      ">>> 当前为 macOS 宿主机, 正在进入 Podman Linux 虚拟机写入 THP / sysctl / systemd 持久化调优..." \
      ">>> Detected macOS host; writing persistent THP / sysctl / systemd tuning inside Podman Linux VM..."
    podman machine ssh "sudo CODD_LANG=$UI_LANG sh -s -- --apply-linux-core" < "$0"
    msg \
      ">>> macOS Podman Linux 虚拟机内核调优已立即生效并完成持久化 (重启 podman machine 后自动保持)。" \
      ">>> macOS Podman Linux VM kernel tuning applied and persisted across VM restarts."
    check_kernel_view
  else
    msg \
      "错误: 不支持的操作系统 $os_name" \
      "Error: unsupported operating system: $os_name"
    exit 1
  fi
}

case "$MODE" in
  --help|-h)
    msg \
      "用法: sh ./tune-linux-host.sh [--check | --apply] [容器名] [.env路径] [.env.secrets路径]" \
      "Usage: sh ./tune-linux-host.sh [--check | --apply] [container] [env-file] [secrets-file]"
    ;;
  --check)
    check_kernel_view
    ;;
  --apply)
    apply_tuning
    ;;
  --apply-linux-core)
    apply_linux_core
    ;;
  *)
    msg \
      "用法: sh ./tune-linux-host.sh [--check | --apply] [容器名] [.env路径] [.env.secrets路径]" \
      "Usage: sh ./tune-linux-host.sh [--check | --apply] [container] [env-file] [secrets-file]"
    exit 1
    ;;
esac
