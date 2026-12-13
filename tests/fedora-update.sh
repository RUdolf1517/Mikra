#!/usr/bin/env bash
# Run offline with isolated user directories, release fixtures and systemctl.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export HOME="$root/test home" XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data"
export XDG_STATE_HOME="$root/state" PATH="$root/tools:$PATH" releases="$root/releases"
mkdir -p "$root/tools" "$releases"
sed 's@^\. /etc/os-release@ID=fedora@' packaging/fedora-update.sh >"$root/update"
cat >"$root/tools/curl" <<'MOCK'
#!/usr/bin/env bash
set -eu
url=${!#}
if [[ $url == */latest ]]; then
  echo "https://github.com/RUdolf1517/Mikra/releases/tag/v0.6.0"
  exit
fi
while [[ $1 != --output ]]; do shift; done
cp "$releases/${url##*/}" "$2"
MOCK
printf '#!/bin/sh\necho "$@" >> "$HOME/systemctl.log"\n' >"$root/tools/systemctl"
chmod +x "$root/tools/"*
pkg=mikra-v0.6.0-fedora-44-x86_64
mkdir -p "$releases/$pkg"/{packaging,data}
cp packaging/*.conf "$releases/$pkg/packaging/"
cp data/{en,ru,phrases}.txt "$releases/$pkg/data/"
printf '#!/bin/sh\necho mikra 0.6.0\n' >"$releases/$pkg/mikra"
chmod +x "$releases/$pkg/mikra"
(cd "$releases"; tar czf "$pkg.tar.gz" "$pkg"; sha256sum "$pkg.tar.gz" >SHA256SUMS)
bin=$HOME/.local/bin
mkdir -p "$bin" "$XDG_CONFIG_HOME/mikra"
echo custom >"$XDG_CONFIG_HOME/mikra/config.conf"
printf '#!/bin/sh\necho mikra 0.5.0\n' >"$bin/mikra"
chmod +x "$bin/mikra"
mv "$releases/SHA256SUMS" "$root/good"
for digest in missing "$(printf '%064d  %s.tar.gz' 0 "$pkg")"; do
  echo "$digest" >"$releases/SHA256SUMS"
  if bash "$root/update"; then exit 1; fi
  [[ $("$bin/mikra" --version) == 'mikra 0.5.0' ]]
done
# A valid checksum alone does not prove that the binary matches the tag.
sed -i 's/0.6.0/0.4.0/' "$releases/$pkg/mikra"
mv "$releases/$pkg.tar.gz" "$root/good.tar.gz"
(cd "$releases"; tar czf "$pkg.tar.gz" "$pkg"; sha256sum "$pkg.tar.gz" >SHA256SUMS)
if bash "$root/update"; then exit 1; fi
[[ $("$bin/mikra" --version) == 'mikra 0.5.0' ]]
if compgen -G "$bin/.mikra-update.*" >/dev/null; then exit 1; fi
mv "$root/good.tar.gz" "$releases/$pkg.tar.gz"
mv "$root/good" "$releases/SHA256SUMS"
bash "$root/update"
[[ $("$bin/mikra" --version) == 'mikra 0.6.0' ]]
grep -qx custom "$XDG_CONFIG_HOME/mikra/config.conf"
cmp data/ru.txt "$XDG_DATA_HOME/mikra/ru.txt"
cmp packaging/mikra.pipewire.conf "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/90-mikra.conf"
rm "$releases/SHA256SUMS"
bash "$root/update"
bash packaging/fedora-auto-update.sh enable
"$bin/mikra-fedora-auto-update" disable
grep -qx -- '--user enable --now mikra-update.timer' "$HOME/systemctl.log"
grep -qx -- '--user disable --now mikra-update.timer' "$HOME/systemctl.log"
