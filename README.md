# Mikra

Mikra turns typed text into speech and sends it to a virtual microphone. A global shortcut opens a centered keyboard-driven panel with Russian and English word completions and saved phrases.

## Install

Mikra targets macOS on Apple Silicon and Fedora with KDE Plasma on Wayland. It uses installed system libraries and speech engines. Build with Rust and Cargo (1.85 or later).

- **macOS** — Install the Xcode Command Line Tools and the [BlackHole 2ch virtual audio driver](https://github.com/ExistentialAudio/BlackHole#installation-instructions). With Homebrew, run `brew install --cask blackhole-2ch`. Installing the driver can briefly interrupt system audio. Install Russian and English system voices if needed.
- **Fedora** — Install `gcc cargo gtk4-devel gtk4-layer-shell-devel espeak-ng pipewire-utils pipewire-pulseaudio pulseaudio-utils wireplumber`.

Build and install for the current user from the project directory:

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

On **macOS**, run `~/.local/bin/mikra` to start the resident utility. In your calling or recording app choose **BlackHole 2ch** as the microphone. Keep your usual speakers or headphones selected for system output.

On **Fedora**, install the PipeWire configuration once:

```sh
mikra_config="${XDG_CONFIG_HOME:-$HOME/.config}"
mkdir -p "$mikra_config/pipewire/pipewire.conf.d"
install -m 644 packaging/mikra.pipewire.conf \
    "$mikra_config/pipewire/pipewire.conf.d/90-mikra.conf"
systemctl --user restart pipewire pipewire-pulse wireplumber
```

In Plasma's keyboard shortcut settings add a custom command `/home/your-user/.local/bin/mikra toggle` using your actual absolute path. Bind it to `Ctrl+Alt+Space` or another combination. The first invocation launches Mikra and opens the panel. Choose **Mikra Microphone** in your calling or recording app.

Run `~/.local/bin/mikra check` to validate the paths, voices, and audio target. On macOS, `say -a '?'` lists output devices and `say -v '?'` lists voices. On Fedora, `pactl list short sinks` and `espeak-ng --voices` list the available sink IDs and voices.

## Use and configure

| Key | Action |
| --- | --- |
| Ctrl+Alt+Space | Show or hide the panel |
| ↑ / ↓ | Select a suggestion |
| Tab | Insert the selected suggestion |
| Enter | Speak the current text |
| Escape | Hide and keep the draft |
| Ctrl+Q | Exit Mikra |

The panel closes when speech starts. A new submission interrupts the previous one. An audio error reopens the panel and preserves the draft.

Edit `$XDG_CONFIG_HOME/mikra/config.conf` (default `~/.config/mikra/config.conf`) and restart Mikra to apply changes. The [example configuration](packaging/config.conf) lists every option. On Fedora set the global shortcut in Plasma and the other shortcuts in this file. Relative dictionary and phrase paths are resolved next to the config. Dictionary files have one word per UTF-8 line, in preferred order. Phrase files have one phrase per line.

For a size check, run `wc -c < target/release/mikra`. Installed speech engines, UI libraries, drivers and [dictionaries](data/ATTRIBUTION.md) are separate from the executable.
