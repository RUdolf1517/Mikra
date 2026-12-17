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
  *.tar.gz) cp "$HOME/engine.tar.gz" "$2" ;;
  *.json) echo '{"audio":{"sample_rate":22050}}' >"$2" ;;
  *.onnx) truncate -s 4096 "$2" ;;
  *) exit 1 ;;
esac
MOCK
cat >"$data/piper/piper" <<'MOCK'
#!/usr/bin/env python3
import io, os, sys, wave
if "--version" in sys.argv:
    print("1.2.0")
    sys.exit(0)
sys.stdin.readline()
if os.getenv("BROKEN"):
    sys.exit(1)
buf = io.BytesIO()
with wave.open(buf, "wb") as w:
    w.setparams((1, 2, 22050, 0, "NONE", ""))
    w.writeframes(b"\x08\x04"*4096)
if os.getenv("SILENT_FIRST") and not os.path.exists(os.environ["HOME"] + "/retried"):
    open(os.environ["HOME"] + "/retried", "w").close()
    sys.stdout.buffer.write(buf.getvalue()[:44] + bytes(8192))
    sys.exit(0)
sys.stdout.buffer.write(buf.getvalue())
sys.stdout.buffer.flush()
if os.getenv("SILENT_SECOND") and sys.stdin.readline():
    sys.stdout.buffer.write(buf.getvalue()[:44] + bytes(8192))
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
# Neither a failed startup probe nor a broken archive may erase the old engine.
mkdir -p "$root/archive/piper"
cp "$data/piper/piper" "$root/archive/piper/"
chmod -x "$data/piper/piper"
echo retained >"$data/piper/local"
printf '#!/bin/sh\nexit 1\n' >"$root/archive/piper/broken"
chmod +x "$root/archive/piper/broken"
tar -C "$root/archive" -czf "$root/engine.tar.gz" --transform=s/broken/piper/ piper/broken
if "$binary" voices install --force dmitri; then exit 1; fi
grep -qx retained "$data/piper/local"
tar -C "$root/archive" -czf "$root/engine.tar.gz" piper/piper
"$binary" voices install --force dmitri
test -x "$data/piper/piper"
grep -qx retained "$data"/piper-backup-*/piper/local
# A valid WAV with a silent second response needs the same retry as EOF.
SILENT_FIRST=1 SILENT_SECOND=1 "$binary" cache warm
test -f "$HOME/retried"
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
    sys.stdout.buffer.write(bytes(96 * int(os.getenv("DELAY_MS", "0"))) + path.read_bytes())
MOCK
chmod +x "$root/pactl" "$root/pw-play" "$root/pw-record"
sed -i 's/22050/48000/g; s/w.writeframes.*/w.writeframes(b"".join((x*256).to_bytes(2,"little")*960 for x in [0,2,7,0,4,0,9,1,1,0,8,2,3,7,0,0]))/' "$data/piper/piper"
sed -i s/22050/48000/ "$model.json"
for delay in 0 5 10 15; do
  rm -f "$HOME/pcm"
  DELAY_MS=$delay timeout 10 "$binary" check --audio
done
if NOISE=1 timeout 10 "$binary" check --audio >"$root/error" 2>&1; then exit 1; fi
grep -q 'Test speech not detected' "$root/error"
