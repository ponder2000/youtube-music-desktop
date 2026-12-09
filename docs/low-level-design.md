# Low-level design

## Files and interfaces

| File | Responsibility |
| --- | --- |
| `src/main.rs`, `src/shell.rs` | App startup, GPUI window and command routing, status/fallback, close and reopen. |
| `src/webview.rs` | Child view construction, retained WebKit delegate, main-frame callbacks and history/reload. |
| `src/model.rs` | URL decisions, navigation identity and pure recovery transitions; inline unit tests. |
| `scripts/`, `packaging/` | Build the actual bundle and exercise the native adapter with a loopback fixture. |

The adapter emits owned Rust values through a main-thread queue; it does not mutate GPUI from inside an Objective-C delegate callback. The shell drains that queue, reduces the events, updates chrome, and applies any requested browser handoff after the delegate returns. The delegate answers WebKit policy callbacks synchronously and exactly once. Keep the delegate strongly owned by Rust while WebKit references it weakly.

Use `async_channel` to wake the window task only when an event arrives. The load events carry the opaque identity of the `WKNavigation` that created them; the model does not own native pointers. Install the delegate before any URL is loaded. Build without IPC, development tools or autoplay changes. The user agent carries Safari's product tokens (see architecture); the smoke check asserts that the user-script list is empty. Disable default popup creation at the Wry UI delegate as a second layer.

Each explicit native request advances an event generation. The shell drops callbacks queued before that request, including process-exit and policy notifications. Late load callbacks also need a matching navigation identity. A newer native provisional start can supersede an expected request.

The model takes `Event` values (`Started`, `Committed`, `Finished`, `Failed`, `Terminated` and policy notifications) and exposes the current `Phase`. `Policy` owns the Home URL and URL classification. `Browser` owns the Kit entity and native delegate, provides native load/reload/history/focus methods and safe observation of current URL/geometry/store, and forwards events to `Shell`. The shell has a single Retry command; if startup failed before a view could be made, it retries construction with the configured store.

## Ownership

One AppKit/GPUI window owns the GPUI root, and the root owns one child WebView on the main thread. Ordinary close hides the window and vetoes destruction. Dock reopen or the Window menu orders that same window forward (deminiaturizing if needed). Minimizing and app hide use normal AppKit behavior. Quit destroys the window and WebView; next launch starts at Music Home with the same persistent store. No recovery action clears website data. The site’s account menu is the ordinary way to sign out.

AppKit retains a resizable window with standard lifecycle and a native shadow. The title bar is hidden, and the transparent window lets GPUI paint a rounded frame with an equally thin draggable rim on every side. The WebView is inset from the edge and clipped by its own rounded layer. GPUI positions the click-through AppKit loading capsule over the WebView without changing the page layout: centered before the first commit and in the corner during later loads. It uses `NSGlassEffectView` when the class is available and `NSVisualEffectView` otherwise. Settings reuses the capsule for Website Data operations and keeps its AppKit profile deletion confirmation. A cosmetic stylesheet sets `scrollbar-width: none` for the viewport and nested scrollers. A main-frame user script in an isolated WebKit content world attaches it only on the Music origin; temporary smoke and sign-in trace profiles omit it. The stylesheet does not change scrolling or touch playback or account pages.

Use a fixed named `WKWebsiteDataStore` UUID and stable bundle ID, with macOS 14 as the minimum for the named-store API. Test runs use a separate profile. Keep the view attached even while the window is hidden. Any recreation uses the same profile and a fresh event receiver so old-view callbacks cannot change the replacement.

Clear Cache removes only WebKit’s disk, memory, fetch and offline application cache types. Delete All Data requires a second native sheet confirmation. It releases the old WebView and its event receiver before removing the named store using WebKit’s deletion API, then opens Home in a fresh view and store. On failure the shell leaves the view closed and offers retry through Website Data. The app never reads the cookie database or handles an account password.

## Events and state

* Document start marks a navigation active and shows `Loading` in the status bar. Commit updates the last trusted Music URL and marks that navigation committed; finish marks it `Ready`. The page can render while the shell is still waiting for finish.
* Retire the active navigation before issuing an explicit load or retry, then bind the returned `WKNavigation` before draining asynchronous events. Ignore a previous failure or finish both before and after the new provisional start. An ordinary site navigation establishes its identity at provisional start. For Back and Forward, a nil/no-op or same-document move must not create a permanent loading state.
* A matching main-frame transport failure marks it `Failed`; ignore cancellation and stale events for older navigations. Classify offline only on the documented offline error. An HTTP document that successfully renders remains the site’s responsibility.
* After WebKit finishes, the shell reads the native document title after a short grace period because WebKit can publish it after the callback. Either observed rejection title on the Music origin maps to `UnsupportedBrowser`. The shell hides the rejected page and presents Open in Browser. Detection is limited to the known HTTP 200 error page, without inspecting or injecting into the DOM.
* A main-frame failure caused by no route, DNS failure, an unreachable host or a timeout enters `Failed(Offline)`. The shell hides WebKit's error page, shows its own offline panel, and schedules one reload with a 2–10 second backoff. A commit unhides the view, resets the backoff and returns the page to the user. A dropped connection after the response started remains an ordinary page failure. The user can retry immediately, which resets the backoff.
* Content-process termination invalidates the active navigation and marks `Terminated`. Recovery is explicit; Retry loads the safe current or last useful site URL, otherwise Home. There is no automatic reload loop.
* A soft slow-load message leaves Retry and Open in Browser available. A watchdog (if used) is keyed to the current navigation and cannot turn a successfully loaded page into an error.
* Back and Forward call native `WKWebView` history directly (the Kit convenience methods evaluate scripts). Read the current WebKit URL at browser fallback time so client-side navigation is reflected. Accept only a trusted Music URL, otherwise use Home. Browser errors are surfaced without disturbing the current page.
* No events come from JavaScript, so media capability, stale page messages, malformed payloads, and script timeouts cannot participate in core state.

## Navigation boundary

Parse and compare the URL scheme, host and port; reject user info and untrusted protocols. The production main frame allows standard-port HTTPS on `music.youtube.com`, `consent.youtube.com`, `google.com`, and its subdomains. After a Google Accounts page commits, it also allows standard HTTPS on YouTube domains without path restrictions, plus redirects to `/accounts/SetSID` on Accounts hosts from [Google’s regional domain list](https://www.google.com/supported_domains). That permission ends on return to Music or WebKit process termination. Outside sign-in, the separate YouTube return path allowed is `/signin` on `www.youtube.com` with `action_handle_signin=true`. The default-browser action opens only the fixed Music sign-in entry and never forwards a pending challenge URL. Do not apply the origin list to subresources or ordinary subframes. Cancel popups, redirects out of the allowlist, downloads and custom-protocol launches. External HTTP(S) links require a native user action to open.
