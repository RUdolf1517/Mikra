#!/usr/bin/env bash
set -euo pipefail
usage='Usage: bash packaging/macos-install.sh'
case ${1:-} in
  -h|--help) echo "$usage"; exit 0 ;;
esac
if (( $# )); then echo "$usage" >&2; exit 2; fi
if [[ $(uname -s) != Darwin || $(uname -m) != arm64 ]]; then
  echo 'Run this installer on Apple Silicon in a native arm64 terminal.' >&2
  exit 1
fi
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
repo=https://github.com/RUdolf1517/Mikra/releases
download() {
  curl -qfsSL --proto '=https' --proto-redir '=https' --connect-timeout 15 --max-time 180 --retry 2 "$@"
}
url=$(download --head --output /dev/null --write-out '%{url_effective}' "$repo/latest")
tag=${url#"$repo/tag/"}
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo 'Expected a stable GitHub release.' >&2; exit 1; }
pkg=mikra-$tag-macos-arm64
for file in SHA256SUMS "$pkg.tar.gz"; do
  download --output "$tmp/$file" "$repo/download/$tag/$file"
done
digest=$(awk -v file="$pkg.tar.gz" '$2 == file { print $1 }' "$tmp/SHA256SUMS")
actual=$(shasum -a 256 < "$tmp/$pkg.tar.gz")
if [[ ! $digest =~ ^[[:xdigit:]]{64}$ || $digest != "${actual%% *}" ]]; then
  echo 'Missing or invalid macOS archive checksum. Installation stopped.' >&2
  exit 1
fi
tar -xzf "$tmp/$pkg.tar.gz" -C "$tmp" "$pkg/mikra"
[[ -f "$tmp/$pkg/mikra" && ! -L "$tmp/$pkg/mikra" ]] || { echo 'Invalid archive member.' >&2; exit 1; }
MIKRA_EXPECT_VERSION=${tag#v} bash "$root/packaging/install-local.sh" "$tmp/$pkg/mikra"
