(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;

  listen('pill-layout', (event) => {
    const rect = event.payload;
    if (!rect) return;
    for (const key of ['left', 'top', 'width', 'height']) {
      if (rect[key] !== undefined) {
        document.documentElement.style.setProperty('--pill-' + key, rect[key] + 'px');
      }
    }
  });

  const listeners = [];
  listen('media', (event) => {
    for (const fn of listeners) fn(event.payload);
  });

  window.capsule = {
    action: (id, value = null) => {
      invoke('cmd_pill_action', { id, value: value ?? null }).catch(() => {});
    },
    listen: (fn) => {
      listeners.push(fn);
    }
  };

  window.addEventListener('DOMContentLoaded', () => {
    invoke('cmd_pill_ready').catch(() => {});
  });
})();
