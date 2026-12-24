# Ponton

A small native macOS app, written in Rust, that uses the empty space beside the Dock.
First thing moored there: Spotify, with cover art, controls and volume.

![Ponton's Spotify panel to the left of a Dock](docs/ponton.png)

**[ponton.toevenstay.com](https://ponton.toevenstay.com/en/)** · [Français](README.fr.md)

## Install

macOS 14.4 or later, Apple Silicon, with the Spotify app:

```sh
curl -fsSL https://ponton.toevenstay.com/install.sh | sh
```

Or download [Ponton.dmg](https://github.com/ToEvenStay/ponton/releases/latest/download/Ponton.dmg)
and drag Ponton to Applications. The app is not signed with a paid Apple developer
account, so macOS blocks the first launch of a copy downloaded in a browser: allow
it in System Settings, Privacy & Security, "Open Anyway".

Then click "Connect Spotify" in the panel and accept the macOS request. That is the only
permission: Ponton needs neither Accessibility nor Screen Recording. After an update,
macOS may ask again: without a paid certificate, it treats each version as a new app.

## What it does

- **Listen**: previous, pause, next. Click the progress bar to move through the track,
  or the cover to open Spotify.
- **Volume**: use the slider, click the speaker to mute, or scroll anywhere on the panel.
  It changes Spotify's volume, not your Mac's.
- **Place**: left or right of the Dock; next to it, in the middle of the free space or at
  the edge of the screen. The menu is in the menu bar, or a right-click on the panel.
- **Fit**: when the Dock grows, the panel moves and drops what no longer fits: volume,
  then title, then buttons.

| Dock | Ponton |
| --- | --- |
| At the bottom | Beside it, at the same height |
| On the left or right | Above or below it, upright: cover and buttons |
| Hidden automatically | Appears and disappears with it |
| Full-screen app | Hidden, like the Dock |

No account, no analytics. Ponton talks to the Spotify app on your Mac, and only connects
to Spotify's image servers to fetch the cover art.

## Limits

- macOS has no public way to ask where the Dock is. Ponton uses private functions of the
  system: it cannot be on the App Store, and a macOS update may break it.
- macOS does not reserve the space beside the Dock when the Dock hides itself or sits on
  a side: the panel then floats above your windows.
- Ponton is not affiliated with Spotify, a trademark of Spotify AB.

## Build

    cargo test
    ./paquet/creer-app.sh            # dist/Ponton.dmg
    ./paquet/creer-app.sh --local    # dist/Ponton.app, signed with your certificate

You need [Rust](https://rustup.rs) and the Xcode command line tools. With `--local`,
macOS keeps the permission from one build to the next.

`cargo run -- --draw sheet.png cover.jpg` draws the panel in every size, without a Dock
or Spotify. `ponton --dock` prints the Dock as Ponton sees it.

| File | Role |
| --- | --- |
| `src/app.rs` | Follows the Dock, listens to Spotify, runs the menu |
| `src/dock.rs` | Finds the Dock |
| `src/layout.rs` | Decides what fits and where the panel goes |
| `src/board.rs` | Draws the player and handles clicks |
| `src/backdrop.rs` | How bright the background is, to pick a readable ink |
| `src/panel.rs` | The glass window |
| `src/spotify.rs` | Talks to Spotify through Apple events |
| `src/sample.rs` | Drawing sheet, debug builds only |
| `paquet/` | Icon and packaging |
| `site/` | Website |

Comments are in French.

## License

[MIT](LICENSE)
