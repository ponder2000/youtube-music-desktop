// Runs only in the Music Window offline content world, never in the page's own world.
(() => {
  const origin = __ORIGIN__;
  if (location.origin !== origin) return;
  if (window.__musicWindowOffline) return;
  const handler = window.webkit && window.webkit.messageHandlers
    && window.webkit.messageHandlers.musicOffline;
  if (!handler) return;
  window.__musicWindowOffline = true;

  let active = true;
  let timer = 0;
  let last = null;

  const offlinePromo = () => {
    for (const host of document.querySelectorAll('ytmusic-background-promo-renderer')) {
      const name = host.getAttribute('icon-name') || '';
      if (name.includes('offline-no-content')) return true;
      if (host.shadowRoot && host.shadowRoot.querySelector('yt-icon[icon^="offline-no-content"]')) {
        return true;
      }
      if (host.querySelector && host.querySelector('yt-icon[icon^="offline-no-content"]')) {
        return true;
      }
    }
    return false;
  };

  const check = () => {
    if (!active) return;
    const offline = offlinePromo();
    if (offline === last) return;
    last = offline;
    try {
      handler.postMessage(JSON.stringify({ offline }));
    } catch (_) {}
  };

  const schedule = () => {
    if (!active || timer) return;
    timer = setTimeout(() => {
      timer = 0;
      check();
    }, 40);
  };

  const observer = new MutationObserver(schedule);
  const root = document.documentElement;
  if (root) {
    observer.observe(root, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ['icon-name'],
    });
  }
  window.addEventListener('online', schedule);
  window.addEventListener('offline', schedule);
  window.addEventListener('pagehide', () => {
    active = false;
    if (timer) clearTimeout(timer);
    observer.disconnect();
  }, { once: true });

  check();
})();
