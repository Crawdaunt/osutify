(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const { getCurrentWindow } = window.__TAURI__.window;

  window.player = {
    library: (action = null) => invoke('cmd_library', { action: action ?? null }),
    setup: (lang, bindings) => invoke('cmd_setup', { lang, bindings }),
    updates: (action) => invoke('cmd_updates', { action }),
    catalogue: () => invoke('cmd_catalogue'),
    profile: (key) => invoke('cmd_profile', { key }),
    identity: (action, value = null) => invoke('cmd_identity', { action, value: value ?? null }),
    saveCover: (audio, cover) => invoke('cmd_save_cover', { audio, cover }),
    story: (audio, load = false) => invoke('cmd_story', { audio, load: !!load }),
    map: (action, id = null) => invoke('cmd_map', { action, id: id ?? null }),
    preview: (id) => invoke('cmd_preview', { id: String(id) }),
    wallpaper: () => invoke('cmd_wallpaper'),
    status: (media) => { invoke('cmd_status', { media }).catch(() => {}); },
    presence: (track) => { invoke('cmd_discord', { track: track ?? null }).catch(() => {}); },
    appearance: (enabled, cursor) => { invoke('cmd_appearance', { enabled, cursor }).catch(() => {}); },
    miniDelay: (ms) => { invoke('cmd_mini_delay', { ms }).catch(() => {}); },
    window: (cmd) => { invoke('cmd_window', { cmd }).catch(() => {}); },
    listen: (fn) => {
      listen('action', (event) => {
        const [id, value] = event.payload || [];
        if (id) fn(id, value);
      });
    }
  };

  window.addEventListener('mousedown', (e) => {
    if (e.button !== 0) return;
    const el = e.target instanceof Element ? e.target : e.target?.parentElement;
    if (!el) return;
    if (el.closest('button, input, select, a, label, dialog, [popover], #controls, #artModes, #stageView, .time')) return;
    if (el.closest('header')) {
      if (e.detail === 2) {
        invoke('cmd_window', { cmd: 'max' }).catch(() => {});
      } else {
        e.preventDefault();
        invoke('cmd_window', { cmd: 'drag' }).catch(() => {
          getCurrentWindow().startDragging().catch(() => {});
        });
      }
    } else if (window.innerWidth <= 600 && el.closest('#art, #caption, #idleTitle, aside')) {
      const artModes = document.getElementById('artModes');
      if (artModes && !artModes.hidden && e.clientY > 36) return;
      e.preventDefault();
      invoke('cmd_window', { cmd: 'drag' }).catch(() => {
        getCurrentWindow().startDragging().catch(() => {});
      });
    }
  });
})();
