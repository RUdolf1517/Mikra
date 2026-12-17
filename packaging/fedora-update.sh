#!/usr/bin/env bash
# Install the latest compatible Mikra release for the current user.
set -euo pipefail

fail() { printf 'Mikra: %s\n' "$*" >&2; exit 1; }
usage='Usage: mikra-fedora-update [--setup | --check | --voices | --repair | --auto {enable|disable|status}]'
bin=$HOME/.local/bin
timer=mikra-update.timer
# Use a subshell so the installer's rollback handler stays intact.
enable_timer() (
  local unit_dir stage scripts unit name
  unit_dir=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user
  [[ $unit_dir == /* ]] || unit_dir=$HOME/.config/systemd/user
  [[ -f ${BASH_SOURCE[0]:-} ]] || fail 'Save the installer to a file before enabling automatic updates.'
  systemctl --user show-environment >/dev/null || fail "Timer not enabled. Run bash \"${BASH_SOURCE[0]}\" --auto enable from your desktop session."
  mkdir -p "$bin" "$unit_dir"
  stage=$(mktemp -d "$unit_dir/.mikra.XXXXXX")
  scripts=
  trap 'rm -rf -- "$stage"; if [[ -n $scripts ]]; then rm -rf -- "$scripts"; fi' EXIT
  scripts=$(mktemp -d "$bin/.mikra-scripts.XXXXXX")
  install -m 755 "${BASH_SOURCE[0]}" "$scripts/mikra-fedora-update"
  cat >"$scripts/mikra-fedora-auto-update" <<'WRAPPER'
#!/usr/bin/env bash
exec "$HOME/.local/bin/mikra-fedora-update" --auto "$@"
WRAPPER
  chmod 755 "$scripts/mikra-fedora-auto-update"
  cat >"$stage/mikra-update.service" <<'UNIT'
[Unit]
Description=Install a newer Mikra release if available

[Service]
Type=oneshot
ExecStart="%h/.local/bin/mikra-fedora-update"
NoNewPrivileges=yes
UNIT
  cat >"$stage/$timer" <<'UNIT'
[Unit]
Description=Check for a newer Mikra release daily

[Timer]
OnCalendar=daily
RandomizedDelaySec=45m
Persistent=true

[Install]
WantedBy=timers.target
UNIT
  for name in mikra-fedora-update mikra-fedora-auto-update; do
    mv -fT -- "$scripts/$name" "$bin/$name"
  done
  for unit in mikra-update.service "$timer"; do
    mv -fT -- "$stage/$unit" "$unit_dir/$unit"
  done
  systemctl --user daemon-reload
  systemctl --user enable --now "$timer"
  echo "Daily updates enabled. Check with $bin/mikra-fedora-update --auto status"
)
mode=${1:-}
if [[ $mode == --auto ]]; then
  [[ $# == 2 ]] || fail "$usage"
  case $2 in
    enable) enable_timer ;;
    disable) systemctl --user disable --now "$timer" ;;
    status) systemctl --user status "$timer" ;;
    *) fail "$usage" ;;
  esac
  exit 0
fi
if (( $# > 1 )); then fail "$usage"; fi
case $mode in
  -h|--help)
    printf '%s\n' "$usage" \
      '  --setup   Install Fedora dependencies, Mikra, Piper voices and daily updates.' \
      '  --check   Compare versions without installing or writing files.' \
      '  --voices  Install default voices after updating Mikra.' \
      '  --repair  Reinstall the release and restore missing files.' \
      '  --auto    Manage daily updates for the current user.' \
      '  No flag   Install or update Mikra without sudo or a timer change.'
    exit 0 ;;
  ""|--check|--voices|--setup|--repair) ;;
  *) fail "$usage" ;;
esac
# shellcheck source=/dev/null
. /etc/os-release
[[ ${ID:-} == fedora ]] || fail 'This updater is for Fedora.'

case $(uname -m) in
  x86_64) arch=$(uname -m) ;;
  *) fail 'No release for this CPU architecture.' ;;
esac
if [[ $mode == --setup ]]; then
  (( EUID != 0 )) || fail 'Run --setup as your normal desktop user. Only dnf needs sudo.'
  [[ -f ${BASH_SOURCE[0]:-} ]] || fail 'Save the installer to a file first.'
  command -v dnf >/dev/null || fail 'This setup requires a DNF-based Fedora installation.'
  packages=(gtk4 gtk4-layer-shell espeak-ng pipewire-utils pipewire-pulseaudio
            pulseaudio-utils wireplumber tar gzip util-linux)
  if ! command -v curl >/dev/null; then packages+=(curl); fi
  sudo dnf install -y "${packages[@]}"
fi

finish_install() {
  local result=0
  if [[ $mode == --voices || $mode == --setup ]]; then
    if ! "$bin/mikra" voices install; then
      printf 'Voice setup failed. Retry with "%s/mikra" voices install.\n' "$bin" >&2
      result=1
    fi
  fi
  if [[ $mode == --setup ]]; then
    printf 'Run "%s/mikra" check after restarting PipeWire outside any active call.\n' "$bin"
    # Run after voice setup, even when a download failed. A missing user
    # manager must not prevent the independent voice installation.
    enable_timer
  fi
  return "$result"
}

for tool in curl timeout sha256sum tar flock awk sort install mktemp ln mv; do
  command -v "$tool" >/dev/null || fail "Install $tool first."
done

config=${XDG_CONFIG_HOME:-$HOME/.config}
data=${XDG_DATA_HOME:-$HOME/.local/share}/mikra
[[ $config == /* ]] || config=$HOME/.config
[[ $data == /* ]] || data=$HOME/.local/share/mikra
state=${XDG_STATE_HOME:-$HOME/.local/state}/mikra
[[ $state == /* ]] || state=$HOME/.local/state/mikra
if [[ $mode != --check ]]; then
  mkdir -p "$state"
  exec 9>>"$state/update.lock"
  flock -n 9 || fail 'Another update is already running.'
fi

repo=https://github.com/RUdolf1517/Mikra/releases
download() {
  curl -q --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --connect-timeout 15 --max-time 180 --retry 2 "$@" || fail "Download failed: ${!#}. Check your connection or retry when the release is complete."
}
release=$(download --head --output /dev/null --write-out '%{url_effective}' "$repo/latest")
[[ $release == "$repo/tag/"* ]] || fail 'GitHub did not return a release tag.'
tag=${release#"$repo/tag/"}
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail 'GitHub did not return a stable version.'
version=${tag#v}

installed='not installed'
if [[ -L "$bin/mikra" || -d "$bin/mikra" ]]; then
  fail "Refusing to replace a symlink or directory at $bin/mikra."
fi
if [[ -x "$bin/mikra" ]]; then
  if ! reported=$(timeout 10 "$bin/mikra" --version) || [[ ! $reported =~ ^mikra\ ([0-9]+\.[0-9]+\.[0-9]+)$ ]]; then
    [[ $mode == --repair ]] || fail 'Cannot identify the installed version. Use --repair to replace a broken binary.'
  else
    installed=${BASH_REMATCH[1]}
    if [[ $(printf '%s\n' "$installed" "$version" | sort -V | tail -n 1) == "$installed" ]]; then
      if [[ $installed != "$version" || ( $mode != --repair && $mode != --setup ) ]]; then
        printf 'Mikra %s is already up to date.\n' "$installed"
        finish_install
        exit 0
      fi
    fi
  fi
fi

if [[ $mode == --check ]]; then
  printf 'Mikra: %s → %s (available)\n' "$installed" "$version"
  exit 0
fi
tmp=$(mktemp -d)
new_binary=
# Stage next to each destination so rename never crosses filesystems.
# A hard link keeps the previous inode available for rollback.
declare -a targets=() work=()
committed=0
attempted=0
cleanup() {
  local result=$? i dir
  trap - EXIT
  trap '' HUP INT TERM
  set +e
  if (( !committed )); then
    for ((i=attempted-1; i>=0; i--)); do
      dir=${work[i]}
      if [[ -e "$dir/new" ]]; then continue; fi
      if [[ -e "$dir/old" ]]; then
        mv -fT -- "$dir/old" "${targets[i]}" || {
          printf 'Mikra: recover %s from %s/old\n' "${targets[i]}" "$dir" >&2
          work[i]=''
        }
      else
        rm -f -- "${targets[i]}"
      fi
    done
  fi
  for dir in "${work[@]}"; do
    if [[ -n "$dir" ]]; then rm -rf -- "$dir"; fi
  done
  if [[ -n "$new_binary" ]]; then rm -f -- "$new_binary"; fi
  rm -rf -- "$tmp"
  exit "$result"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
prepare() {
  local src=$1 dest=$2 dir
  dir=$(mktemp -d "${dest%/*}/.mikra-stage.XXXXXX")
  work+=("$dir")
  targets+=("$dest")
  if [[ -e "$dest" || -L "$dest" ]]; then
    [[ -f "$dest" && ! -L "$dest" ]] || fail "Unexpected destination: $dest"
    ln -- "$dest" "$dir/old"
  fi
  install -m 644 "$src" "$dir/new"
}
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
reported=$(timeout 10 "$new_binary" --version) || fail 'The downloaded binary cannot run. Check Fedora runtime dependencies.'
[[ $reported == "mikra $version" ]] || fail 'The downloaded binary does not match the release.'

# Earlier releases shipped the same two stock dictionaries. On subsequent
# updates compare with the manifest of the last successful installation.
mkdir -p "$data" "$config/mikra" "$config/pipewire/pipewire.conf.d"
# Never replace a user link or silently leave an unusable installation.
pipewire=$config/pipewire/pipewire.conf.d/90-mikra.conf
for path in "$data"/{en,ru,phrases}.txt "$config/mikra/config.conf" "$pipewire"; do
  if [[ -L $path && ! -e $path ]]; then
    fail "Broken link: $path. Fix its target or remove the link, then rerun --repair."
  fi
  if [[ -e $path && ( ! -f $path || ! -r $path ) ]]; then
    fail "Expected a readable file: $path. Fix the path and rerun --repair."
  fi
done
manifest=$data/.mikra-base-sha256
for name in en.txt ru.txt; do
  [[ -s "$stage/data/$name" ]] || fail "Empty dictionary: $name"
  if [[ -L "$data/$name" ]]; then continue; fi
  if [[ -e "$data/$name" ]]; then
    [[ -f "$data/$name" ]] || fail "Not a dictionary file: $data/$name"
    if [[ -f "$manifest" ]]; then
      expected=$(awk -v file="$name" '$2 == file { print $1 }' "$manifest")
    elif [[ $name == en.txt ]]; then
      expected=1afa608053a93002f701968293a516aea97ed3098f5e584caa76b3ef019611f3
    else
      expected=de6d1fa5d662d503ceb24d4844636ecad71c94eb236c430f27b3a0d9b741d429
    fi
    actual=$(sha256sum < "$data/$name")
    if [[ ${actual%% *} != "$expected" ]]; then
      printf 'Keeping modified dictionary %s\n' "$data/$name"
      continue
    fi
  fi
  prepare "$stage/data/$name" "$data/$name"
done
(cd "$stage/data" && sha256sum en.txt ru.txt) >"$tmp/manifest"
prepare "$tmp/manifest" "$manifest"
prepare_missing() {
  if [[ ! -e "$2" && ! -L "$2" ]]; then prepare "$1" "$2"; fi
}
prepare_missing "$stage/data/phrases.txt" "$data/phrases.txt"
prepare_missing "$stage/packaging/config.conf" "$config/mikra/config.conf"
new_pipewire=0
if [[ ! -e "$pipewire" && ! -L "$pipewire" ]]; then
  prepare "$stage/packaging/mikra.pipewire.conf" "$pipewire"
  new_pipewire=1
fi
# Commit the binary last. Restore earlier files if any rename fails.
for i in "${!targets[@]}"; do
  attempted=$((i+1))
  mv -fT -- "${work[i]}/new" "${targets[i]}"
done
trap '' HUP INT TERM
mv -fT -- "$new_binary" "$bin/mikra"
committed=1
trap - HUP INT TERM
if ((new_pipewire)); then
  echo 'Outside a call, run: systemctl --user restart pipewire pipewire-pulse wireplumber'
fi
printf 'Installed Mikra %s. A running Mikra will pick up the update on restart.\n' "$version"

finish_install
