<p align="center">
  <img src="packaging/MusicWindow.svg" alt="Red app icon with a play button and an Apple silhouette" width="132">
</p>

<h1 align="center">Youtube Music Desktop</h1>

<p align="center">
  The official YouTube Music site in a lightweight, titlebar-free Mac window.
</p>

<p align="center">
  <a href="https://github.com/ponder2000/youtube-music-desktop/releases/latest"><strong>Download for Apple Silicon</strong></a>
  · <a href="#build-from-source">Build from source</a>
  · <a href="https://github.com/ponder2000/youtube-music-desktop/actions/workflows/macos-release.yml">Release builds</a>
</p>

<p align="center"><strong>macOS 14+</strong> · <strong>Apple Silicon</strong> · <strong>Rust + system WebKit</strong></p>

![The app showing YouTube Music Home in a rounded, titlebar-free Mac window](docs/images/app-screenshot.png)

## Install

1. Download **`Youtube-Music-Desktop-macos-arm64.zip`** from the [latest release](https://github.com/ponder2000/youtube-music-desktop/releases/latest).
2. Unzip it, move **Youtube Music.app** to **Applications**, and open it.

Each release includes a SHA-256 checksum. To verify the download, put the ZIP and its `.sha256` file in the same folder and run `shasum -a 256 -c Youtube-Music-Desktop-macos-arm64.zip.sha256` there.

### If macOS says “Youtube Music” Not Opened

GitHub builds are ad-hoc signed and not notarized, so Gatekeeper may block the first launch. If you downloaded the app from this repository’s release page and verified the checksum, follow [Apple’s Open Anyway instructions](https://support.apple.com/en-us/102445#openanyway):

1. After trying to open the app, click **Done** on the warning.
2. Open **System Settings → Privacy & Security**, scroll to **Security**, and click **Open Anyway** for **Youtube Music**.
3. Confirm **Open** in the next prompt.

This exception applies only to this app. Releases that open without it require Apple Developer ID signing and notarization.

## Using the app

- **Move the window** by dragging its thin rounded rim. Navigation, full screen, and **Open in Browser** are in the **View** menu.
- **Open Settings** with **⌘,** for Open at Login, Clear Cache, and Delete All Data. Clear Cache preserves sign-in cookies; Delete All Data resets the app’s local WebKit profile.
- **No network at launch** runs a lightweight connectivity check before loading and again before every retry. Offline, or if YouTube Music serves its cached offline page, the built-in “No internet connection” screen appears instead of WebKit’s error page. It retries in the background with a growing delay and opens YouTube Music by itself once the network answers; **Retry now** skips the wait.
- **Synced lyrics** are available in **View → Show Lyrics** (⌘L). The panel follows playback, and clicking a line seeks there.
- **Full screen** is **View → Toggle Full Screen** (⌃⌘F). While full screen, an **Exit Full Screen** button sits at the top right of the page.
- **See loading without a layout shift.** Native Liquid Glass indicators appear on macOS 26 and later, with a blurred material on older versions. Scrollbars are hidden while scrolling remains available.

The app respects YouTube Music’s cache headers. It reuses cacheable resources; it doesn’t keep an offline copy of the site. Closing the window keeps the current WebView alive for Dock reopen. Quit ends the session.

## Sign in with a password

1. Click **Sign in** or choose **View → Sign In to This App…**.
2. If Google prompts for a passkey, choose **Try another way**, then **Enter your password**.
3. Complete any Google verification prompt, such as approving sign-in on your phone.

Password-based sign-in has been verified in the app. Passkeys and other sign-in methods haven’t been verified. **Sign In in Default Browser…** only signs in that browser.

## Lyrics

**View → Show Lyrics** (⌘L) opens a glass panel over the player. Lyrics come from [LRCLIB](https://lrclib.net), a free, open lyrics database, and follow the song line by line; clicking a line seeks to it. Only the track title and artist leave your Mac. Requests identify the app as `Youtube Music Desktop` with this repository’s URL, as LRCLIB asks.

The lookup tries the reported artist, then the title alone, then a free-text search, and accepts the closest duration. If only plain text exists, it is shown without highlighting or seeking. Word-level sync, translations, romanization, and custom themes are not included yet. The panel is an app feature, not part of YouTube Music; song lyrics remain the property of their rights holders.

## Build from source

Install Apple’s Xcode command-line tools and [rustup](https://rustup.rs/). From the repo root:

```sh
make build
open 'target/bundle/Youtube Music.app'
```

`rust-toolchain.toml` pins Rust and the ARM64 target. The build uses `Cargo.lock` and verifies the bundle’s architecture, minimum macOS version, and ad-hoc signature.

## Development and releases

Development happens on `dev`. When a build is ready to ship, merge `dev` into `main` through a pull request.

Pushes to `dev` don’t publish releases. Every update to `main` runs formatting, Clippy, and Rust tests on a GitHub-hosted Apple Silicon Mac. A successful build publishes the app ZIP and checksum to [GitHub Releases](https://github.com/ponder2000/youtube-music-desktop/releases), tagged with its commit SHA.

Run the native fixture locally from a macOS GUI login:

```sh
./scripts/package.sh --fixture
python3 scripts/fixture.py
```

For a live, signed-out smoke check of the release build:

```sh
log=$(mktemp)
open -n -W --stdout "$log" 'target/bundle/Youtube Music.app' --args --smoke
grep -Fx 'webview smoke passed' "$log"
```

The smoke check verifies that the live Music page loads; it doesn’t verify Google sign-in or playback. See the [verification plan](docs/implementation-plan.md) for details.

---

Developed by [@chotathanos on X](https://x.com/chotathanos). An unofficial Mac wrapper, independent of YouTube and Google.
