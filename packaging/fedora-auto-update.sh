#!/usr/bin/env bash
set -euo pipefail

timer=mikra-update.timer
usage='Usage: mikra-fedora-auto-update {enable|disable|status}'
[[ $# == 1 ]] || { echo "$usage" >&2; exit 2; }
case $1 in
  -h|--help) echo "$usage"; exit 0 ;;
  enable)
    source_path=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
    bin=$HOME/.local/bin
    updater=$source_path/fedora-update.sh
    [[ -f "$updater" ]] || updater=$source_path/mikra-fedora-update
    [[ -f "$updater" ]] || { echo 'Place the two Fedora updater scripts in the same directory.' >&2; exit 1; }
    unit_dir=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
    [[ $unit_dir == /* ]] || unit_dir=$HOME/.config/systemd/user
    systemctl --user show-environment >/dev/null || {
      echo 'Cannot reach the systemd user manager. Run this from your desktop session.' >&2
      exit 1
    }
    mkdir -p "$bin" "$unit_dir"
    if [[ ! "$updater" -ef "$bin/mikra-fedora-update" ]]; then
      install -m 755 "$updater" "$bin/mikra-fedora-update"
    fi
    if [[ ! "${BASH_SOURCE[0]}" -ef "$bin/mikra-fedora-auto-update" ]]; then
      install -m 755 "${BASH_SOURCE[0]}" "$bin/mikra-fedora-auto-update"
    fi
    stage=$(mktemp -d "$unit_dir/.mikra.XXXXXX")
    trap 'rm -rf -- "$stage"' EXIT
    cat > "$stage/mikra-update.service" <<'UNIT'
[Unit]
Description=Install a newer Mikra release if available

[Service]
Type=oneshot
ExecStart=%h/.local/bin/mikra-fedora-update
UNIT
    cat > "$stage/$timer" <<'UNIT'
[Unit]
Description=Check for a newer Mikra release daily

[Timer]
OnCalendar=daily
RandomizedDelaySec=45m
Persistent=true

[Install]
WantedBy=timers.target
UNIT
    for unit in mikra-update.service "$timer"; do
      mv -fT -- "$stage/$unit" "$unit_dir/$unit"
    done
    systemctl --user daemon-reload
    systemctl --user enable --now "$timer"
    ;;
  disable) systemctl --user disable --now "$timer" ;;
  status) systemctl --user status "$timer" ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
