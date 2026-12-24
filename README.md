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
- **Like and file** (optional): the + adds the track to your Liked Songs and turns into a
  check mark when it is already there. The button next to it lists your playlists, with
  their pictures and your folders: tick one or several. See [Likes and playlists](#likes-and-playlists).
- **Place**: left or right of the Dock; next to it, in the middle of the free space or at
  the edge of the screen. The menu is in the menu bar, or a right-click on the panel.
- **Fit**: when the Dock grows, the panel moves and drops what no longer fits: volume,
  then title, then previous and next, then the like and playlist buttons.

| Dock | Ponton |
| --- | --- |
| At the bottom | Beside it, at the same height |
| On the left or right | Above or below it, upright: cover and buttons |
| Hidden automatically | Appears and disappears with it |
| Full-screen app | Hidden, like the Dock |

No analytics. Without likes and playlists, Ponton needs no account: it talks to the Spotify
app on your Mac, and only connects to Spotify's image servers to fetch the cover art.

## Likes and playlists

The Spotify app does not share these with other apps, so Ponton asks Spotify's servers.
Spotify limits apps like this one to a few accounts each, so you create your own ID. It
takes two minutes and a Premium account:

1. In the [Spotify dashboard](https://developer.spotify.com/dashboard), click "Create app".
2. Under "Redirect URIs", add `http://127.0.0.1:8921/callback`. Tick "Web API" and save.
3. In Ponton's menu, choose "Connect likes and playlists…", paste the "Client ID", then
   accept in the browser. Ponton never needs the "Client secret".

Ponton only removes what it has just added: click again to undo. It never touches a like
or a playlist entry that was there before. It also checks the playlist first, so a track
is not added twice.

The Web API knows nothing about folders. Ponton reads them, and your custom order, in the
files the Spotify app keeps on your Mac, without changing anything. This format is not
documented: if Spotify changes it, the list stays complete but without folders.

The access Spotify grants is kept in `~/Library/Application Support/Ponton/spotify.json`,
unencrypted and readable by your Mac account only. It covers likes and playlists, and lasts
six months. "Disconnect likes and playlists" in the menu deletes it.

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
| `src/library.rs` | Likes and playlists, through the Spotify Web API |
| `src/shelf.rs` | Playlist order and folders, from the Spotify app's files |
| `src/picker.rs` | The playlist list and the window that asks for the ID |
| `src/sample.rs` | Drawing sheet, debug builds only |
| `paquet/` | Icon and packaging |
| `site/` | Website |

Comments are in French.

## License

[MIT](LICENSE)
