<div align="center">

<img src="packaging/icon/spinwave.svg" width="112" alt="">

# Spinwave

**A fast, good-looking desktop client for YouTube Music Premium.**<br>
Native Rust from the sound to the pixels, in Material 3 Expressive.

![Spinwave playing a song, Ocean dark](docs/screenshots/hero.png)

</div>

## Highlights

- **Material 3 Expressive design.** A large art pane, a docked player and rounded, tinted surfaces. Five color seeds (Mono, Ember, Ocean, Forest, Orchid), each in light and dark.
- **Opens instantly.** The last sign-in result plus home, library and playlist rows come from a small metadata-only disk cache, so the app is usable before the network answers. Fresh data then replaces it in the background.
- **Picks up where you left off.** Close the app mid-song and it reopens on the same queue, paused at the same second. Both behaviours can be switched off in Settings.
- **Handles big playlists.** Playlists load page by page as you scroll, and the list is virtualized, so even a fully loaded playlist with thousands of songs only draws the rows on screen.
- **Better search.** Merges the signed-in and guest Songs results, then ranks by how well the title matches and by play count. So "Hello" finds Adele first.
- **Lyrics.** Tap the mic button and the art pane turns into the song's lyrics over a blurred, tinted cover. Timed lyrics follow the song line by line, and clicking a line plays from there.
- **Your YouTube likes.** Hearts come from your Liked Music, and liking a song here likes it on YouTube Music too.
- **Works with your OS media controls.** Media keys and Now Playing control Spinwave.
- **Low-performance mode.** One switch in Settings turns off animations, the big cover and next-song preloading, for older or busy machines.
- **Queue that makes sense.** Playing a row queues the list around it. Shuffle, repeat one/all, and radio are all there. The next song loads ahead, with shuffle too, so it starts right after the last one.

<table>
<tr>
<td><img src="docs/screenshots/upnext.png" alt="Up next queue, Ember light"></td>
<td><img src="docs/screenshots/settings.png" alt="Settings, Forest dark"></td>
</tr>
</table>

## Privacy and fair use

- **Requires YouTube Music Premium.** Playback is gated on a verified Premium account. The app never removes, skips or blocks ads.
- **Streams only.** Nothing is downloaded, saved or exported. Stream URLs live in memory only and are never logged or written to disk.
- **Secrets stay in your OS keyring.** Sign-in happens in a separate browser window, so your password never touches the app. The resulting session cookie goes straight to the system keyring, and logs are redacted.
- **Lyrics come from [LRCLIB](https://lrclib.net)**, a free, open lyrics database, or else from YouTube Music. Opening the lyrics sends the song's title, artist and length to LRCLIB, and nothing about you or your account.
- **Cache is metadata only.** It holds titles, ids and artwork links. On macOS the cache lives in `~/Library/Caches/spinwave/` and settings live in `~/Library/Application Support/spinwave/`; on Windows they are in `%LOCALAPPDATA%\spinwave` and `%APPDATA%\spinwave`.

This is an unofficial client and is not affiliated with or endorsed by Google or YouTube.

## Installing

Get the [latest release](https://github.com/Shadrous/spinwave/releases/latest).

**macOS 13 or later**

1. Download `Spinwave-macos-arm64.zip` for Apple silicon or `Spinwave-macos-x86_64.zip` for Intel.
2. Unzip it and move `Spinwave.app` to Applications.

The bundles are ad-hoc signed. If macOS blocks the first launch, you can approve it in System Settings → Privacy & Security.

**Windows 10 or 11 (64-bit), from 0.2.1**

1. Download `Spinwave-windows-x64.zip` and unzip it where you want to keep it.
2. Run `spinwave.exe` in the `Spinwave` folder. Keep the files together.

The app isn't signed, so SmartScreen may warn at the first launch: choose More info → Run anyway. Signing in uses Microsoft's WebView2, which Windows 11 has and most Windows 10 PCs do too.

**Linux:** not yet (see [To do](#to-do)). The last package is in [0.1.2](https://github.com/Shadrous/spinwave/releases/tag/v0.1.2), the previous, Qt-based app, which isn't updated anymore.

Spinwave uses each system's own window controls and follows its light or dark appearance by default.

## Building

You need stable Rust 1.98 or later, and the Xcode Command Line Tools on macOS or the Visual Studio C++ build tools on Windows.

```sh
bash packaging/fetch-fonts.sh fonts                 # once: the fonts the app uses
SPINWAVE_FONTS=fonts cargo run --release
bash packaging/macos/bundle.sh target/dist          # package it as Spinwave.app
bash packaging/windows/bundle.sh target/dist        # on Windows, from Git Bash
```

`cargo run --release -- --offline` shows cached lists only, without the keychain or the network.

**Checks**

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## How it's put together

Everything is Rust, drawn with [rugkit](https://github.com/Shadrous/rugkit).

- `controller/` drives the app, `state.rs` holds what's on screen and `views/` draws it.
- Sign-in and keyring are in `auth/`, the Premium check in `premium_gate.rs`, and streaming plus the queue in `playback/`.
- `ytmusic/` loads YouTube Music's home, search and library.
- The sign-in window is a separate program, `spinwave-sign-in`, so the player never loads a web view.

Playback uses YouTube's InnerTube player API. Audio is fetched in 128 KiB ranges and held in memory only, while its song plays; `symphonia` decodes it and `cpal` plays it.

## To do

- **Linux.** rugkit runs on macOS and Windows so far. Once it does on Linux, Spinwave follows.

## License

[MIT](LICENSE). Packaged builds ship the Roboto and Google Sans Flex fonts (SIL OFL 1.1) and Material
Symbols (Apache 2.0), with their license texts beside them.
