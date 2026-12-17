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
[[ -z ${OFFLINE:-} ]] || exit 7
url=${!#}
if [[ $url == */latest ]]; then
  echo "https://github.com/RUdolf1517/Mikra/releases/tag/v0.6.0"
  exit
fi
while [[ $1 != --output ]]; do shift; done
cp "$releases/${url##*/}" "$2"
MOCK
# shellcheck disable=SC2016
printf '#!/bin/sh\necho "$@" >> "$HOME/systemctl.log"\n' >"$root/tools/systemctl"
chmod +x "$root/tools/"*
pkg=mikra-v0.6.0-fedora-44-x86_64
mkdir -p "$releases/$pkg"/{packaging,data}
cp packaging/*.conf "$releases/$pkg/packaging/"
cp data/{en,ru,phrases}.txt "$releases/$pkg/data/"
echo newword >>"$releases/$pkg/data/en.txt"
# shellcheck disable=SC2016
printf '#!/bin/sh\necho mikra 0.6.0\n' >"$releases/$pkg/mikra"
chmod +x "$releases/$pkg/mikra"
(cd "$releases"; tar czf "$pkg.tar.gz" "$pkg"; sha256sum "$pkg.tar.gz" >SHA256SUMS)
bin=$HOME/.local/bin
mkdir -p "$bin" "$XDG_CONFIG_HOME/mikra"
echo custom >"$XDG_CONFIG_HOME/mikra/config.conf"
# shellcheck disable=SC2016
printf '#!/bin/sh\necho mikra 0.5.0\n' >"$bin/mikra"
chmod +x "$bin/mikra"
data=$XDG_DATA_HOME/mikra
mkdir -p "$data"
cp data/en.txt "$data/en.txt"
echo local >"$data/phrases.txt"
if OFFLINE=1 bash "$root/update"; then exit 1; fi
cmp data/en.txt "$data/en.txt"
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
# Fail the last rename after the dictionaries have been replaced.
cat >"$root/tools/mv" <<'MOCK'
#!/usr/bin/env bash
if [[ ${!#} == "$HOME/.local/bin/mikra" ]]; then
  echo "Permission denied" >&2
  exit 1
fi
exec /usr/bin/mv "$@"
MOCK
chmod +x "$root/tools/mv"
if bash "$root/update"; then exit 1; fi
rm "$root/tools/mv"
cmp data/en.txt "$data/en.txt"
[[ ! -e "$data/ru.txt" && ! -e "$data/.mikra-base-sha256" ]]
[[ $("$bin/mikra" --version) == 'mikra 0.5.0' ]]
grep -qx custom "$XDG_CONFIG_HOME/mikra/config.conf"
bash "$root/update"
[[ $("$bin/mikra" --version) == 'mikra 0.6.0' ]]
grep -qx custom "$XDG_CONFIG_HOME/mikra/config.conf"
cmp data/ru.txt "$XDG_DATA_HOME/mikra/ru.txt"
cmp "$releases/$pkg/data/en.txt" "$data/en.txt"
grep -qx local "$data/phrases.txt"
echo customword >>"$data/ru.txt"
# shellcheck disable=SC2016
printf '#!/bin/sh\necho mikra 0.5.0\n' >"$bin/mikra"
bash "$root/update"
grep -qx customword "$data/ru.txt"
cmp packaging/mikra.pipewire.conf "$XDG_CONFIG_HOME/pipewire/pipewire.conf.d/90-mikra.conf"
rm "$releases/SHA256SUMS"
bash "$root/update"
bash packaging/fedora-auto-update.sh enable
"$bin/mikra-fedora-auto-update" disable
grep -qx -- '--user enable --now mikra-update.timer' "$HOME/systemctl.log"
grep -qx -- '--user disable --now mikra-update.timer' "$HOME/systemctl.log"
bash "$root/update" --help | grep -q -- --check
if bash "$root/update" --check --voices; then exit 1; fi
if bash packaging/fedora-auto-update.sh enable extra; then exit 1; fi
# A read-only check must not need assets, a writable state directory or a lock.
export XDG_STATE_HOME="$root/read only"
bash "$root/update" --check | grep -q 'up to date'
# shellcheck disable=SC2016
printf '#!/bin/sh\necho mikra 0.5.0\n' >"$bin/mikra"
bash "$root/update" --check | grep -q '0.6.0 (available)'
[[ ! -e "$XDG_STATE_HOME" ]]
mkdir -p "$XDG_STATE_HOME/mikra"
exec 8>"$XDG_STATE_HOME/mikra/update.lock"
flock -n 8
if bash "$root/update" >"$root/log" 2>&1; then exit 1; fi
grep -q 'already running' "$root/log"
flock -u 8
mv "$bin/mikra" "$bin/original"
ln -s original "$bin/mikra"
if bash "$root/update" >"$root/log" 2>&1; then exit 1; fi
grep -q 'symlink' "$root/log"
[[ -L "$bin/mikra" ]]

# Bootstrap from a single downloaded file with an empty user profile.
export HOME="$root/new home" XDG_CONFIG_HOME="$root/new config" XDG_DATA_HOME="$root/new data"
export XDG_STATE_HOME="$root/new state"
mkdir -p "$HOME"
# shellcheck disable=SC2016
printf '#!/bin/sh\necho "$@" >> "$HOME/dnf.log"\n' >"$root/tools/dnf"
# shellcheck disable=SC2016
printf '#!/bin/sh\n[ "$1" = dnf ] || exit 1\nexec "$@"\n' >"$root/tools/sudo"
chmod +x "$root/tools/"{sudo,dnf}
cat >"$releases/$pkg/mikra" <<'MOCK'
#!/bin/sh
case "$*" in
  --version) echo mikra 0.6.0 ;;
  "voices install") [ -z "$FAIL_VOICE" ] || exit 1; echo voices >>"$HOME/voices.log" ;;
  *) exit 1 ;;
esac
MOCK
(cd "$releases"; tar czf "$pkg.tar.gz" "$pkg"; sha256sum "$pkg.tar.gz" >SHA256SUMS)
sed 's/(( EUID != 0 ))/true/' "$root/update" >"$root/bootstrap"
bash "$root/bootstrap" --setup
bin=$HOME/.local/bin
grep -q 'install -y .*pipewire-utils' "$HOME/dnf.log"
grep -qx voices "$HOME/voices.log"
grep -qx -- '--user enable --now mikra-update.timer' "$HOME/systemctl.log"
if grep -q restart "$HOME/systemctl.log"; then exit 1; fi
test -x "$bin/mikra-fedora-update"
"$bin/mikra-fedora-update" --auto status
"$bin/mikra-fedora-auto-update" disable
# User services and voice downloads should fail independently.
(
  other_home="$root/no manager"
  mkdir -p "$other_home"
  cp "$root/tools/systemctl" "$root/systemctl.good"
  printf '#!/bin/sh\nexit 1\n' >"$root/tools/systemctl"
  if HOME="$other_home" bash "$root/bootstrap" --setup >"$root/log" 2>&1; then exit 1; fi
  grep -q 'Timer not enabled' "$root/log"
  grep -qx voices "$other_home/voices.log"
  cp "$root/systemctl.good" "$root/tools/systemctl"
  if FAIL_VOICE=1 HOME="$other_home" bash "$root/bootstrap" --setup >"$root/log" 2>&1; then exit 1; fi
  grep -q 'Voice setup failed' "$root/log"
  grep -qx -- '--user enable --now mikra-update.timer' "$other_home/systemctl.log"
)
dict=$XDG_DATA_HOME/mikra/en.txt
mv "$dict" "$root/local-en"
ln -s "$root/missing" "$dict"
if "$bin/mikra-fedora-update" --repair >"$root/log" 2>&1; then exit 1; fi
grep -Fq "Broken link: $dict" "$root/log"
[[ -L $dict && ! -e $root/missing ]]
ln -sfn "$root/local-en" "$dict"
"$bin/mikra-fedora-update" --repair
[[ -L $dict && -r $dict ]]
rm "$XDG_DATA_HOME/mikra/en.txt"
echo local >"$XDG_DATA_HOME/mikra/phrases.txt"
"$bin/mikra-fedora-update" --repair
cmp "$releases/$pkg/data/en.txt" "$XDG_DATA_HOME/mikra/en.txt"
grep -qx local "$XDG_DATA_HOME/mikra/phrases.txt"
# shellcheck disable=SC2016
printf '#!/bin/sh\nexit 1\n' >"$bin/mikra"
if "$bin/mikra-fedora-update"; then exit 1; fi
"$bin/mikra-fedora-update" --repair
[[ $("$bin/mikra" --version) == 'mikra 0.6.0' ]]
# shellcheck disable=SC2016
printf '#!/bin/sh\necho mikra 9.0.0\n' >"$bin/mikra"
"$bin/mikra-fedora-update" --repair
[[ $("$bin/mikra" --version) == 'mikra 9.0.0' ]]
[[ $(wc -l <"$HOME/dnf.log") == 1 && $(wc -l <"$HOME/voices.log") == 1 ]]
