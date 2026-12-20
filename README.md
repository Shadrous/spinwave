<div align="center">

<img src="packaging/icon/spinwave.svg" width="112" alt="">

# Spinwave

**A fast, good-looking desktop client for YouTube Music Premium.**<br>
Rust under the hood, a Qt Quick UI in Material 3 Expressive on top.

![Spinwave in Ember light and Ocean dark](docs/screenshots/hero.png)

</div>

## Highlights

- **Material 3 Expressive design.** Shape-morphing buttons, a large art pane, a docked player and the app's own title bar. Five color seeds (Mono, Ember, Ocean, Forest, Orchid), each in light and dark.
- **Opens instantly.** The last sign-in result plus home, library and playlist rows come from a small metadata-only disk cache, so the app is usable before the network answers. Fresh data then replaces it in the background.
- **Picks up where you left off.** Close the app mid-song and it reopens on the same queue, paused at the same second. The song is already loaded and seeked in the background, so Play starts instantly. Both behaviours can be switched off in Settings.
- **Handles big playlists.** Playlists load page by page as you scroll, and the list is virtualized, so even a fully loaded playlist with thousands of songs only draws the rows on screen.
- **Better search.** Merges the signed-in and guest Songs results, then ranks by how well the title matches and by play count. So "Hello" finds Adele first.
- **Lyrics.** Tap the mic button and the art pane turns into the song's lyrics over a blurred, tinted cover. Timed lyrics follow the song line by line, and clicking a line plays from there.
- **Your YouTube likes.** Hearts come from your Liked Music, and liking a song here likes it on YouTube Music too.
- **Works with your OS media controls.** Spinwave integrates with MPRIS on Linux, Windows media controls and Now Playing on macOS.
- **Low-performance mode.** One switch in Settings turns off animations and next-song preloading, and draws without the graphics card, for older or busy machines.
- **Queue that makes sense.** Playing a row queues the list around it. Shuffle, repeat one/all, radio and autoplay of similar songs are all there, and the next track is prefetched so Next is instant.

<table>
<tr>
<td><img src="docs/screenshots/search.png" alt="Search, Ocean dark"></td>
<td><img src="docs/screenshots/upnext.png" alt="Up next queue, Ember light"></td>
</tr>
<tr>
<td><img src="docs/screenshots/settings.png" alt="Settings, Forest dark"></td>
<td><img src="docs/screenshots/mono.png" alt="Search, Orchid light"></td>
</tr>
</table>

## Privacy and fair use

- **Requires YouTube Music Premium.** Playback is gated on a verified Premium account. The app never removes, skips or blocks ads.
- **Streams only.** Nothing is downloaded, saved or exported. Stream URLs live in memory only and are never logged or written to disk.
- **Secrets stay in your OS keyring.** Sign-in happens in a separate browser window, so your password never touches the app. The resulting session cookie goes straight to the system keyring, and logs are redacted.
- **Lyrics come from [LRCLIB](https://lrclib.net)**, a free, open lyrics database, or else from YouTube Music. Opening the lyrics sends the song's title, artist and length to LRCLIB, and nothing about you or your account.
- **Cache is metadata only.** It holds titles, ids and artwork links. On macOS the cache lives in `~/Library/Caches/spinwave/` and settings live in `~/Library/Application Support/spinwave/`.

This is an unofficial client and is not affiliated with or endorsed by Google or YouTube.

## Installing

Download the package for your system from [GitHub Releases](https://github.com/Shadrous/spinwave/releases).

- **macOS:** Unzip the Apple silicon (`arm64`) or Intel (`x86_64`) archive and move `Spinwave.app` to Applications. Spinwave uses the native title bar, tiling, and full-screen controls, and follows the system appearance by default. The bundles are ad-hoc signed. If macOS blocks the first launch, you can approve it in System Settings → Privacy & Security.
- **Windows:** Unzip the x64 archive and run `spinwave.exe`. Browser sign-in uses Edge WebView2.
- **Linux:** Install the Flatpak bundle with `flatpak install ./Spinwave-linux-x86_64.flatpak`.

## Building

All platforms need stable Rust and Qt 6.11 or later with `qmake` on your `PATH`. Set `QMAKE` if several Qt versions are installed.

- **macOS:** Install the Xcode Command Line Tools and the Qt desktop SDK with Qt Quick. Spinwave uses Core Audio, Keychain and the system WKWebView.
- **Windows:** Use the MSVC Rust toolchain and the Qt MSVC SDK.
- **Linux:** Install the ALSA development libraries and have a Secret Service keyring running (such as GNOME Keyring). Browser sign-in also needs PyGObject and WebKitGTK 4.1.
- **Fonts:** Run `bash packaging/fetch-fonts.sh fonts` to populate the checkout with the same fonts as the packaged builds.

**Build and run**

```sh
cargo run --release
```

**Checks**

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## How it's put together

- `src/`: all logic in Rust.
  - Sign-in and keyring (`auth/`), the Premium check (`premium_gate.rs`) and streaming plus the queue (`playback/`).
  - YouTube Music home, search and library (`ytmusic/`), list models (`models/`) and theme generation (`theme.rs`).
  - The disk cache (`disk_cache.rs`) and preferences (`prefs.rs`).
- `qml/`: thin Qt Quick views and small Material 3 parts (`IconButton`, `PillButton`, `Segmented`, `Toggle`, …). Colors only come from the Rust `Theme`.

- `ui-rugkit/`: the same app on [rugkit](https://github.com/Shadrous/rugkit) instead of Qt (macOS only, not released yet). It compiles the shared files from `src/` directly, so both apps use the same sign-in, data, colors and cache. `controller/` drives them, `state.rs` holds what's on screen, `views/` draws it. The sign-in window is a separate program, `spinwave-sign-in`, so the player never loads a web view.

```sh
cd ui-rugkit
cargo build --release            # builds the player and the sign-in window
target/release/spinwave-rugkit   # --offline: cached rows only, no keyring access
./bundle-macos.sh target/app      # or package it as "Spinwave Rugkit.app"
```

Playback uses YouTube's InnerTube player API. Audio is fetched in 128 KiB ranges and held in memory only, while its song plays; `symphonia` decodes it and `cpal` plays it.

## To do

- **Run the rugkit app on Windows and Linux.** rugkit only opens windows on macOS so far. Spinwave supports macOS, Windows and Linux, so the Qt app stays until the rugkit app runs on all three. Then it replaces the Qt app, and the packages for every system are built from it.

## License

[MIT](LICENSE). Spinwave uses Qt and qtbridge under the LGPL-3.0; packaged
builds ship the Roboto and Google Sans Flex fonts (SIL OFL 1.1) and Material
Symbols (Apache 2.0), with their license texts beside them.
