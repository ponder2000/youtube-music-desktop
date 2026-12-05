# Music Window

A native Apple Silicon Mac window for the official YouTube Music site. The app uses the system WKWebView with a persistent profile for the site and requires macOS 14 or later.

**Compatibility:** Music Window lets system WebKit generate the base user agent and appends Safari’s product tokens, including the version read from the installed Safari bundle at launch. That suffix gets past YouTube Music’s initial browser check. If the site returns the known rejection page, Music Window offers **Open in Browser**.

## Build and run

On an Apple Silicon Mac, install the Xcode command-line tools and [rustup](https://rustup.rs/). From the repository root:

```sh
rustup toolchain install 1.100.1 --profile minimal \
  --component rustfmt,clippy --target aarch64-apple-darwin
scripts/package.sh
open 'target/bundle/Music Window.app'
```

Packaging builds the locked dependencies for `aarch64-apple-darwin` with a macOS 14.0 deployment target, assembles a fresh bundle, signs it ad hoc for local use, and verifies its plist, architecture, minimum OS, and signature. The pinned Rust toolchain, lockfile, and deployment target make the build repeatable; the installed Apple SDK also affects the output. Ad hoc signing does not provide notarized distribution.

Music Window opens at the YouTube Music Home URL and preserves site data across app restarts. The rounded page frame sits under a native AppKit toolbar with Back, Forward, Reload and Website Data. Builds made with the macOS 26 or newer SDK use the system’s Liquid Glass toolbar and sheet styling on macOS 26 or later. **Open in Browser** is in the View menu and on the compatibility screen. Closing keeps the WebView alive for Dock reopen; Quit ends the app session.

## Sign-in and website data

If Google accepts the sign-in and issues a persistent session, WebKit stores the site’s cookies and other data in the app’s named profile under your macOS user Library and reuses that profile on launch. Music Window does not collect your Google password or save its own copy of tokens. This is browser session storage, not a separate Keychain entry; your macOS account and disk protection apply. Google can independently reject embedded sign-in or expire a session.

Open **Website Data** in the toolbar or View menu:

- **Clear Cache** removes WebKit caches, including the site’s Cache Storage. It preserves cookies and non-cache site storage.
- **Delete All Data** asks for confirmation, then removes the app’s WebKit profile, including sign-ins, cached content and local site data. It starts a fresh view with empty navigation history. It does not change your online account, library, or other browsers.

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

Smoke uses an isolated, nonpersistent store. Logs include the native toolbar, WebKit’s main-frame HTTP status and the compatibility result. The test passes only when the real Music document finishes loading, and fails on the unsupported-browser response. It requires network access and does not exercise sign-in or playback.

The fixture uses Python 3 and the same native adapter in a separately packaged app with its own bundle identifier. It needs a GUI login and does not contact YouTube:

```sh
scripts/package.sh --fixture
python3 scripts/fixture.py
```

It checks real loopback WebKit navigation, window lifecycle, the installed Safari version on the wire, cookies across relaunch, and profile isolation. It exercises the toolbar’s native data sheets, including cancellation and confirmed deletion, and checks cache, cookie, and local storage behavior. It also starts local audio through a native test click and checks that a Space key event pauses it. That exercises the embedded view and keyboard path; the live site’s playback and system media integration are separate checks.

## Manual verification pending

In a disposable macOS user, launch from Finder and check signed-out Home, search, page focus, resizing, and the native controls. Play and queue tracks; check audio, track changes, minimize/restore, Dock reopen, and that Quit ends playback. Disconnect while attempting a document navigation, then reconnect and Retry. With a consenting Google account owner, verify sign-in and Library across quit/relaunch or record Google’s rejection, and check browser fallback separately. Verify physical media keys and Control Center metadata and commands while focused and minimized.

See the [implementation plan](docs/implementation-plan.md) for the full acceptance matrix.
