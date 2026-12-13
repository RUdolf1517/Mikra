# Mikra

Mikra turns typed text into speech and sends it to a virtual microphone. A global shortcut opens a centered keyboard-driven panel with Russian and English word completions and saved phrases.

## Install

Mikra targets macOS on Apple Silicon and Fedora x86_64 with KDE Plasma on Wayland. It uses installed system libraries and speech engines.

### macOS (Apple Silicon)

Install Mikra from the [Homebrew tap](https://github.com/RUdolf1517/homebrew-mikra), add the [BlackHole 2ch virtual audio driver](https://github.com/ExistentialAudio/BlackHole#installation-instructions) (installing the driver can briefly interrupt system audio), and download the default voices:

```sh
brew tap RUdolf1517/mikra
brew trust --formula RUdolf1517/mikra/mikra
brew install RUdolf1517/mikra/mikra
brew install --cask blackhole-2ch
mikra voices install
mikra check
mikra
```

In your calling or recording app choose **BlackHole 2ch** as the microphone. Keep your usual speakers or headphones selected for system output.

### Fedora x86_64 (KDE Plasma on Wayland, `fish`)

1. Install the runtime packages:

```fish
sudo dnf install gtk4 gtk4-layer-shell espeak-ng pipewire-utils pipewire-pulseaudio pulseaudio-utils wireplumber curl
```

2. Download the latest Fedora `x86_64` release archive and install Mikra for the current user:

```fish
cd /tmp
set tag (curl -fsSLI -o /dev/null -w '%{url_effective}' https://github.com/RUdolf1517/Mikra/releases/latest | string replace -r '.*/tag/' '')
curl -fLO https://github.com/RUdolf1517/Mikra/releases/download/$tag/mikra-$tag-fedora-44-x86_64.tar.gz
tar -xzf mikra-$tag-fedora-44-x86_64.tar.gz
cd mikra-$tag-fedora-44-x86_64

set -q XDG_CONFIG_HOME; and set cfg $XDG_CONFIG_HOME; or set cfg ~/.config
set -q XDG_DATA_HOME; and set data $XDG_DATA_HOME/mikra; or set data ~/.local/share/mikra

mkdir -p ~/.local/bin $data $cfg/mikra $cfg/pipewire/pipewire.conf.d
install -m 755 mikra ~/.local/bin/mikra
install -m 644 data/en.txt data/ru.txt data/phrases.txt $data/
test -e $cfg/mikra/config.conf; or install -m 644 packaging/config.conf $cfg/mikra/config.conf
fish_add_path ~/.local/bin
```

3. Enable the PipeWire virtual microphone once, download the natural neural voices (`dmitri` + `ryan`), clean up `/tmp`, and start Mikra:

```fish
install -m 644 packaging/mikra.pipewire.conf $cfg/pipewire/pipewire.conf.d/90-mikra.conf
systemctl --user restart pipewire pipewire-pulse wireplumber
cd ~; rm -rf /tmp/mikra-$tag-fedora-44-x86_64*
mikra voices install
mikra check
mikra
```

4. Mikra registers `hotkey` from `~/.config/mikra/config.conf` (`Ctrl+Alt+Space` by default) directly with KDE Plasma's global shortcut service (`kglobalaccel`), adds an autostart entry so the shortcut stays active after reboot, and reloads `config.conf` automatically when saved. Choose **Mikra Microphone** in your calling or recording app.

### Update

Run `mikra updates install` on **Fedora x86_64** to install the latest stable
release in `~/.local/bin`. On **macOS** the command prints the Homebrew commands.
Older versions without this subcommand can use the following commands from
the repository root or a Fedora release containing the updater scripts.

```sh
bash packaging/fedora-update.sh
~/.local/bin/mikra check
```

The updater verifies the release SHA256SUMS and executable version before
replacing the user binary. It refreshes unmodified English and Russian dictionaries
and preserves custom dictionaries, phrases, configuration, voices and PipeWire files.
Each file is replaced by a same-filesystem rename. If a replacement fails,
the updater restores earlier files before exiting. Use `--voices` to install default voices too.
Quit Mikra with Ctrl+Q and launch it again to use the new binary.
If the updater created the PipeWire configuration, restart PipeWire before
checking audio. This interrupts active audio sessions.

```sh
systemctl --user restart pipewire pipewire-pulse wireplumber
```

Optional daily updates use a systemd user timer. Run
`bash packaging/fedora-auto-update.sh enable` once. Use
`~/.local/bin/mikra-fedora-auto-update status` or
`~/.local/bin/mikra-fedora-auto-update disable` to manage it.
The timer installs stable releases independently of notification preferences.
Running processes continue using their current version until restarted.

If you previously added a manual `mikra toggle` command in **System Settings → Keyboard → Shortcuts** on `v0.4.2` or earlier, remove that manual entry so it does not conflict with the `hotkey` registered automatically from `config.conf`.

On **macOS** (Homebrew), update the tap formula and restart Mikra:

```sh
pkill mikra || true
brew update
brew upgrade RUdolf1517/mikra/mikra
mikra -V
mikra
```

### Build from source

Build with Rust and Cargo (1.85 or later). On macOS install the Xcode Command Line Tools; on Fedora install `gcc cargo rust gtk4-devel gtk4-layer-shell-devel` in addition to the runtime packages above. From the project directory (POSIX `sh` / `bash`):

```sh
cargo build --release --locked
mikra_config="${XDG_CONFIG_HOME:-$HOME/.config}"
mikra_data="${XDG_DATA_HOME:-$HOME/.local/share}/mikra"
mkdir -p "$HOME/.local/bin" "$mikra_data" "$mikra_config/mikra"
install -m 755 target/release/mikra "$HOME/.local/bin/mikra"
install -m 644 data/{en,ru,phrases}.txt "$mikra_data/"
test -e "$mikra_config/mikra/config.conf" ||
    install -m 644 packaging/config.conf "$mikra_config/mikra/config.conf"
```

On Fedora under POSIX `sh` / `bash`, install the PipeWire configuration once with:

```sh
mikra_config="${XDG_CONFIG_HOME:-$HOME/.config}"
mkdir -p "$mikra_config/pipewire/pipewire.conf.d"
install -m 644 packaging/mikra.pipewire.conf \
    "$mikra_config/pipewire/pipewire.conf.d/90-mikra.conf"
systemctl --user restart pipewire pipewire-pulse wireplumber
```

Mikra ships a single binary with a standard command line. Flags come first, then a subcommand:

```sh
mikra                                   # run the panel
mikra check                             # validate paths, voices and the audio target
mikra toggle                            # show or hide the panel (Fedora global shortcut)
mikra updates [install | open | later | skip]     # check or manage release updates
mikra languages [install | remove CODE]  # manage extra language packs (de, es, fr, he)
mikra voices [list | install NAME...]    # list or install speech voices
mikra cache [status | clear | warm]      # inspect, clear or warm the speech cache
mikra translate [status | enable | disable] # manage >code translation consent
mikra typing [status | enable | disable | test] # manage or test the typing cue
mikra settings                          # open the configuration file in your editor
mikra -i | --info                       # what Mikra is and what it promises
mikra --check-deps                      # external programs Mikra needs at run time
mikra -V | --version                    # version, one line
mikra -h | --help                       # this help
```

Run `~/.local/bin/mikra check` to validate the paths, voices, and audio target. On macOS, `say -a '?'` lists output devices and `say -v '?'` lists voices. On Fedora, `pactl list short sinks` and `espeak-ng --voices` list the available sink IDs and voices. `mikra settings` (or the **Cmd+,** / **Ctrl+,** shortcut inside the panel) opens `config.conf` in your editor, creating it from the example on first use.

## Use and configure

| Key | Action |
| --- | --- |
| Ctrl+Alt+Space | Show or hide the panel |
| ↑ / ↓ | Select a suggestion |
| Tab | Insert the selected suggestion |
| Enter | Speak the current text |
| Escape | Hide and keep the draft |
| Ctrl+Q | Exit Mikra |
| F3 | Toggle virtual microphone monitoring |
| F4 | Convert the word at the caret or the previous word |
| F5 | Convert the entire draft, keeping its language prefix |
| Cmd+, (macOS) / Ctrl+, (Fedora) | Open settings (the configuration file) |

Mikra speaks words one at a time in their original order. The panel closes when speech starts. A new submission interrupts the previous one. An audio error reopens the panel and preserves the draft.

On Mac keyboards with media keys, use `Fn+F3` to toggle monitoring.

**Keyboard layout.** When a word has no direct dictionary match, Mikra
tries the other physical layouts locally. Type `ghbdtn` and press Tab to
accept `привет`. Install `mikra languages install he` for Hebrew suggestions.
Set `layout_word`, `layout_line` and `layout_pair` in `config.conf` to change
the keys or choose `ru-en` (default), `ru-he` or `en-he`. Manual conversion
works without dictionaries. It leaves the system keyboard unchanged.
For example, F5 converts `>ru Ghbdtn, vbh!` to `>ru Привет, мир!`.
On a Mac you may need Fn with the function keys.

Mikra displays three suggestions by default. Set `suggestions` to a number from 3 to 9 in the config. Prefix matches take priority, followed by close matches for a single typo. Mikra fills any remaining slots with punctuation variants of the draft or ready-to-use phrases.

Edit `$XDG_CONFIG_HOME/mikra/config.conf` (default `~/.config/mikra/config.conf`); saving `config.conf` reloads shortcuts, voices, and phrases automatically. Copy the [example configuration](packaging/config.conf) there if needed. Relative dictionary and phrase paths are resolved next to the config. Dictionary and phrase files contain one UTF-8 entry per line.

Mikra defaults to male voices. On macOS, download **Yuri** for Russian and **Daniel** for English; on Fedora, run `mikra voices install` to download the offline Piper neural speech engine and natural **dmitri** (`ru_RU-dmitri-medium`) + **ryan** (`en_US-ryan-medium`) voices, or run `mikra voices install yuriy bdl` for lightweight compact synthetic **RHVoice** voices (**Yuriy** + **Bdl**, matching the crisp synthetic character of macOS compact Yuri on low-end hardware), with `eSpeak NG` kept as an offline fallback. Set `voice_ru` and `voice_en` in `config.conf` to select a specific installed voice (for example `yuriy` / `bdl`, or `denis`, `ruslan`, `irina`, `alan`, `lessac`), or set `robotic = true` to flatten Piper's neural prosody into a uniform mechanical delivery.

**Voices.** List what your system provides and install the ones Mikra wants without digging through system panels:

```sh
mikra voices                     # list installed and available voices
mikra voices install             # macOS: Yuri + Daniel; Fedora: Piper + dmitri (ru) + ryan (en)
mikra voices install yuriy bdl   # Fedora: compact synthetic RHVoice voices (Yuriy + Bdl)
mikra voices install denis       # download a specific voice by name
```

On macOS the download runs through the system speech daemon in the background (or opens **System Settings → Accessibility → Spoken Content** if automatic download is unavailable). On Fedora, `mikra voices install` downloads standalone speech engines and voice packs into `~/.local/share/mikra/` so speech runs completely offline.

**Saved phrases and triggers.** Add suggestion phrases directly in `config.conf` with `phrase = Добрый день, коллеги!` or `phrase.проверка = Секунду, сейчас проверю.` (typing either the phrase prefix or `проверка` offers the phrase for `Tab` completion, and configured phrases appear first when the panel opens). For one-step spoken shortcuts, add `trigger.пауза = Одну минуту, пожалуйста, я скоро вернусь.` — typing `пауза` previews the prepared text and pressing Enter speaks it directly (case-sensitive, surrounding spaces ignored).

**Language prefix and translation (`>code`).** Start an input with `>ru`, `>en`, `>he`, `>de`, `>es`, or `>fr` (for example `>en Привет!` or `>de Hallo`) to speak in that target language without ever reading the prefix aloud. Only a `>` at the start of the line acts as a prefix; `>` inside regular text is spoken normally. If the text is already in the target language, Mikra speaks it directly offline. To translate across languages over HTTPS, opt in explicitly with `mikra translate enable` (or set `translate = true` in `config.conf`): Mikra previews the target language and translated text in the panel so you can press `Tab` to edit the translation or `Enter` to speak it, and keeps the draft open with an explanation if a language code, voice, network request, or audio target is unavailable.

**Speech cache.** Mikra caches synthesized utterances in `$XDG_CACHE_HOME/mikra` (default `~/.cache/mikra`) keyed by text, voice/engine, language, speech `rate`, and `robotic` mode, so repeated words, saved phrases, and triggers play back immediately without re-synthesizing or using stale audio after settings change. Set `cache_mb` (default `64`, `0` disables caching) to bound disk usage with automatic eviction of older entries, set `cache_warmup = true` to pre-synthesize `phrases.txt`, `phrase.*`, and `trigger.*` in the background on startup, or manage the cache from the CLI with `mikra cache`, `mikra cache warm`, and `mikra cache clear`.

**Monitoring.** Press `F3` to hear the virtual microphone through your current system playback device. On macOS, allow microphone access when prompted. On Fedora, monitoring uses `Mikra Microphone` and requires the `mikra_sink` audio target. Choose headphones or speakers as the system output. Monitoring is off at launch unless you set `monitor_on_start = true`.

**Typing indicator.** Run `mikra typing enable` or set `typing_sound = true` to send a short click into the virtual microphone whenever you insert a character. A paste or input-method commit plays one click. Cursor movement, deletions, and selecting a suggestion stay silent. Press `F3` to hear the virtual microphone locally. Use `mikra typing test` to preview a click.

For a size check, run `wc -c < target/release/mikra`. Installed speech engines, UI libraries, drivers and [dictionaries](data/ATTRIBUTION.md) are separate from the executable.

**Updates.** Run `mikra updates` to check manually or set `update_interval_hours` to 1–168 to enable background checks. Use `mikra updates open` for the changelog and archive, `mikra updates later` to pause reminders for 24 hours or `mikra updates skip` to skip the current release. Checks use `curl`.


**Additional languages.** Run `mikra languages` to list available packs. Install or refresh German, Spanish, French, or Hebrew with `mikra languages install he` (or `de`, `es`, `fr`). With the default `language = auto`, Mikra automatically detects Russian, English, and Hebrew by script (on macOS, install Apple's Hebrew voice with `mikra voices install Carmit`; on Fedora, `eSpeak NG` speaks `he` out of the box, or set `voice_he` to a custom Piper `.onnx` model). For dedicated single-language mode, set `language = he` (or `de`, `es`, `fr`) in `config.conf`. Set `dictionary` or `dictionary_he` to use your own UTF-8 word list and `voice` or `voice_he` to pick an installed voice. Use `mikra languages remove he` to remove a downloaded list. The lists are adapted from [FrequencyWords](https://github.com/hermitdave/FrequencyWords/tree/525f9b560de45753a5ea01069454e72e9aa541c6/content/2018) under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/), shortened to 2,500 entries with counts removed. Installed dictionaries and voices work offline.

### Native integration

Mikra builds its panel, shortcut handlers and audio bridge entirely from Rust.
The system ABI declarations live in `src/linux/ffi.rs` and `src/macos/`.
Linux links GTK4 Layer Shell before GTK4 and uses GIO for KDE and portal shortcuts.
Apple Silicon builds link AppKit, Carbon and Core Audio through the system SDK.
The plist in `native/` supplies the microphone permission description.

Run `cargo test --locked` for the portable checks. CI also starts the macOS
application, drives the Linux panel under an isolated Wayland compositor and
records the PipeWire microphone and monitor. To check a Mac with BlackHole
installed, select headphones as the system output and run
`cargo test --locked cached_audio_replays_and_cancels -- --ignored`.

### Homebrew release automation

Set the Mikra Actions secret `HOMEBREW_TAP_TOKEN` to a fine-grained token
with Contents read/write access to `RUdolf1517/homebrew-mikra`. After the
release job uploads checksums it verifies the macOS archive and updates the
URL, version and SHA-256 in `Formula/mikra.rb`. Without the secret the job
skips this step. Rerunning an older release cannot downgrade the formula.
