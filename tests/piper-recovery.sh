#!/usr/bin/env bash
# Offline integration test. Pass a Linux Mikra binary as the first argument.
set -euo pipefail
binary=${1:-target/release/mikra}
root=$(mktemp -d)
trap 'rm -rf -- "$root"' EXIT
export HOME=$root XDG_CONFIG_HOME=$root/config XDG_DATA_HOME=$root/data XDG_CACHE_HOME=$root/cache
export PATH="$root:$PATH"
data=$XDG_DATA_HOME/mikra
mkdir -p "$data"/{voices,piper} "$XDG_CONFIG_HOME/mikra"
cp data/*.txt "$data/"
model=$data/voices/ru_RU-dmitri-medium.onnx
truncate -s 2048 "$model"
echo 'corrupt configuration' >"$model.json"
cat >"$root/curl" <<'MOCK'
#!/usr/bin/env bash
set -eu
while [[ $1 != -o ]]; do shift; done
case $3 in
  *.json) echo '{"audio":{"sample_rate":22050}}' >"$2" ;;
  *.onnx) truncate -s 4096 "$2" ;;
  *) exit 1 ;;
esac
MOCK
cat >"$data/piper/piper" <<'MOCK'
#!/usr/bin/env python3
import io, os, sys, wave
sys.stdin.readline()
if os.getenv("BROKEN"):
    sys.exit(1)
buf = io.BytesIO()
with wave.open(buf, "wb") as w:
    w.setparams((1, 2, 22050, 0, "NONE", ""))
    w.writeframes(b"\x08\x04"*4096)
sys.stdout.buffer.write(buf.getvalue())
MOCK
chmod +x "$root/curl" "$data/piper/piper"
printf 'language = ru\nvoice_ru = dmitri\nphrases = /dev/null\nphrase = Добрый день\nphrase = Пока\n' >"$XDG_CONFIG_HOME/mikra/config.conf"
if BROKEN=1 "$binary" voices install dmitri; then exit 1; fi
grep -qx 'corrupt configuration' "$model.json"
[[ $(stat -c %s "$model") == 2048 ]]
"$binary" voices install dmitri
grep -q 22050 "$model.json"
[[ $(stat -c %s "$model") == 4096 ]]
"$binary" voices install --force dmitri
"$binary" cache warm
"$binary" cache status | grep -Eq 'Cached entries: +2 '

# Replay the exact PCM sent by the player through a mock 48 kHz monitor.
cat >"$root/pactl" <<'MOCK'
#!/bin/sh
echo '1 mikra_sink'
echo '2 mikra_microphone'
MOCK
cat >"$root/pw-play" <<'MOCK'
#!/bin/sh
cat >"$HOME/pcm.tmp"
mv "$HOME/pcm.tmp" "$HOME/pcm"
MOCK
cat >"$root/pw-record" <<'MOCK'
#!/usr/bin/env python3
import os, sys, time
from pathlib import Path
if os.getenv("NOISE"):
    sys.stdout.buffer.write(b"\x00\x04"*48000)
else:
    path = Path.home() / "pcm"
    while not path.exists():
        time.sleep(0.01)
    sys.stdout.buffer.write(path.read_bytes())
MOCK
chmod +x "$root/pactl" "$root/pw-play" "$root/pw-record"
sed -i 's/22050/48000/g; s/w.writeframes.*/w.writeframes(b"".join((x*256).to_bytes(2,"little")*960 for x in [0,2,7,0,4,0,9,1,1,0,8,2,3,7,0,0]))/' "$data/piper/piper"
sed -i s/22050/48000/ "$model.json"
timeout 10 "$binary" check --audio
if NOISE=1 timeout 10 "$binary" check --audio >"$root/error" 2>&1; then exit 1; fi
grep -q 'Test speech not detected' "$root/error"
