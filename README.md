# Mikra

Type a sentence, press **Enter**, and people in your call hear it through a
virtual microphone. **Ctrl+Alt+Space** opens the panel over your current app.
Use **Tab** to complete a word or saved phrase, or **F4** to fix a word typed
in the wrong keyboard layout (`ghbdtn` → `привет`).

Speech synthesis and word suggestions work offline once the voices and
dictionaries are installed. Online translation is optional and off by default.

[Download a release](https://github.com/RUdolf1517/Mikra/releases/latest) ·
[First call](#first-call) · [Troubleshooting](#troubleshooting) ·
[Updates](#updates) · [Shortcuts](#use-and-configure) · [Commands](#commands)

## Install

| Platform | Install method | Microphone to select in your call |
| --- | --- | --- |
| [macOS on Apple Silicon](#macos) | Homebrew or verified arm64 archive | BlackHole 2ch |
| [Fedora 44 x86_64](#fedora) | User installation on KDE Plasma Wayland | Mikra Microphone |

### macOS

Install the [BlackHole 2ch driver](https://github.com/ExistentialAudio/BlackHole#installation-instructions)
outside a call. Driver installation can briefly interrupt system audio.

```sh
brew install --cask blackhole-2ch
```

For a Homebrew-managed installation, use the [Mikra tap](https://github.com/RUdolf1517/homebrew-mikra).

```sh
brew tap RUdolf1517/mikra
brew trust --formula RUdolf1517/mikra/mikra
brew install RUdolf1517/mikra/mikra
mikra --version
```

<details>
<summary>Install the latest macOS release directly if the tap is behind</summary>

Use this method instead of installing the formula. Download and unpack
[the current source](https://github.com/RUdolf1517/Mikra/archive/refs/heads/main.zip),
open a terminal in `Mikra-main` and run the following in Bash or zsh. The installer checks
SHA-256 and the executable version. It uses the checkout's dictionaries
and default settings for missing files.

```sh
bash packaging/macos-install.sh
export PATH="$HOME/.local/bin:$PATH"
```

</details>

Run `mikra voices install` for Yuri and Daniel. If macOS opens Accessibility
settings, finish downloading the voices there. Continue to [First call](#first-call).

### Fedora

On Fedora 44 x86_64, run the following from a desktop session as your
regular user. The installer uses sudo only for DNF. It installs runtime
packages, verifies the latest release checksum and version, sets up the
virtual microphone, downloads the Russian and English Piper voices, and
enables daily updates with a systemd user timer.

```sh
curl -qfsSL --proto '=https' --proto-redir '=https' --retry 2 \
  https://raw.githubusercontent.com/RUdolf1517/Mikra/main/packaging/fedora-update.sh \
  -o fedora-update.sh && bash fedora-update.sh --setup
```

From a checkout, run `bash packaging/fedora-update.sh --setup`. Save the
script as a file so the timer can keep a local copy. To install manually
without a timer, install dependencies and run the downloaded script as follows.

```sh
sudo dnf install gtk4 gtk4-layer-shell espeak-ng pipewire-utils pipewire-pulseaudio pulseaudio-utils wireplumber curl tar gzip util-linux
bash fedora-update.sh --voices
```

Omit `--voices` for eSpeak NG only. Add `~/.local/bin` to your PATH if needed.

| Shell | Command |
| --- | --- |
| Bash or zsh | `export PATH="$HOME/.local/bin:$PATH"` (add it to your shell profile to keep it) |
| fish | `fish_add_path ~/.local/bin` |

After the first install, restart PipeWire **outside a call**. This interrupts
active audio sessions. Skip this step on subsequent updates unless the
installer reports a new PipeWire configuration.

```sh
systemctl --user restart pipewire pipewire-pulse wireplumber
```

Mikra registers its shortcut with KDE and adds an autostart entry at launch.
Remove any old manual KDE shortcut for `mikra toggle` to avoid conflicts.

## First call

1. Run `mikra check`, then launch `mikra`. Keep your headphones or speakers as the system output.
2. In your calling app, select **BlackHole 2ch** on macOS or **Mikra Microphone** on Fedora as the input.
3. Press **Ctrl+Alt+Space**, type a short sentence and press **Enter**. Watch the calling app's input meter.
4. To hear the same signal locally, open the panel and press **F3** before speaking. Press **F3** again to stop monitoring.

## Troubleshooting

Run `mikra check` first. On Fedora it synthesizes a short phrase for each
configured language without playing it and checks the virtual microphone
route and mute state. Run `mikra check --audio` outside a live call to send
a spoken test to the selected device. In automatic mode this sends Russian
and English separately. Watch the input meter in your calling app to check
reception. With the default Fedora setup, the test also compares the loudness pattern of the test phrase
with the signal recorded from `mikra_microphone` in memory. It never saves the recording. Keep other audio
off that source during the test. Custom sinks and macOS require a manual meter
check. Use F3 in the panel for local monitoring.

If automatic Piper or RHVoice synthesis fails, Mikra tries eSpeak NG for
that utterance and prints the error to the terminal. An explicitly selected
voice stays pinned. Clear its setting to re-enable automatic selection.


| Symptom | What to check |
| --- | --- |
| The input meter moves but I hear nothing | Local monitoring is off by default. Try F3 (Fn+F3 on some Macs) and allow microphone access if prompted. |
| Fedora has no virtual microphone | Run `pactl list short sinks` and look for `mikra_sink`. Check `~/.config/pipewire/pipewire.conf.d/90-mikra.conf`, then restart PipeWire as above. |
| No sound on macOS | Run `say -a '?'` to check for BlackHole 2ch and `say -v '?'` to check installed voices. |
| Voice sounds wrong | Run `mikra voices`, check `voice_ru` and `voice_en` in `mikra settings`, then run `mikra check`. |
| Old version after an update | Check `command -v mikra` and `mikra --version`. Quit the running panel with Ctrl+Q and relaunch the intended binary. |
| Release download fails | Wait for both archives and SHA256SUMS on the release page, then retry. Never bypass a failed checksum. |

## Updates

On Fedora with Mikra 0.6.0 or later, run `mikra updates install`. For older
versions, rerun the Fedora installer. It keeps edited dictionaries, phrases,
voices, settings and PipeWire configuration. Each replacement uses a local
rename. If a replacement fails, the updater rolls back earlier replacements.

After `--setup`, manage the installation with the same script. You can also
use `bash packaging/fedora-update.sh` from a checkout.

```sh
~/.local/bin/mikra-fedora-update --check         # compare versions only
~/.local/bin/mikra-fedora-update                 # install a newer version now
~/.local/bin/mikra-fedora-update --repair        # replace a broken binary and restore missing files
~/.local/bin/mikra-fedora-update --auto status
~/.local/bin/mikra-fedora-update --auto disable
~/.local/bin/mikra-fedora-update --auto enable
journalctl --user -u mikra-update.service -n 40
```

Voice installation and timer activation run independently. If one fails,
`--setup` returns an error and prints the command to retry that step.
`--repair` preserves working symlinks. If a link is broken, fix its target
or remove the link and run `--repair` again to restore the stock file.

The timer runs without sudo and skips the voice downloads. It works independently
of in-app notifications. Run the latest downloaded script with `--auto enable`
to refresh the timer and its updater. Restart Mikra to use the new binary.

On macOS, `mikra updates install` prints Homebrew instructions. For a direct
installation repeat the archive steps above. For Homebrew run the following.

```sh
brew update
brew upgrade RUdolf1517/mikra/mikra
```

Quit with **Ctrl+Q**, check `mikra --version` and start `mikra` again.

## Build from source

Use Rust and Cargo 1.85 or later. Install Xcode Command Line Tools on macOS.
On Fedora add `gcc cargo rust gtk4-devel gtk4-layer-shell-devel` to the runtime
packages above. From the repository root run the following.

```sh
cargo build --release --locked
bash packaging/install-local.sh
~/.local/bin/mikra check
```

The installer replaces the executable and creates missing data and settings
files. Existing dictionaries and phrases are kept. Follow the platform steps
above for the audio driver or PipeWire restart and voice installation.

## Commands

```sh
mikra                                   # run the panel
mikra check                             # validate paths, voices and the audio target
mikra check --audio                     # send a spoken test to the configured output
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

Run `mikra check` to validate the paths, voices, and audio target. On macOS, `say -a '?'` lists output devices and `say -v '?'` lists voices. On Fedora, `pactl list short sinks` and `espeak-ng --voices` list the available sink IDs and voices. `mikra settings` (or the **Cmd+,** / **Ctrl+,** shortcut inside the panel) opens `config.conf` in your editor, creating it from the example on first use.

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

Mikra synthesizes phrases with their punctuation. Automatic language selection switches voices between words in different scripts. An explicit language keeps one voice. Long drafts split at sentence or word boundaries. On Fedora, Mikra prepares the next part during playback and shares one player across adjacent parts at the same sample rate. It keeps up to two Piper processes ready and releases them on exit or configuration reload. The panel closes when speech starts. A new submission interrupts the previous one. An audio error reopens the panel and preserves the draft.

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

Mikra prefers male voices by default. On macOS, if the preferred voice is missing, automatic selection uses another installed voice in the same language. On macOS, download **Yuri** for Russian and **Daniel** for English; on Fedora, run `mikra voices install` to download the offline Piper neural speech engine and natural **dmitri** (`ru_RU-dmitri-medium`) + **ryan** (`en_US-ryan-medium`) voices, or run `mikra voices install yuriy bdl` for lightweight compact synthetic **RHVoice** voices (**Yuriy** + **Bdl**, matching the crisp synthetic character of macOS compact Yuri on low-end hardware), with `eSpeak NG` kept as an offline fallback. Set `voice_ru` and `voice_en` in `config.conf` to select a specific installed voice (for example `yuriy` / `bdl`, or `denis`, `ruslan`, `irina`, `alan`, `lessac`), or set `robotic = true` to flatten Piper's neural prosody into a uniform mechanical delivery.

**Voices.** List what your system provides and install the ones Mikra wants without digging through system panels:

```sh
mikra voices                     # list installed and available voices
mikra voices install             # macOS: Yuri + Daniel; Fedora: Piper + dmitri (ru) + ryan (en)
mikra voices install --force dmitri  # Fedora: replace a damaged Piper model after a synthesis test
mikra voices install yuriy bdl   # Fedora: compact synthetic RHVoice voices (Yuriy + Bdl)
mikra voices install denis       # download a specific voice by name
```

On Fedora, `mikra voices install dmitri` also checks that Piper starts.
If the bundled engine fails this check, Mikra tests the replacement before
switching and prints the backup path of the old engine. Use `--force` to
download a fresh copy of the voice model even if it passes the synthesis test.

On macOS the download runs through the system speech daemon in the background (or opens **System Settings → Accessibility → Spoken Content** if automatic download is unavailable). On Fedora, `mikra voices install` downloads standalone speech engines and voice packs into `~/.local/share/mikra/` so speech runs completely offline.

**Saved phrases and triggers.** Add suggestion phrases directly in `config.conf` with `phrase = Добрый день, коллеги!` or `phrase.проверка = Секунду, сейчас проверю.` (typing either the phrase prefix or `проверка` offers the phrase for `Tab` completion, and configured phrases appear first when the panel opens). For one-step spoken shortcuts, add `trigger.пауза = Одну минуту, пожалуйста, я скоро вернусь.` — typing `пауза` previews the prepared text and pressing Enter speaks it directly (case-sensitive, surrounding spaces ignored).

**Language prefix and translation (`>code`).** Start an input with `>ru`, `>en`, `>he`, `>de`, `>es`, or `>fr` (for example `>en Привет!` or `>de Hallo`) to speak in that target language without ever reading the prefix aloud. Only a `>` at the start of the line acts as a prefix; `>` inside regular text is spoken normally. If the text is already in the target language, Mikra speaks it directly offline. To translate across languages over HTTPS, opt in explicitly with `mikra translate enable` (or set `translate = true` in `config.conf`): Mikra previews the target language and translated text in the panel so you can press `Tab` to edit the translation or `Enter` to speak it, and keeps the draft open with an explanation if a language code, voice, network request, or audio target is unavailable.

**Speech cache.** On Fedora, up to 8 MiB of recent PCM data stays in memory within the configured cache size. A background worker saves new entries on disk. Set `cache_mb = 0` to disable both audio caches. The voice models themselves use separate memory.

 Mikra caches synthesized utterances in `$XDG_CACHE_HOME/mikra` (default `~/.cache/mikra`) keyed by text, voice/engine, language, speech `rate`, and `robotic` mode, so repeated words, saved phrases, and triggers play back immediately without re-synthesizing or using stale audio after settings change. Set `cache_mb` (default `64`, `0` disables caching) to bound disk usage with automatic eviction of older entries, set `cache_warmup = true` to pre-synthesize `phrases.txt`, `phrase.*`, and `trigger.*` in the background on startup, or manage the cache from the CLI with `mikra cache`, `mikra cache warm`, and `mikra cache clear`.

**Monitoring.** Press `F3` to hear the virtual microphone through your current system playback device. On macOS, allow microphone access when prompted. On Fedora, monitoring uses `Mikra Microphone` and requires the `mikra_sink` audio target. Choose headphones or speakers as the system output. Monitoring is off at launch unless you set `monitor_on_start = true`.

**Typing indicator.** Run `mikra typing enable` or set `typing_sound = true` to send a short click into the virtual microphone whenever you insert a character. A paste or input-method commit plays one click. Cursor movement, deletions, and selecting a suggestion stay silent. Press `F3` to hear the virtual microphone locally. Use `mikra typing test` to preview a click.

For a size check, run `wc -c < target/release/mikra`. Installed speech engines, UI libraries, drivers and [dictionaries](data/ATTRIBUTION.md) are separate from the executable.

**Updates.** Run `mikra updates` to check manually or set `update_interval_hours` to 1–168 to enable background checks. Use `mikra updates open` for the changelog and archive, `mikra updates later` to pause reminders for 24 hours or `mikra updates skip` to skip the current release. Checks use `curl`.


**Additional languages.** Run `mikra languages` to list available packs. Install or refresh German, Spanish, French, or Hebrew with `mikra languages install he` (or `de`, `es`, `fr`). With the default `language = auto`, Mikra automatically detects Russian, English, and Hebrew by script (on macOS, install Apple's Hebrew voice with `mikra voices install Carmit`; on Fedora, `eSpeak NG` speaks `he` out of the box, or set `voice_he` to a custom Piper `.onnx` model). For dedicated single-language mode, set `language = he` (or `de`, `es`, `fr`) in `config.conf`. Set `dictionary` or `dictionary_he` to use your own UTF-8 word list and `voice` or `voice_he` to pick an installed voice. Use `mikra languages remove he` to remove a downloaded list. The lists are adapted from [FrequencyWords](https://github.com/hermitdave/FrequencyWords/tree/525f9b560de45753a5ea01069454e72e9aa541c6/content/2018) under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/), shortened to 2,500 entries with counts removed. Installed dictionaries and voices work offline.

## Native integration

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

## Homebrew release automation

Set the Mikra Actions secret `HOMEBREW_TAP_TOKEN` to a fine-grained token
with Contents read/write access to `RUdolf1517/homebrew-mikra`. After the
release job uploads checksums it verifies the macOS archive and updates the
URL, version and SHA-256 in `Formula/mikra.rb`. Without the secret the job
skips this step. Rerunning an older release cannot downgrade the formula.


To preview a formula without writing to the tap, authenticate the GitHub CLI
and place the macOS archive and SHA256SUMS in `dist/`. Use the matching tag.

```sh
python3 packaging/update_homebrew.py v0.6.0 dist --dry-run
```
