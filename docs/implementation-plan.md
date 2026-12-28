# Implementation plan

## Dependency order and owners

1. **Lead:** settle framework and dependency pins with the discovery swarm and resolve design review findings. The design and this plan precede production edits.
2. **Lead, vertical slice:** open GPUI with a child WKWebView on the live home URL and package it for ARM64. Establish native attachment and a main-frame commit before final integration. On an embedding failure, isolate AppKit/WebKit with a minimal plain Wry host before changing frameworks. The slice passed on the M5; see [architecture](architecture.md#webkit-integration).
3. **Implementation swarm:** WebView owner implements `src/webview.rs`; state owner implements `src/model.rs` and its unit tests; shell owner implements `src/shell.rs`; packaging/QA owner implements `packaging/`, `scripts/`, and the README. The adapter and shell share the model contract; once they build, wire the production entry point before the fixture runs. Use separate file ownership because this directory has no Git worktrees.
4. **Lead and independent reviewer:** integrate, run the checks below and resolve review findings. Verify what is observable without Google credentials; explicitly record unrun checks.

## Design review resolution

- Install the app delegate before the first request and keep it strongly retained. Register native failure and process-exit callbacks in that delegate because installing it replaces Wry’s delegates for navigation.
- Bind each explicit request to the native navigation object and retire the previous request before loading. Test stale callbacks both before and after the new provisional start.
- Make the bundle ID, named production store, macOS floor and fixture store verification part of the build and launch contract.
- Use native history APIs rather than the Kit’s script-based history convenience methods. Test integration with a packaged executable and prove attachment and profile behavior separately from YouTube’s document commit.

## Acceptance matrix

| Area | Check |
| --- | --- |
| State | Rust tests for startup/commit/failure, stale callbacks, process death and retry without resetting the profile. |
| URL policy | Rust tests for exact trusted origins, mismatched ports, malformed URLs, popups and blocked schemes. |
| Native WebKit | Controlled loopback fixture in the shipping adapter for real navigation, popups, failure and restoration. Read the cookie on the first request after relaunch before minting a new one, then check a different store receives no cookie. Verify the expected store at runtime. Core code never needs a bridge, so bridge-payload tests apply only if one is added. |
| Build and bundle | ARM64 `cargo fmt --check`, locked Clippy/tests/build, plist lint, architecture, minimum deployment target, signature verification. Launch the normal packaged executable through Launch Services in smoke mode: require a document commit, an attached visible child of nonzero size, an isolated nonpersistent store and an empty native user-script list. Separately check persistent named stores with the fixture bundle. |
| Live packaged app | Fresh signed-out launch; visible/audible playback with zero injected scripts; page focus, resize, track changes, minimize/restore, close/Dock reopen, offline/retry and quit/relaunch. |
| Account | Verify that the in-app sign-in navigation and return path are allowed and that a fixture session survives relaunch. Complete a Google-offered alternate method with the account owner to verify the real Premium session. |
| Lyrics | Fixture renders line-synced LRC from a loopback API, honours clicks to seek, and stops requesting when the panel closes. Live LRCLIB matching is checked by hand for a few tracks. |
| Startup without network | Fixture launch against a closed loopback port shows the offline panel, keeps the WebView hidden, and loads the page by itself after the port starts answering; the recovered view is attached and visible again. A fixture page that renders YouTube Music’s cached offline promo is detected through the isolated sentinel, kept hidden, and reloaded automatically once the server serves the online page. |
| Media | Physical Play/Pause, Previous and Next; Control Center metadata/commands and updates after a track change, focused and minimized. Native controls ship only if independently verified. |

## Release steps

Build with the pinned toolchain and lockfile, assemble an ARM64 bundle reproducibly from checked-in inputs, sign ad hoc for local use and check the signature. Verify the bundle on an Apple Silicon GUI session with a disposable profile before adopting it for daily use. For sharing beyond local testing, separately do Developer ID signing, notarization and a fresh quarantined install; ad hoc signing does not verify Gatekeeper distribution.

The current bundle loads the live service with the Safari product suffix. End-to-end playback is a separate check. In-app authenticated listening depends on Google accepting the sign-in; the browser’s installable web app is the fallback.

CI can run deterministic tests, build and validate the bundle on ARM64 macOS without contacting YouTube. A WebKit fixture needs a GUI-capable job. Live service results and physical media-key results belong in the Mac smoke record, outside CI.

### Verification on the M5 Mac

- macOS 27.2.1, Xcode 27.2 and Rust 1.100.1: formatting and strict Clippy passed; 11 default Rust tests and 13 with the fixture enabled passed.
- The release fixture passed same-document Back, native popup denial, cross-origin redirect denial, transport failure and Retry. It confirmed the same window and child on close/reopen and minimize/restore. The original profile sent its persisted cookie on the first request after relaunch; a different profile sent none.
- The release bundle passed plist, ARM64, macOS 14.0 deployment target, and ad hoc signature checks. A repeat packaging run produced identical SHA-256 hashes for all three bundle files. The production executable rejected fixture arguments, and the fixture used its own bundle ID and store.
- Foreground Launch Services verified that a visible child attached with an empty user-script list and isolated store. The original smoke gave a false positive: the Music URL finished on YouTube’s HTTP 200 unsupported-browser page. The corrected smoke fails on that response.
- Independent review findings were addressed in the event ordering, history, AppKit restore, smoke assertion, native popup fixture and external link confirmation paths. Process termination was tested in the reducer; a real WebKit process exit was not induced.
- After the native UI revision, strict Clippy, all 13 tests, both signed ARM64 packages, and the full packaged fixture passed again. The fixture inspects the visible AppKit items and exercises their target/actions for Back and Reload. Both unsupported-title variants reached the fallback. Its content was visually inspected using GPUI’s rendered image (`target/music-window-fallback.png`); native window screen capture was unavailable.
- The revised release bundle was launched directly and through foreground Launch Services. Both logged native toolbar and WebView attachment, a main-frame HTTP 200, commit, the unsupported-browser result, and the rendered fallback (`target/music-window-live-smoke.log`). The direct smoke exited with status 1 as expected. A normal browser showed the actual Music interface and Play controls; this did not confirm playback in the wrapper.
- The Safari suffix then let the live signed-out bundle finish on the `YouTube Music` title. The latest fixture checks that the `Version/` token matches installed Safari, an HTTP-only cookie persists across relaunch, cache clearing keeps cookies and local storage, and full deletion clears those values after native confirmation. It also checks real local WebKit audio state and delivery of a synthetic AppKit Space shortcut. This does not verify the live player, physical media keys, or Control Center.
- An independent WebKit probe using the dynamic configuration read Safari 27.2 and finished the live Music document with HTTP 200. After the Mac locked, the final packaged foreground smoke timed out before the AppKit child could attach; repeat that check with the desktop unlocked.

### Manual clean-profile pass

1. In a disposable macOS user, launch the packaged app from Finder; confirm a normal Dock entry, a signed-out Home, and usable search. Open the menu while the page has keyboard focus, then resize the window and click/scroll/type inside the page. No source-tree files should be required at runtime.
2. Play a track through the site with no optional features. Confirm audio, queue another track and advance to it. Check minimize/restore, then close and click the Dock icon; look for the same page, playback position, and queue. Quit and confirm audio ends.
3. With a consenting Google account owner, sign in inside the app using **Try another way** if Google offers a passkey. If Google accepts it, check Premium and Library in the app after quitting and relaunching. Verify browser sign-in separately.
4. Disable networking while a page is open, try a full document navigation or Reload, restore networking and Retry. Confirm recovery does not sign out. An already-buffered track may continue; no app-level offline or stall detection is claimed for site-internal requests.
5. With other media apps idle, exercise physical play/pause, next and previous and inspect Control Center while focused, backgrounded, and minimized. Check metadata changes on the next track. Record each capability separately.

### Diagnose an account redirect

Use the separate fixture bundle for one manual attempt:

```sh
./scripts/package.sh --fixture
"target/fixture-bundle/Youtube Music.app/Contents/MacOS/music-window" --trace-sign-in
```

Tracing uses a temporary WebKit profile and temporarily allows standard HTTPS main-frame navigation within `google.com` and `youtube.com`, plus `/accounts/SetSID` on Google's published regional Accounts hosts. Other origins, downloads, and popups stay blocked. The trace compares the normal and actual decisions, logs first-party hostnames and fixed route labels, and stops relaxing the policy when Music returns. It omits raw URLs, queries, cookies, headers, and page content. The window shows the current host. Closing the diagnostic app discards the temporary session. The production bundle does not accept this flag.

For a passive trace in the regular profile, quit the running app first, then start the normal bundle with `--trace-account-redirects`. It opens Music Home, uses the ordinary navigation policy, and logs block categories such as plain HTTP, custom scheme, or an external HTTPS destination. It makes no automatic sign-in attempt; if the existing profile is signed in, there is no need to sign in again.
