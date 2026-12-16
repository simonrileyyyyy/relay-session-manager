// window.api for the Rust app: the same calls as the Electron preload (shim-api.js is generated
// from it), sent to Rust as one `rl_api` command. Also stands in for what Electron gave the page
// for free: the window buttons over the title bar, dragging the window, zoom, local file URLs.
(() => {
  if (window.__rlShim) return;
  window.__rlShim = true;
  const T = () => window.__TAURI_INTERNALS__;
  const call = (ch, args) => T().invoke('rl_api', { ch, args: (args || []).map((v) => (v === undefined ? null : v)) });
  const ORDERED = new Set(['terminal-input', 'terminal-resize', 'close-terminal']);
  const fire = (ch, args) => {
    if (ORDERED.has(ch)) { T().invoke('rl_send', { ch, args: (args || []).map((v) => (v === undefined ? null : v)) }).catch((e) => console.warn('[api]', ch, e)); return; }
    call(ch, args).catch((e) => console.warn('[api]', ch, e));
  };
  const on = (ch, fn) => {
    const go = () => window.__TAURI__.event.listen(ch, (e) => {
      const p = e.payload;
      try { fn(...(Array.isArray(p) ? p : p === undefined || p === null ? [] : [p])); } catch (err) { console.error('[api] ' + ch, err); }
    });
    if (window.__TAURI__ && window.__TAURI__.event) go(); else setTimeout(() => on(ch, fn), 20);
  };
  const calls = window.__rlApiCalls ? window.__rlApiCalls(call, fire, on) : {};
  let zoom = 1;
  const api = {};
  for (const k of Object.keys(calls)) api[k] = calls[k];
  Object.assign(api, {
    setZoom: (f) => { zoom = Number(f) || 1; fire('rl-set-zoom', [zoom]); },
    getZoom: () => zoom,
    // Paths of dropped files come from the host (see the drop relay below).
    getPathForFile: (file) => (file && (dropPaths.get(fileKey(file)) || file.path)) || '',
    platform: /Mac/.test(navigator.platform) ? 'darwin' : /Linux/.test(navigator.platform) ? 'linux' : 'win32',
    setTitlebarColors: (c) => { paintButtons(c); fire('set-titlebar-colors', [c]); },
  });
  window.api = api;

  // --- Files dropped from Explorer, Rusty Files or any other app ---
  // WebView2 hands the page File objects without their paths. The drop is held for a moment:
  // the files go to the host, which reads each path, then the same drop is replayed to the
  // element it landed on, and getPathForFile answers from the paths that came back.
  const dropPaths = new Map();
  const fileKey = (f) => f.name + '|' + f.size + '|' + f.lastModified;
  const waiting = new Map();
  let dropSeq = 0;
  on('rl-drop-paths', (id, paths) => { const w = waiting.get(id); if (w) { waiting.delete(id); w(paths || []); } });
  window.addEventListener('drop', (e) => {
    if (e.__rlReplay || !e.isTrusted) return;
    const files = e.dataTransfer && e.dataTransfer.files;
    const wv = window.chrome && window.chrome.webview;
    if (!files || !files.length || !wv || !wv.postMessageWithAdditionalObjects) return;
    const list = [...files];
    e.preventDefault(); e.stopImmediatePropagation();
    const target = e.target, init = { bubbles: true, cancelable: true, composed: true, clientX: e.clientX, clientY: e.clientY, screenX: e.screenX, screenY: e.screenY, shiftKey: e.shiftKey, ctrlKey: e.ctrlKey, altKey: e.altKey, metaKey: e.metaKey };
    const id = String(++dropSeq);
    const replay = (paths) => {
      list.forEach((f, i) => { if (paths[i]) dropPaths.set(fileKey(f), paths[i]); });
      if (dropPaths.size > 500) dropPaths.delete(dropPaths.keys().next().value);
      const dt = new DataTransfer();
      for (const f of list) dt.items.add(f);
      const ev = new DragEvent('drop', Object.assign({ dataTransfer: dt }, init));
      ev.__rlReplay = true;
      (target && target.isConnected ? target : document.elementFromPoint(e.clientX, e.clientY) || document.body).dispatchEvent(ev);
    };
    const t = setTimeout(() => { if (waiting.delete(id)) replay([]); }, 1500);
    waiting.set(id, (paths) => { clearTimeout(t); replay(paths); });
    try { wv.postMessageWithAdditionalObjects('rl-drop:' + id, files); } catch (err) { waiting.delete(id); clearTimeout(t); replay([]); }
  }, true);

  // Local files for <img>/<video>/<audio>: the webview can't load file:/// from the app's page.
  window.rlFileUrl = (p) => {
    const s = String(p || '').replace(/\\/g, '/');
    return (api.platform === 'win32' ? 'http://asset.localhost/' : 'asset://localhost/') + encodeURIComponent(s);
  };

  // --- Window buttons (Electron drew these over the title bar) ---
  const W = () => window.__TAURI__.window.getCurrentWindow();
  let colors = { color: '#0b0c0e', symbolColor: '#ffffff' };
  let box = null;
  function paintButtons(c) {
    if (c && c.color) colors = c;
    if (!box) return;
    box.style.setProperty('--rl-wb-fg', colors.symbolColor);
  }
  const ICONS = {
    min: '<svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 5h10" stroke="currentColor" stroke-width="1"/></svg>',
    max: '<svg width="10" height="10" viewBox="0 0 10 10"><rect x=".5" y=".5" width="9" height="9" fill="none" stroke="currentColor" stroke-width="1"/></svg>',
    restore: '<svg width="10" height="10" viewBox="0 0 10 10"><path d="M2.5 2.5V.5h7v7h-2M.5 2.5h7v7h-7z" fill="none" stroke="currentColor" stroke-width="1"/></svg>',
    close: '<svg width="10" height="10" viewBox="0 0 10 10"><path d="M0 0l10 10M10 0L0 10" stroke="currentColor" stroke-width="1.1"/></svg>',
  };
  function buildButtons() {
    if (box || !document.body) return;
    const st = document.createElement('style');
    st.textContent = `
      #rl-winbtns { position: fixed; top: 0; right: 0; z-index: 2147483000; display: flex; height: var(--rl-wb-h, 36px); -webkit-app-region: no-drag; }
      #rl-winbtns button { all: unset; width: 46px; height: 100%; display: grid; place-items: center; color: var(--rl-wb-fg, #fff); opacity: .85; cursor: default; }
      #rl-winbtns button:hover { background: rgba(128,128,128,.18); opacity: 1; }
      #rl-winbtns button.x:hover { background: #c42b1c; color: #fff; }`;
    document.head.appendChild(st);
    box = document.createElement('div');
    box.id = 'rl-winbtns';
    box.innerHTML = `<button class="m" title="Minimise">${ICONS.min}</button><button class="mx" title="Maximise">${ICONS.max}</button><button class="x" title="Close">${ICONS.close}</button>`;
    box.querySelector('.m').onclick = () => W().minimize();
    box.querySelector('.mx').onclick = () => W().toggleMaximize();
    box.querySelector('.x').onclick = () => W().close();
    document.body.appendChild(box);
    paintButtons();
    const fit = () => {
      const tb = document.getElementById('cl-titlebar');
      const h = tb && tb.offsetHeight ? tb.offsetHeight : 36;
      box.style.setProperty('--rl-wb-h', h + 'px');
      W().isMaximized().then((m) => { box.querySelector('.mx').innerHTML = m ? ICONS.restore : ICONS.max; box.querySelector('.mx').title = m ? 'Restore' : 'Maximise'; }).catch(() => {});
    };
    fit();
    window.addEventListener('resize', fit);
    setTimeout(fit, 500);
  }

  // --- Dragging the window by the regions the page marks with -webkit-app-region: drag ---
  function regionOf(el) {
    for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
      const r = getComputedStyle(n).webkitAppRegion || getComputedStyle(n).getPropertyValue('-webkit-app-region');
      if (r === 'no-drag') return 'no-drag';
      if (r === 'drag') return 'drag';
      if (/^(BUTTON|INPUT|TEXTAREA|SELECT|A)$/.test(n.tagName)) return 'no-drag';
    }
    return '';
  }
  document.addEventListener('mousedown', (e) => {
    if (e.button !== 0 || regionOf(e.target) !== 'drag') return;
    if (e.detail === 2) { W().toggleMaximize(); return; }
    W().startDragging();
  });

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', buildButtons);
  else buildButtons();
})();
