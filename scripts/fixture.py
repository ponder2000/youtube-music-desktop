#!/usr/bin/env python3
"""Exercise the packaged WebKit adapter with two local HTTP origins."""

from collections import deque
from contextlib import contextmanager
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from io import BytesIO
from math import pi, sin
from pathlib import Path
import json
import plistlib
import socket
import struct
import subprocess
import sys
from threading import Condition, Event, Thread
from time import monotonic, sleep
from uuid import uuid4
import wave


TIMEOUT = 15
EXECUTABLE = (
    Path(__file__).resolve().parents[1]
    / "target/fixture-bundle/Youtube Music.app/Contents/MacOS/music-window"
)


class Trace:
    def __init__(self):
        self.condition = Condition()
        self.count = 0
        self.entries = deque(maxlen=80)

    def record(self, event):
        with self.condition:
            self.count += 1
            self.entries.append((self.count, event))
            self.condition.notify_all()

    def mark(self):
        with self.condition:
            return self.count

    def since(self, mark):
        with self.condition:
            return [event for index, event in self.entries if index > mark]

    def expect(self, mark, predicate, description):
        deadline = monotonic() + TIMEOUT
        with self.condition:
            while True:
                for index, event in self.entries:
                    if index > mark and predicate(event):
                        return index, event
                remaining = deadline - monotonic()
                if remaining <= 0:
                    raise RuntimeError(f"Timed out waiting for {description}: {self.since(mark)!r}")
                self.condition.wait(remaining)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_HEAD(self):
        status = self.server.probe_status if self.path == "/generate_204" else 404
        self.send_response(status)
        self.send_header("Content-Length", "0")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()

    def do_GET(self):
        self.server.trace.record((self.path, self.headers.get("Cookie", "")))
        mode = self.server.mode
        if self.path == "/start" and mode == "blocked":
            self.redirect(self.server.other_origin + "/redirect-trap")
        elif self.path == "/start" and mode == "flow":
            self.redirect("/flow")
        elif self.path == "/flow" and mode == "error":
            # A rendered HTTP error page is not a main-frame transport failure.
            self.close_connection = True
            self.connection.shutdown(socket.SHUT_RDWR)
        elif self.path == "/loading":
            if self.server.release_document.wait(TIMEOUT):
                self.document("<title>Slow fixture</title>")
        elif self.path == "/signin-link":
            self.document(
                '<title>Sign-in fixture</title><a style="position:fixed;inset:0" '
                'href="/signin?state=fixture">Sign in</a>'
            )
        elif self.path == "/signin?state=fixture":
            self.redirect("/signin-complete")
        elif self.path == "/signin-complete":
            self.document("<title>Signed-in fixture</title>", self.server.seed)
        elif self.path in ("/unsupported", "/unsupported-period"):
            title = (
                "Your browser is deprecated. Please upgrade."
                if self.path.endswith("-period")
                else "Your browser is deprecated, please upgrade."
            )
            self.document(
                f"""
                <!doctype html>
                <html lang="en">
                  <head><title>{title}</title></head>
                  <body><p>{title}</p></body>
                </html>
                """
            )
        elif self.path == "/flow" and mode == "flow":
            self.document(
                """
                <title>Popup fixture</title>
                <script>
                  const popup = window.open('/popup-trap');
                  fetch(popup ? '/popup-opened' : '/popup-refused');
                  history.pushState(null, '', '#fixture-history');
                  window.addEventListener('popstate', () => {
                    if (!location.hash) fetch('/history-back');
                  });
                </script>
                """
            )
        elif self.path == "/data":
            self.server.data_user_agent = self.headers.get("User-Agent", "")
            html = """
                <title>Website data fixture</title>
                <script>
                  (async () => {
                    if (SEED) {
                      localStorage.setItem('login-state', 'present');
                      const cache = await caches.open('fixture-cache');
                      await cache.put('/cache-entry', new Response('cached'));
                    }
                    const local = localStorage.getItem('login-state') ? 'present' : 'empty';
                    const cached = await caches.match('/cache-entry') ? 'present' : 'empty';
                    await fetch(`/data-${local}-${cached}`);
                  })().catch(() => fetch('/data-error'));
                </script>
            """.replace("SEED", "true" if mode == "seed" else "false")
            self.document(html, self.server.seed if mode == "seed" else None)
        elif self.path == "/scrollbars":
            self.document(
                """
                <!doctype html>
                <style>
                  html, main { overflow: scroll; scrollbar-width: auto; }
                  main { width: 200px; height: 100px; }
                </style>
                <main>
                  <div style="width:400px;height:600px">Scroll test</div>
                </main>
                <div style="height:1600px">Viewport scroll test</div>
                <script>
                  const box = document.querySelector('main');
                  const root = document.scrollingElement;
                  box.scrollTop = 120;
                  box.scrollLeft = 80;
                  root.scrollTop = 40;
                  const hidden = getComputedStyle(root).scrollbarWidth === 'none'
                      && getComputedStyle(box).scrollbarWidth === 'none'
                      && window.innerWidth === root.clientWidth
                      && box.clientWidth === 200 && box.clientHeight === 100;
                  const no_bounce = getComputedStyle(root).overscrollBehavior === 'none'
                      && getComputedStyle(box).overscrollBehavior === 'none';
                  (async () => {
                    if (!hidden || !no_bounce || root.scrollTop !== 40 ||
                        box.scrollTop !== 120 || box.scrollLeft !== 80) {
                      throw new Error('scrollbars');
                    }
                    for (let i = 0; i < 2; i++) {
                      const response = await fetch('/cacheable-scrollbar-asset');
                      if (await response.text() !== 'ok') throw new Error('cache');
                    }
                    await fetch('/scrollbars-ready');
                  })().catch(() => fetch('/scrollbars-failed'));
                </script>
                """
            )
        elif self.path == "/cacheable-scrollbar-asset":
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Cache-Control", "public, max-age=3600")
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"ok")
        elif self.path == "/offline-page":
            if self.server.offline_page:
                self.document(
                    """
                    <!doctype html>
                    <html lang="en">
                      <head><title>YouTube Music</title></head>
                      <body>
                        <ytmusic-background-promo-renderer
                          icon-name="offline-no-content:offline-no-content">
                        </ytmusic-background-promo-renderer>
                      </body>
                    </html>
                    """
                )
            else:
                self.document("<!doctype html><title>Music Window fixture</title><p>Online</p>")
        elif self.path == "/lyrics":
            self.document(
                """
                <!doctype html>
                <title>Lyrics fixture</title>
                <ytmusic-player-bar>
                  <span class="title">Fixture Song</span>
                  <span class="byline">Fixture Artist • 2024</span>
                </ytmusic-player-bar>
                <video src="/tone.wav" preload="metadata"></video>
                <script>
                  try {
                    navigator.mediaSession.metadata = new MediaMetadata({
                      title: 'Fixture Song', artist: 'Fixture Artist', album: 'Fixture Album'
                    });
                  } catch (_) {}
                </script>
                """
            )
        elif self.path.startswith("/api/search"):
            body = json.dumps([{
                "trackName": "Fixture Song",
                "artistName": "Fixture Artist",
                "duration": 0,
                "syncedLyrics": "[00:00.00]First line\n[00:02.00]Second line",
            }]).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        elif self.path == "/media":
            self.document(
                """
                <title>Media fixture</title>
                <button style="position: fixed; inset: 0">Play fixture audio</button>
                <audio src="/tone.wav" loop></audio>
                <script>
                  const audio = document.querySelector('audio');
                  document.querySelector('button').onclick = () => audio.play();
                  document.addEventListener('keydown', event => {
                    if (event.code !== 'Space') return;
                    event.preventDefault();
                    if (audio.paused) audio.play(); else audio.pause();
                  });
                  audio.onplaying = () => fetch('/media-playing');
                  audio.onpause = () => fetch('/media-paused');
                </script>
                """
            )
        elif self.path == "/tone.wav":
            data = BytesIO()
            with wave.open(data, "wb") as audio:
                audio.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
                samples = [int(100 * sin(2 * pi * 440 * i / 8000)) for i in range(800)]
                audio.writeframes(struct.pack("<800h", *samples))
            body = data.getvalue()
            self.send_response(200)
            self.send_header("Content-Type", "audio/wav")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        else:
            cookie = self.server.seed if self.path == "/start" and mode == "seed" else None
            self.document("<title>Music Window fixture</title>", cookie)

    def redirect(self, destination):
        self.send_response(302)
        self.send_header("Location", destination)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", "0")
        self.end_headers()

    def document(self, html, cookie=None):
        body = html.encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        if cookie is not None:
            self.send_header("Set-Cookie", f"fixture={cookie}; Max-Age=3600; Path=/; SameSite=Lax; HttpOnly")
        self.end_headers()
        self.wfile.write(body)


@contextmanager
def server(port=0):
    with ThreadingHTTPServer(("127.0.0.1", port), Handler) as http:
        http.origin = f"http://127.0.0.1:{http.server_port}"
        http.trace = Trace()
        http.mode = "seed"
        http.seed = uuid4().hex
        http.probe_status = 204
        http.offline_page = False
        thread = Thread(target=http.serve_forever, daemon=True)
        thread.start()
        try:
            yield http
        finally:
            http.shutdown()
            thread.join()


class App:
    def __init__(self, process):
        self.process = process
        self.trace = Trace()
        self.reader = Thread(target=self.read_output, daemon=True)
        self.reader.start()

    def read_output(self):
        for line in iter(lambda: self.process.stdout.readline(4096), ""):
            self.trace.record(line.rstrip())
        self.trace.record("process output closed")

    def expect(self, event, after=0, *, source="webview"):
        prefix = f"{source} {event}"
        index, line = self.trace.expect(
            after,
            lambda line: line in (prefix, "process output closed")
            or line.startswith((prefix + " ", prefix + ":")),
            prefix,
        )
        if line == "process output closed":
            raise RuntimeError(f"Application exited while waiting for {prefix}")
        return index

    def loaded(self, after=0):
        self.expect("finish", self.expect("commit", after))

    def send(self, command):
        mark = self.trace.mark()
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()
        return mark

    def quit(self):
        self.send("quit")
        if self.process.wait(timeout=TIMEOUT) != 0:
            raise RuntimeError(f"Application exited with status {self.process.returncode}")


@contextmanager
def launch(url, profile):
    process = subprocess.Popen(
        [EXECUTABLE, "--fixture", url, str(profile)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    )
    app = App(process)
    try:
        yield app
    except Exception:
        print("Packaged executable output:", file=sys.stderr)
        for line in app.trace.since(0):
            print(line, file=sys.stderr)
        raise
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=3)
        app.reader.join(timeout=3)
        process.stdin.close()
        if not app.reader.is_alive():
            process.stdout.close()


def request(http, path, after=0):
    return http.trace.expect(after, lambda event: event[0] == path, f"HTTP request for {path}")


def check_relaunch(http, profile, expected_cookie):
    before = http.trace.mark()
    with launch(http.origin + "/probe", profile) as app:
        app.expect("attached")
        app.loaded()
        _, (path, header) = http.trace.expect(before, lambda _: True, "first relaunch request")
        cookies = SimpleCookie(header)
        observed = cookies["fixture"].value if "fixture" in cookies else None
        if path != "/probe" or observed != expected_cookie:
            raise RuntimeError(f"Unexpected first relaunch request: {path}; Cookie: {header!r}")
        app.quit()


def exercise(http, other):
    http.other_origin = other.origin
    profile = uuid4()
    with launch(http.origin + "/start", profile) as app:
        app.expect("attached")
        app.expect("custom frame attached", source="native")
        app.loaded()
        request(http, "/start")

        http.mode = "blocked"
        before = http.trace.mark()
        blocked = app.send("reload")
        request(http, "/start", before)
        app.expect("blocked", blocked)

        http.mode = "flow"
        before = http.trace.mark()
        navigation = app.send("reload")
        request(http, "/flow", before)
        app.loaded(navigation)
        app.expect("popup blocked", navigation)
        _, (popup, _) = http.trace.expect(
            0, lambda event: event[0] in ("/popup-opened", "/popup-refused"), "popup result"
        )
        if popup == "/popup-opened":
            raise RuntimeError("Unexpected popup returned a window to the page")

        before = http.trace.mark()
        app.send("back")
        request(http, "/history-back", before)

        before = http.trace.mark()
        app.send("close")
        app.expect("reopen", app.send("reopen"))
        if any(path == "/flow" for path, _ in http.trace.since(before)):
            raise RuntimeError("Reopening the window reloaded its document")

        before = http.trace.mark()
        app.expect("minimized", app.send("minimize"))
        app.expect("reopen", app.send("reopen"))
        if any(path == "/flow" for path, _ in http.trace.since(before)):
            raise RuntimeError("Restoring the window reloaded its document")

        http.mode = "error"
        before = http.trace.mark()
        failure = app.send("reload")
        request(http, "/flow", before)
        app.expect("fail", failure)

        http.mode = "recovered"
        before = http.trace.mark()
        retry = app.send("reload")
        request(http, "/flow", before)
        app.loaded(retry)
        app.quit()

    check_relaunch(http, profile, http.seed)
    check_relaunch(http, uuid4(), None)
    if http.trace.mark() > http.trace.entries.maxlen:
        raise RuntimeError("Primary HTTP trace overflowed")
    if any(path == "/popup-trap" for path, _ in http.trace.since(0)):
        raise RuntimeError("Unexpected popup reached the server")
    if other.trace.mark():
        raise RuntimeError("Blocked redirect reached its destination server")


def check_data_controls(http):
    profile = uuid4()
    http.mode = "seed"
    with launch(http.origin + "/data", profile) as app:
        app.loaded()
        request(http, "/data-present-present")
        agent = http.data_user_agent
        if "AppleWebKit/" not in agent or not agent.endswith("Safari/605.1.15"):
            raise RuntimeError(f"Unexpected WebKit user agent: {agent}")
        safari = Path("/Applications/Safari.app/Contents/Info.plist")
        if safari.exists():
            with safari.open("rb") as plist:
                version = plistlib.load(plist)["CFBundleShortVersionString"]
            if f" Version/{version} " not in agent:
                raise RuntimeError(f"User agent did not use installed Safari {version}: {agent}")
        app.quit()
    check_relaunch(http, profile, http.seed)

    http.mode = "probe"
    before = http.trace.mark()
    with launch(http.origin + "/data", profile) as app:
        app.loaded()
        request(http, "/data-present-present", before)
        app.expect("settings opened", app.send("settings"), source="native")
        app.expect("cache cleared", app.send("clear cache"))
        before = http.trace.mark()
        app.loaded(app.send("reload"))
        request(http, "/data-present-empty", before)
        _, (_, cookie) = request(http, "/data", before)
        if SimpleCookie(cookie)["fixture"].value != http.seed:
            raise RuntimeError("Clearing the cache did not preserve the sign-in cookie")

        app.expect("data sheet confirm", app.send("delete data"), source="native")
        app.expect("data sheet dismissed", app.send("sheet cancel"), source="native")

        app.expect("data sheet confirm", app.send("delete data"), source="native")
        before = http.trace.mark()
        app.loaded(app.expect("website data deleted", app.send("sheet confirm")))
        request(http, "/data-empty-empty", before)
        _, (_, cookie) = request(http, "/data", before)
        if "fixture" in SimpleCookie(cookie):
            raise RuntimeError("Deleting website data retained the sign-in cookie")
        app.quit()
    check_relaunch(http, profile, None)


def fullscreen_state(app):
    mark = app.send("fullscreen state")
    sleep(0.6)
    line = next((l for l in app.trace.since(mark) if l.startswith("fullscreen=")), "")
    return line


def check_offline_recovery():
    # Reserve then release a port so the first launch has nothing to connect to.
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    with launch(f"http://127.0.0.1:{port}/start", uuid4()) as app:
        offline = app.expect("offline", source="webview")
        hidden = app.send("hidden")
        app.trace.expect(hidden, lambda line: line == "webview hidden=true", "offline view hidden")
        with server(port) as http:
            app.loaded(offline)
            request(http, "/start")
        app.expect("online", offline)
        hidden = app.send("hidden")
        app.trace.expect(
            hidden, lambda line: line == "webview hidden=false", "recovered view visible"
        )
        mark = app.send("visible")
        app.trace.expect(mark, lambda line: line == "webview attached=true", "recovered view")
        app.quit()


def check_offline_page_recovery(http):
    http.offline_page = True
    with launch(http.origin + "/offline-page", uuid4()) as app:
        app.expect("attached")
        app.loaded()
        request(http, "/offline-page")
        offline = app.expect("offline", source="webview")
        hidden = app.send("hidden")
        app.trace.expect(
            hidden, lambda line: line == "webview hidden=true", "cached offline page hidden"
        )
        http.offline_page = False
        app.loaded(offline)
        app.expect("online", offline)
        hidden = app.send("hidden")
        app.trace.expect(
            hidden, lambda line: line == "webview hidden=false", "cached offline page recovered"
        )
        if sum(1 for path, _ in http.trace.since(0) if path == "/offline-page") < 2:
            raise RuntimeError("Cached offline page was not reloaded automatically")
        app.quit()


def check_fullscreen(http):
    with launch(http.origin + "/start", uuid4()) as app:
        app.loaded()
        app.send("fullscreen")
        sleep(2.5)
        entered = fullscreen_state(app)
        if "fullscreen=true" not in entered or "exit_button=true" not in entered:
            raise RuntimeError(f"Fullscreen did not open with an exit control: {entered}")
        app.send("exit fullscreen")
        sleep(2.5)
        left = fullscreen_state(app)
        if "fullscreen=false" not in left or "exit_button=false" not in left:
            raise RuntimeError(f"Exit Full Screen did not leave fullscreen: {left}")
        app.quit()


def check_lyrics(http):
    with launch(http.origin + "/lyrics", uuid4()) as app:
        app.loaded()
        before = http.trace.mark()
        app.expect("lyrics rendered 2", app.send("lyrics"))
        http.trace.expect(
            before, lambda event: event[0].startswith("/api/search?"), "lyrics request"
        )
        app.quit()


def check_media(http):
    with launch(http.origin + "/media", uuid4()) as app:
        app.loaded()
        app.send("media click")
        request(http, "/media-playing")
        app.expect("media playing", app.send("media state"))
        app.send("media space")
        request(http, "/media-paused")
        app.expect("media paused", app.send("media state"))
        app.quit()


def check_scrollbars_and_cache(http):
    with launch(http.origin + "/scrollbars", uuid4()) as app:
        app.loaded()
        request(http, "/scrollbars-ready")
        app.quit()
    requests = [path for path, _ in http.trace.since(0)]
    if requests.count("/cacheable-scrollbar-asset") != 1:
        raise RuntimeError("Fresh cacheable resource was not reused")


def check_in_app_sign_in(http):
    profile = uuid4()
    with launch(http.origin + "/signin-link", profile) as app:
        app.loaded()
        app.loaded(app.send("media click"))
        request(http, "/signin?state=fixture")
        request(http, "/signin-complete")
        app.quit()
    check_relaunch(http, profile, http.seed)


def check_loading_glass(http):
    http.release_document = Event()
    with launch(http.origin + "/loading", uuid4()) as app:
        def check_one_load(after, navigation):
            try:
                request(http, "/loading", after)
                app.expect("loader visible", app.send("loader"), source="native")
            finally:
                http.release_document.set()
            app.loaded(navigation)
            app.expect("loader hidden", app.send("loader"), source="native")

        check_one_load(0, 0)
        http.release_document.clear()
        check_one_load(http.trace.mark(), app.send("reload"))
        app.quit()


def main():
    if not EXECUTABLE.is_file():
        raise RuntimeError("Fixture bundle missing. Run scripts/package.sh --fixture first.")
    with server() as http, server() as other:
        exercise(http, other)
        for path in ("/unsupported", "/unsupported-period"):
            before = http.trace.mark()
            with launch(http.origin + path, uuid4()) as app:
                app.expect("attached")
                request(http, path, before)
                unsupported = app.expect("unsupported browser", app.expect("commit"))
                app.expect("fallback visible", unsupported, source="native")
                app.quit()
                app.trace.expect(0, lambda line: line == "process output closed", "end of app output")
                if any(
                    line == "webview finish" or line.startswith(("webview finish ", "webview finish:"))
                    for line in app.trace.since(0)
                ):
                    raise RuntimeError("The unsupported browser document was reported as usable")
    with server() as http:
        check_data_controls(http)
    check_offline_recovery()
    with server() as http:
        check_offline_page_recovery(http)
    with server() as http:
        check_fullscreen(http)
    with server() as http:
        check_lyrics(http)
    with server() as http:
        check_media(http)
    with server() as http:
        check_scrollbars_and_cache(http)
    with server() as http:
        check_in_app_sign_in(http)
    with server() as http:
        check_loading_glass(http)
    print("Fixture passed: custom frame, navigation actions, in-app sign-in test and session persistence, blocked popup/redirect, window lifecycle, retry, Safari version, persistent stores, cache clear, profile deletion, unsupported-browser fallback, local audio and Space shortcut, hidden scrollbar chrome, HTTP cache reuse, native loader lifecycle, synced lyrics panel, fullscreen exit control, connectivity probe and cached offline-page auto-reconnect.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.TimeoutExpired) as error:
        sys.exit(f"Fixture failed: {error}")
