# Architecture

## Product boundary

YouTube Music runs as the top-level official site at `https://music.youtube.com/` in one system WKWebView. The site owns Google sign-in, browse/search, library, queue, and playback. Rust owns the Mac window, native commands, WebView lifecycle, and recovery. The WebView stays alive during ordinary listening; the website data store outlives the app process.

The baseline injects no page-authored scripts; two app-owned scripts (scrollbar styling and the optional lyrics panel) run in isolated WebKit content worlds and never touch account pages and no optional media integration. There is no catalog implementation, private player API, cookie import, or stream extraction. The only identity change is the Safari product tokens described under the compatibility result. For a signed-in session inside the app, Google must accept the site's first-party sign-in in the app's WebKit profile. The default browser has a separate profile.

## Daily listening

Launch or reopen the window to browse, play, and queue music. Use the in-app sign-in for account features if Google permits it. The window starts centered at 1,000 × 700 points with a 700 × 480 point minimum. It has a draggable rounded rim and a macOS window shadow. Navigation and window actions live in the menu bar, and ⌘, opens GPUI Settings for Open at Login and data controls. Loading/failure status is contextual, and a known browser rejection shows one native-shell fallback action.

## WebKit integration

**Decision: GPUI Kit and `gpui-webview` 0.12.0, GPUI Pre 0.3.15, Wry 0.57.3 and system WebKit.** The default GPUI backend gives the Kit a real AppKit parent view; the Kit supplies the child’s bounds during layout, and Wry exposes the underlying WKWebView for focus, navigation, and profile checks. Use pinned Rust 1.100.1: the GPUI Pre macros in these releases use `trim_prefix`, which failed to compile on Rust 1.98.1.

Wry handles attachment and the website data store; a small public `WKNavigationDelegate` gives the shell frame-aware navigation policy and real main-frame failure and process exit callbacks. Wry’s generic page-load callback marks commit as “started” and cannot report a failed provisional navigation. See the [GPUI Kit WebView](https://docs.rs/crate/gpui-webview/0.12.0/source/src/lib.rs), the [Wry macOS backend](https://docs.rs/crate/wry/0.57.3/source/src/wkwebview/mod.rs) and Apple’s [navigation delegate](https://developer.apple.com/documentation/webkit/wknavigationdelegate).

The adapter uses public WebKit APIs. The pinned Wry backend itself sets a private WKPreferences key for Picture in Picture; the bundle is for local use, and App Store compatibility has not been assessed.

Anomaly’s [Rune (`0f1ef6a`)](https://github.com/anomalyco/rune/commit/0f1ef6ac35ff55374648a56e43db27f5ac0f7fed) ran its [locked `hello` example](https://github.com/anomalyco/rune/tree/0f1ef6ac35ff55374648a56e43db27f5ac0f7fed/examples/hello) headlessly and rendered a PNG on this ARM64 host. The [Kit WebView example](https://github.com/longbridge/gpui-kit/tree/v0.11.0/examples/webview) at the previous release built and linked. The project’s vertical slice exercises the chosen newer stack.

| Concern | GPUI Kit | Rune |
| --- | --- | --- |
| Attachment and resize | `gpui-webview` constructs a Wry child and updates its logical frame in layout. Keep the page in a dedicated rectangle. | A [borrowed AppKit handle](https://github.com/anomalyco/rune/blob/0f1ef6ac35ff55374648a56e43db27f5ac0f7fed/crates/rune/src/window/handle.rs#L666-L673) is suitable for Wry. The app would feed layout bounds into it. |
| Focus and lifetime | Kit returns focus to the parent on an outside click; AppKit responder and close/reopen behavior still need shell integration. A window root can retain the child. | The app would manage native focus handoff and child teardown around Rune’s window hooks. |
| Packaging and maintenance | Same native ARM64 bundle and system WebKit. Pin the jointly versioned Kit and GPUI crates and their matching Wry release. | Same system WebKit if integrated with Wry. Downstream projects do not inherit Rune’s workspace Cargo patches; this adds dependency maintenance to the native integration. |

The bundled vertical slice ran on an M5 Mac (macOS 27.2.1): the signed executable was ARM64, the attached child measured 1536 × 1096 logical points, WebKit reported commit and finish at the official Music URL, and the native script list was empty. The first attempted build on 1.98.1 failed at the GPUI macro; upgrading Rust fixed it without changing the framework. This establishes embedding and navigation, not audible playback or account authorization.

**Compatibility result:** YouTube Music served its unsupported-browser page in the packaged app. That page returns HTTP 200 at the Music URL, so commit and finish alone previously passed incorrectly as a live smoke. The native adapter now recognizes the known document title, the shell points to Open in Browser, and the live smoke fails. The result blocks the original in-app listening acceptance criterion with stock WKWebView. Rune using the same Wry/WebKit backend would face the same service response.

An independent stock WKWebView probe reproduced the HTTP 200 rejection twice. macOS WebKit logged that the main frame completed; the response itself was the rejection. The loopback fixture captured `Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)` and an HTTP replay with that exact identity also received the rejection. A normal browser returned the real Music interface with Play controls; a clean headless Chrome run also received a rejection. These checks establish response selection, not Google’s private matching rule.

This shell has no Google OAuth client. Apple [requires an associated relying-party domain](https://developer.apple.com/documentation/authenticationservices/supporting-passkeys) for passkeys in an embedded WebView. The app supports Google's first-party sign-in navigation and its observed YouTube return path, and suggests Google's **Try another way** option. Google can refuse an embedded browser. If it does, the default-browser fallback only opens a fresh sign-in; it never copies the challenge or the browser session into the app.

## Media

Check the actual bundle with physical media keys and macOS Now Playing, in the foreground and with the window minimized. WebKit and the site are responsible for any system media behavior observed in the baseline. A native mini-player, native metadata and playback commands are later candidates gated on repeatable measurements. No command is presented as supported merely because an API exists.

**Root cause and fix:** In the controlled HTTP replay, the stock user agent got the 2 KB rejection, adding `Safari/605.1.15` got the Music document, and adding only a version or app name still got the rejection. The adapter now sets the suffix via `WKWebViewConfiguration.applicationNameForUserAgent` so WebKit continues to generate the base string. The `Version/` token comes from the installed Apple Safari bundle on each launch. `Safari/605.1.15` is a frozen compatibility token rather than an installed bundle version; if Safari’s version metadata is unavailable, the app sends just that token. The packaged smoke verifies the `YouTube Music` document title. Sign-in and live playback require separate checks.
