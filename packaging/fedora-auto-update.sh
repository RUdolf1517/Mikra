#!/usr/bin/env bash
# Compatibility entry point for older checkout instructions.
set -euo pipefail
case ${1:-} in
  -h|--help) echo 'Usage: mikra-fedora-auto-update {enable|disable|status}'; exit 0 ;;
esac
dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
updater=$dir/fedora-update.sh
[[ -f $updater ]] || updater=$dir/mikra-fedora-update
exec bash "$updater" --auto "$@"
