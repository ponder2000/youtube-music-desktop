// Runs only in the Music Window lyrics content world, never in the page's own world.
(() => {
  if (window.__musicWindowLyrics) return;
  const send = (message) => {
    try {
      window.webkit.messageHandlers.musicLyrics.postMessage(JSON.stringify(message));
    } catch (_) {}
  };

  const host = document.createElement('music-window-lyrics');
  host.style.cssText = 'all:initial;position:fixed;top:0;left:0;width:0;height:0;z-index:2147483647';
  const root = host.attachShadow({ mode: 'open' });
  // Built as nodes rather than innerHTML: the site enforces Trusted Types for script sinks.
  const style = document.createElement('style');
  style.textContent = `
      :host { all: initial; }
      .panel {
        position: fixed; top: 16px; right: 16px; bottom: 96px; width: 340px;
        display: none; flex-direction: column; overflow: hidden;
        border-radius: 18px; border: 1px solid rgba(255,255,255,.14);
        background: rgba(18,18,24,.82); backdrop-filter: blur(28px) saturate(160%);
        -webkit-backdrop-filter: blur(28px) saturate(160%);
        box-shadow: 0 18px 50px rgba(0,0,0,.45);
        color: #f4f3f8; font: 14px/1.45 -apple-system, BlinkMacSystemFont, sans-serif;
        animation: in .18s ease-out;
      }
      .panel.open { display: flex; }
      @keyframes in { from { opacity: 0; transform: translateY(6px) } }
      header {
        display: flex; align-items: center; justify-content: space-between;
        gap: 12px; padding: 14px 16px 10px; border-bottom: 1px solid rgba(255,255,255,.09);
      }
      header strong { font-size: 13px; letter-spacing: .04em; text-transform: uppercase; opacity: .72 }
      button {
        all: unset; cursor: pointer; width: 22px; height: 22px; border-radius: 11px;
        display: grid; place-items: center; color: #cfcddb; background: rgba(255,255,255,.08);
      }
      button:hover { background: rgba(255,255,255,.16) }
      .lines { flex: 1; overflow-y: auto; padding: 18px 20px 28px; scrollbar-width: none }
      .lines::-webkit-scrollbar { display: none }
      .line {
        padding: 6px 0; opacity: .48; cursor: pointer; transition: opacity .18s, color .18s;
        font-weight: 600; letter-spacing: -.01em;
      }
      .line.active { opacity: 1; color: #fff; transform: scale(1.02); transform-origin: left center }
      .note { opacity: .55; font-weight: 500 }`;
  const panel = document.createElement('section');
  panel.className = 'panel';
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-label', 'Lyrics');
  const header = document.createElement('header');
  const title = document.createElement('strong');
  title.textContent = 'Lyrics';
  const close = document.createElement('button');
  close.textContent = '✕';
  close.title = 'Close lyrics';
  close.setAttribute('aria-label', 'Close lyrics');
  header.append(title, close);
  const lines = document.createElement('div');
  lines.className = 'lines';
  panel.append(header, lines);
  root.append(style, panel);
  document.documentElement.append(host);

  close.onclick = () => toggle();

  const text = (selector) => document.querySelector(selector)?.textContent?.trim() || '';
  const video = () => document.querySelector('video');
  const track = () => {
    const meta = navigator.mediaSession && navigator.mediaSession.metadata;
    const media = video();
    const byline = text('ytmusic-player-bar .byline').split('•')[0].trim();
    return {
      title: (meta && meta.title) || text('ytmusic-player-bar .title'),
      artist: (meta && meta.artist) || byline,
      album: (meta && meta.album) || '',
      duration: media && Number.isFinite(media.duration) ? media.duration : 0,
    };
  };

  let rendered = [];
  let active = -1;
  let visible = false;
  let lastKey = '';
  const seek = (at) => {
    const media = video();
    if (media) media.currentTime = at;
  };

  const paint = () => {
    const media = video();
    // Unsynced lyrics carry -1 timestamps; there is nothing to follow.
    if (!media || !rendered.length || rendered[0].at < 0) return;
    const now = media.currentTime;
    let index = -1;
    for (let i = 0; i < rendered.length && rendered[i].at <= now + 0.15; i++) index = i;
    if (index === active) return;
    active = index;
    lines.querySelectorAll('.line').forEach((node, i) => node.classList.toggle('active', i === index));
    const node = lines.children[index];
    if (node) node.scrollIntoView({ block: 'center', behavior: 'smooth' });
  };

  const report = () => {
    if (!visible) return;
    const current = track();
    const key = `${current.title}\u0000${current.artist}\u0000${current.duration}`;
    if (key === lastKey) return;
    lastKey = key;
    const note = document.createElement('p');
    note.className = 'note';
    note.textContent = 'Looking for synced lyrics…';
    lines.replaceChildren(note);
    rendered = [];
    active = -1;
    send({ type: 'state', ...current, visible: true });
  };

  const toggle = () => {
    visible = !visible;
    panel.classList.toggle('open', visible);
    if (visible) {
      if (!document.contains(host)) document.documentElement.append(host);
      lastKey = '';
      report();
    }
    send({ type: 'visibility', visible });
  };

  window.__musicWindowLyrics = {
    toggle,
    show(payload) {
      rendered = Array.isArray(payload.lines) ? payload.lines : [];
      active = -1;
      lines.replaceChildren();
      if (!rendered.length) {
        const note = document.createElement('p');
        note.className = 'note';
        note.textContent = payload.note || 'No synced lyrics found.';
        lines.append(note);
      } else {
        rendered.forEach((line) => {
          const node = document.createElement('p');
          node.className = 'line';
          node.textContent = line.text;
          if (line.at >= 0) node.onclick = () => seek(line.at);
          lines.append(node);
        });
      }
      send({ type: 'rendered', count: rendered.length });
      paint();
    },
  };

  setInterval(() => {
    if (!visible) return;
    if (!document.contains(host)) document.documentElement.append(host);
    report();
    paint();
  }, 300);
})();
