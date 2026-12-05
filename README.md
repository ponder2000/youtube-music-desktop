# Music Window

A native Apple Silicon Mac window for the official YouTube Music site. The app uses the system WKWebView with a persistent profile for the site and requires macOS 14 or later.

**Current compatibility blocker:** YouTube Music serves an unsupported-browser page to stock WKWebView, even when the navigation returns HTTP 200. In-app listening is blocked. Use **Open in Browser**, or use a separate Dock app via [Safari’s Add to Dock](https://support.apple.com/en-us/104996) or [Chrome’s YouTube Music install option](https://support.google.com/youtubemusic/answer/9231765?co=GENIE.Platform%3DDesktop#zippy=%2Cyoutube-music-installable-web-app).

## Build and run

On an Apple Silicon Mac, install the Xcode command-line tools and [rustup](https://rustup.rs/). From the repository root:

```sh
rustup toolchain install 1.100.1 --profile minimal \
  --component rustfmt,clippy --target aarch64-apple-darwin
scripts/package.sh
open 'target/bundle/Music Window.app'
```

Packaging builds the locked dependencies for `aarch64-apple-darwin` with a macOS 14.0 deployment target, assembles a fresh bundle, signs it ad hoc for local use, and verifies its plist, architecture, minimum OS, and signature. The pinned Rust toolchain, lockfile, and deployment target make the build repeatable; the installed Apple SDK also affects the output. Ad hoc signing does not provide notarized distribution.

Music Window opens at the YouTube Music Home URL and preserves site data across app restarts. Back, Forward and Reload live in the native macOS title bar; **Open in Browser** is in the View menu and on the compatibility screen. Closing keeps the WebView alive for Dock reopen; Quit ends the app session.

## Checks

```sh
export MACOSX_DEPLOYMENT_TARGET=14.0
cargo fmt --check
cargo clippy --locked --target aarch64-apple-darwin --all-targets --all-features -- -D warnings
cargo test --locked --target aarch64-apple-darwin --all-features
```

From a macOS GUI login, run the packaged application’s signed-out smoke check against live YouTube Music:

```sh
log=$(mktemp)
open -n -W --stdout "$log" 'target/bundle/Music Window.app' --args --smoke
grep -Fx 'webview smoke passed' "$log"
```

Smoke uses an isolated, nonpersistent store. Logs include the native toolbar, WebKit’s main-frame HTTP status and the compatibility result. The test fails on the unsupported-browser response above even though WebKit reports HTTP 200 and a commit. It requires network access and does not exercise sign-in or playback.

The fixture uses Python 3 and the same native adapter in a separately packaged app with its own bundle identifier. It needs a GUI login and does not contact YouTube:

```sh
scripts/package.sh --fixture
python3 scripts/fixture.py
```

It checks real loopback WebKit navigation, same-document Back, blocked popups and cross-origin redirects, close/reopen, minimize/restore, and transport failure and retry. The fixture allows a scripted popup request to reach the native denial handler without a physical click. The server checks the first request after relaunch: the same disposable profile UUID must send the saved cookie, and a different UUID must send no fixture cookie.

## Manual verification pending

In a disposable macOS user, launch from Finder and check signed-out Home, search, page focus, resizing, and the native controls. Play and queue tracks; check audio, track changes, minimize/restore, Dock reopen, and that Quit ends playback. Disconnect while attempting a document navigation, then reconnect and Retry. With a consenting Google account owner, verify sign-in and Library across quit/relaunch or record Google’s rejection, and check browser fallback separately. Verify physical media keys and Control Center metadata and commands while focused and minimized.

See the [implementation plan](docs/implementation-plan.md) for the full acceptance matrix.
