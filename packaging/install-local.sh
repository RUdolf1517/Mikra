#!/usr/bin/env bash
# Install a local build or an unpacked release without replacing user data.
set -euo pipefail
usage='Usage: bash packaging/install-local.sh [path-to-mikra]'
case ${1:-} in
  -h|--help) echo "$usage"; exit 0 ;;
esac
if (( $# > 1 )); then echo "$usage" >&2; exit 2; fi
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
binary=${1:-$root/target/release/mikra}
if [[ $# == 0 && -x "$root/mikra" ]]; then binary=$root/mikra; fi
bin=$HOME/.local/bin
config=${XDG_CONFIG_HOME:-$HOME/.config}
data=${XDG_DATA_HOME:-$HOME/.local/share}
[[ $config == /* ]] || config=$HOME/.config
[[ $data == /* ]] || data=$HOME/.local/share
mkdir -p "$bin"
if [[ -L "$bin/mikra" || -d "$bin/mikra" ]]; then
  echo "Refusing to replace a symlink or directory at $bin/mikra" >&2
  exit 1
fi
stage=$(mktemp -d "$bin/.mikra-install.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
install -m 755 "$binary" "$stage/mikra"
version=$("$stage/mikra" --version)
[[ $version =~ ^mikra\ [0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo 'Invalid Mikra binary' >&2; exit 1; }

if [[ -n ${MIKRA_EXPECT_VERSION:-} && $version != "mikra $MIKRA_EXPECT_VERSION" ]]; then
  echo 'The binary version does not match the release.' >&2
  exit 1
fi

seed() {
  local src=$1 dest=$2
  if [[ -e "$dest" || -L "$dest" ]]; then return; fi
  mkdir -p "${dest%/*}"
  install -m 644 "$src" "$dest"
}
for file in en.txt ru.txt phrases.txt; do
  seed "$root/data/$file" "$data/mikra/$file"
done
seed "$root/packaging/config.conf" "$config/mikra/config.conf"
if [[ $(uname -s) == Linux ]]; then
  seed "$root/packaging/mikra.pipewire.conf" "$config/pipewire/pipewire.conf.d/90-mikra.conf"
fi
mv -f "$stage/mikra" "$bin/mikra"
printf 'Installed %s in %s. Run "%s/mikra" check.\n' "$version" "$bin" "$bin"
