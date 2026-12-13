#!/usr/bin/env bash
# Install the latest compatible Mikra release for the current user.
set -euo pipefail

fail() { printf 'Mikra: %s\n' "$*" >&2; exit 1; }
[[ $# -eq 0 || ($# -eq 1 && $1 == --voices) ]] || fail 'Usage: mikra-fedora-update [--voices]'
install_voices=${1:-}
# shellcheck source=/dev/null
. /etc/os-release
[[ ${ID:-} == fedora ]] || fail 'This updater is for Fedora.'

case $(uname -m) in
  x86_64) arch=$(uname -m) ;;
  *) fail 'No release for this CPU architecture.' ;;
esac
for tool in curl sha256sum tar flock awk sort install; do
  command -v "$tool" >/dev/null || fail "Install $tool first."
done

bin=$HOME/.local/bin
config=${XDG_CONFIG_HOME:-$HOME/.config}
data=${XDG_DATA_HOME:-$HOME/.local/share}/mikra
state=${XDG_STATE_HOME:-$HOME/.local/state}/mikra
mkdir -p "$state"
exec 9>"$state/update.lock"
flock -n 9 || fail 'Another update is already running.'

repo=https://github.com/RUdolf1517/Mikra/releases
download() {
  curl -q --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --connect-timeout 15 --max-time 180 --retry 2 "$@"
}
release=$(download --head --output /dev/null --write-out '%{url_effective}' "$repo/latest")
[[ $release == "$repo/tag/"* ]] || fail 'GitHub did not return a release tag.'
tag=${release#"$repo/tag/"}
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail 'GitHub did not return a stable version.'
version=${tag#v}

if [[ -x "$bin/mikra" ]]; then
  installed=$("$bin/mikra" --version) || fail 'Could not identify the installed Mikra version.'
  installed=${installed#mikra }
  [[ $installed =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail 'Could not identify the installed Mikra version.'
  if [[ $(printf '%s\n' "$installed" "$version" | sort -V | tail -n 1) == "$installed" ]]; then
    printf 'Mikra %s is already up to date.\n' "$installed"
    if [[ $install_voices == --voices ]]; then "$bin/mikra" voices install; fi
    exit 0
  fi
fi

tmp=$(mktemp -d)
new_binary=
cleanup() {
  if [[ -n "$new_binary" && -e "$new_binary" ]]; then rm -- "$new_binary"; fi
  rm -r -- "$tmp"
}
trap cleanup EXIT
package="mikra-$tag-fedora-44-$arch"
archive=$package.tar.gz
download --output "$tmp/SHA256SUMS" "$repo/download/$tag/SHA256SUMS"
digest=$(awk -v file="$archive" '$2 == file || $2 == "*" file { print $1 }' "$tmp/SHA256SUMS")
if [[ -z "$digest" ]]; then
  printf 'Mikra %s has no Fedora archive for %s.\n' "$version" "$arch"
  exit 1
fi
[[ $digest =~ ^[[:xdigit:]]{64}$ ]] || fail 'Invalid or ambiguous archive checksum.'
download --output "$tmp/$archive" "$repo/download/$tag/$archive"
(cd "$tmp" && printf '%s  %s\n' "$digest" "$archive" | sha256sum --check --status) ||
  fail 'The archive checksum does not match.'

stage=$tmp/stage
mkdir "$stage"
tar -xzf "$tmp/$archive" --no-same-owner --no-same-permissions -C "$stage" --strip-components=1 -- \
  "$package/mikra" "$package/data/en.txt" "$package/data/ru.txt" "$package/data/phrases.txt" \
  "$package/packaging/config.conf" "$package/packaging/mikra.pipewire.conf"
for file in mikra data/{en,ru,phrases}.txt packaging/{config.conf,mikra.pipewire.conf}; do
  [[ -f "$stage/$file" && ! -L "$stage/$file" ]] || fail "Invalid archive member: $file"
done
# Verify on the installation filesystem. Temporary storage can be mounted noexec.
mkdir -p "$bin"
new_binary=$(mktemp "$bin/.mikra-update.XXXXXX")
install -m 755 "$stage/mikra" "$new_binary"
reported=$("$new_binary" --version) || fail 'The downloaded binary cannot run. Check Fedora runtime dependencies.'
[[ $reported == "mikra $version" ]] || fail 'The downloaded binary does not match the release.'

# Existing settings, voice packs, dictionaries and PipeWire files belong to the user.
mkdir -p "$bin" "$data" "$config/mikra" "$config/pipewire/pipewire.conf.d"
install_missing() {
  if [[ ! -e "$2" && ! -L "$2" ]]; then install -m 644 "$1" "$2"; fi
}
for name in en.txt ru.txt phrases.txt; do install_missing "$stage/data/$name" "$data/$name"; done
install_missing "$stage/packaging/config.conf" "$config/mikra/config.conf"
pipewire=$config/pipewire/pipewire.conf.d/90-mikra.conf
if [[ ! -e "$pipewire" && ! -L "$pipewire" ]]; then
  install_missing "$stage/packaging/mikra.pipewire.conf" "$pipewire"
  printf 'PipeWire setup installed. Restart PipeWire when convenient to enable the virtual microphone.\n'
fi
mv -fT -- "$new_binary" "$bin/mikra"
printf 'Installed Mikra %s. A running Mikra will pick up the update on restart.\n' "$version"

if [[ $install_voices == --voices ]]; then "$bin/mikra" voices install; fi
