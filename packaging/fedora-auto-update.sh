#!/usr/bin/env bash
set -euo pipefail

timer=mikra-update.timer
case ${1:-} in
  enable)
    [[ $# -eq 1 ]] || exit 2
    source_path=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
    bin=$HOME/.local/bin
    updater=$source_path/fedora-update.sh
    [[ -f "$updater" ]] || updater=$source_path/mikra-fedora-update
    [[ -f "$updater" ]] || { echo 'Place the two Fedora updater scripts in the same directory.' >&2; exit 1; }
    unit_dir=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
    mkdir -p "$bin" "$unit_dir"
    if [[ ! "$updater" -ef "$bin/mikra-fedora-update" ]]; then
      install -m 755 "$updater" "$bin/mikra-fedora-update"
    fi
    if [[ ! "${BASH_SOURCE[0]}" -ef "$bin/mikra-fedora-auto-update" ]]; then
      install -m 755 "${BASH_SOURCE[0]}" "$bin/mikra-fedora-auto-update"
    fi
    cat > "$unit_dir/mikra-update.service" <<'UNIT'
[Unit]
Description=Install a newer Mikra release if available

[Service]
Type=oneshot
ExecStart=%h/.local/bin/mikra-fedora-update
UNIT
    cat > "$unit_dir/$timer" <<'UNIT'
[Unit]
Description=Check for a newer Mikra release daily

[Timer]
OnCalendar=daily
RandomizedDelaySec=45m
Persistent=true

[Install]
WantedBy=timers.target
UNIT
    systemctl --user daemon-reload
    systemctl --user enable --now "$timer"
    ;;
  disable) [[ $# -eq 1 ]] && systemctl --user disable --now "$timer" ;;
  status) [[ $# -eq 1 ]] && systemctl --user status "$timer" ;;
  *) echo 'Usage: mikra-fedora-auto-update {enable|disable|status}' >&2; exit 2 ;;
esac
