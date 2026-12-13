#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp/test home" XDG_CONFIG_HOME=relative XDG_DATA_HOME=relative
bin=$HOME/.local/bin/mikra
data=$HOME/.local/share/mikra
cfg=$HOME/.config/mikra/config.conf
printf '#!/bin/sh\necho mikra 0.6.0\n' >"$tmp/test build"
setup() { bash packaging/install-local.sh "$tmp/test build"; }
setup
cmp "$tmp/test build" "$bin"
cmp data/phrases.txt "$data/phrases.txt"
cmp packaging/config.conf "$cfg"
if [[ $(uname -s) == Linux ]]; then
  cmp packaging/mikra.pipewire.conf "$HOME/.config/pipewire/pipewire.conf.d/90-mikra.conf"
else
  [[ ! -e "$HOME/.config/pipewire" ]]
fi
echo local >"$cfg"
echo edited >"$data/phrases.txt"
echo extra >>"$data/en.txt"
printf '#!/bin/sh\necho mikra 0.7.0\n' >"$tmp/test build"
setup
grep -qx local "$cfg"
grep -qx edited "$data/phrases.txt"
grep -qx extra "$data/en.txt"
printf '#!/bin/sh\necho wrong\n' >"$tmp/test build"
if setup; then exit 1; fi
[[ $("$bin" --version) == 'mikra 0.7.0' ]]

# Simulate a macOS release without touching the network or running real binaries.
export fixtures="$tmp/releases"
mkdir -p "$fixtures/tools"
pkg=mikra-v0.8.0-macos-arm64
mkdir "$fixtures/$pkg"
printf '#!/bin/sh\necho mikra 0.8.0\n' >"$fixtures/$pkg/mikra"
(cd "$fixtures" && tar czf "$pkg.tar.gz" "$pkg" && shasum -a 256 "$pkg.tar.gz" >SHA256SUMS)
cat > "$fixtures/tools/uname" <<'MOCK'
#!/bin/sh
case "$1" in
  -s) echo Darwin ;;
  -m) echo arm64 ;;
esac
MOCK
cat > "$fixtures/tools/curl" <<'MOCK'
#!/usr/bin/env bash
set -eu
url=${!#}
if [[ $url == */latest ]]; then
  echo "https://github.com/RUdolf1517/Mikra/releases/tag/v0.8.0"
  exit
fi
while [[ $1 != --output ]]; do shift; done
cp "$fixtures/${url##*/}" "$2"
MOCK
chmod +x "$fixtures/tools/"*
export PATH="$fixtures/tools:$PATH"
bash packaging/macos-install.sh
[[ $("$bin" --version) == 'mikra 0.8.0' ]]
cp "$tmp/test build" "$bin"
echo corrupt >>"$fixtures/$pkg.tar.gz"
if bash packaging/macos-install.sh; then exit 1; fi
cmp "$tmp/test build" "$bin"
