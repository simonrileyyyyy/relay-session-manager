// Relay Session Manager shell: the prototype's sidebar, header, menus and pages, fed by the app's real data.
// The app's own renderer (app.js) keeps running underneath and still owns sessions and terminals;
// this file only draws the interface and calls into it.
(() => {
  'use strict';
  const esc = (s) => String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const $ = (id) => document.getElementById(id);
  const g = (name) => { try { return eval(name); } catch { return undefined; } }; // app.js top-level let/const
  const lastSeg = (p) => String(p || '').split(/[\\/]/).filter(Boolean).pop() || String(p || '');
  // Relay's mark: the lime diamond with a hollow centre. Same drawing as the app icon.
  const RELAY_MARK = '<svg class="sm-mark" viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path fill="currentColor" fill-rule="evenodd" d="M12 2.5 21.5 12 12 21.5 2.5 12zM12 8.3 15.7 12 12 15.7 8.3 12z"/><path fill="currentColor" d="M12 10.4 13.6 12 12 13.6 10.4 12z"/></svg>';
  const ICO = {
    hook: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2 4 14h7l-1 8 9-12h-7z"/></svg>',
    agent: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="8" r="3.5"/><path d="M5 20a7 7 0 0 1 14 0"/></svg>',
    kit: '<svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l2.2 5.3L20 9l-4.4 3.8L17 18.5 12 15.6 7 18.5l1.4-5.7L4 9l5.8-.7z"/></svg>',
    file: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/></svg>',
    link: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M10 14a5 5 0 0 0 7 0l3-3a5 5 0 0 0-7-7l-1 1"/><path d="M14 10a5 5 0 0 0-7 0l-3 3a5 5 0 0 0 7 7l1-1"/></svg>',
    tool: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.5 2.5-2.4-.6-.6-2.4z"/></svg>',
    plug: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 3v5M15 3v5"/><path d="M6 8h12v3a6 6 0 0 1-12 0V8z"/><path d="M12 17v4"/></svg>',
    back: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M15 18l-6-6 6-6"/></svg>',
    eye: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/></svg>',
    edit: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20h4L19 9l-4-4L4 16v4z"/><path d="M13.5 6.5l4 4"/></svg>',
    copy: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="8" y="8" width="12" height="12" rx="2"/><path d="M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2"/></svg>',
    play: '<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M8 5l11 7-11 7z"/></svg>',
    plus: '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3.2" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>',
    plusS: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"><path d="M12 5v14M5 12h14"/></svg>',
    find: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="M20 20l-3.5-3.5"/></svg>',
    chev: '<svg class="chev" width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3.4" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>',
    pin: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 17v5M9 3h6l-1 7 4 3v2H6v-2l4-3z"/></svg>',
    pinOn: '<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 17v5M9 3h6l-1 7 4 3v2H6v-2l4-3z"/></svg>',
    archive: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="5" rx="1"/><path d="M5 9v10a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V9M10 13h4"/></svg>',
    gear: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.65 1.65 0 0 0 4.68 15a1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.65 1.65 0 0 0 9 4.68a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.65 1.65 0 0 0 19.4 9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/></svg>',
    remote: '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="2" fill="currentColor" stroke="none"/><path d="M8.5 15.5a5 5 0 0 1 0-7M15.5 8.5a5 5 0 0 1 0 7"/><path d="M5.6 18.4a9 9 0 0 1 0-12.8M18.4 5.6a9 9 0 0 1 0 12.8"/></svg>',
    stop: '<svg width="13" height="13" viewBox="0 0 24 24" fill="currentColor"><rect x="5" y="5" width="14" height="14" rx="2"/></svg>',
    folder: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>',
    set: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 6h10M18 6h2M4 12h4M12 12h8M4 18h12"/><circle cx="16" cy="6" r="2"/><circle cx="10" cy="12" r="2"/><circle cx="18" cy="18" r="2"/></svg>',
    plan: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6h11M9 12h11M9 18h11"/><path d="M4 6l1 1 2-2M4 12l1 1 2-2M4 18h2"/></svg>',
    agent: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M6 3h9l4 4v14H6z"/><path d="M14 3v5h5M9 13h7M9 17h5"/></svg>',
    stats: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M5 20V11M12 20V4M19 20v-6"/></svg>',
    check: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>',
    dots: '<svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><circle cx="5" cy="12" r="2"/><circle cx="12" cy="12" r="2"/><circle cx="19" cy="12" r="2"/></svg>',
    trash: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3"/></svg>',
    open: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>',
    dot: '<svg width="16" height="16" viewBox="0 0 24 24"><rect x="8" y="8" width="8" height="8" transform="rotate(45 12 12)" style="fill:var(--accent)"/></svg>',
    x: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.8" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>',
  };

  // ------------------------------------------------------------------ data helpers
  const titleOf = (s) => s.name || s.aiTitle || s.summary || s.firstPrompt || 'New session';
  const ago = (iso) => {
    const t = Date.parse(iso); if (!t) return '';
    const m = Math.max(0, (Date.now() - t) / 60000);
    if (m < 1) return 'now'; if (m < 60) return Math.floor(m) + 'm'; if (m < 1440) return Math.floor(m / 60) + 'h'; return Math.floor(m / 1440) + 'd';
  };
  function stateOf(id) {
    const att = g('attentionSessions'), busy = g('sessionBusyState'), live = g('activePtyIds');
    if (att && att.has(id)) return 'needs';
    if (busy && busy.get(id)) return 'working';
    if (live && live.has(id)) return 'live';
    return 'idle';
  }
  const STATE_TEXT = { needs: 'Needs you', working: 'Working', live: 'Running', idle: 'Not running' };
  function allSessions() {
    const out = [];
    for (const p of g('cachedProjects') || []) for (const s of p.sessions || []) if (!s.archived) out.push({ s, p });
    const pend = g('pendingSessions');
    if (pend) for (const [, v] of pend) if (v && v.session && !out.some((x) => x.s.sessionId === v.session.sessionId)) out.push({ s: v.session, p: { projectPath: v.projectPath || v.session.projectPath, sessions: [] } });
    return out;
  }
  const findSession = (id) => allSessions().find((x) => x.s.sessionId === id);

  // ------------------------------------------------------------------ build the shell
  const prefs = Object.assign({ closed: {}, expanded: {}, width: 300, moved: {} }, JSON.parse(localStorage.smShell || '{}'));
  if (!prefs.moved) prefs.moved = {};
  const savePrefs = () => { localStorage.smShell = JSON.stringify(prefs); };
  let query = '';
  function build() {
    const app = $('app-container'), area = $('terminal-area');
    if (!app || !area || $('sm-side')) return !!$('sm-side');
    const side = document.createElement('aside');
    side.id = 'sm-side';
    side.innerHTML = '<div id="sm-grip" title="Drag to resize. Double-click to reset."></div>'
      + '<div class="sm-top"><div class="sm-brand" title="Relay Session Manager">' + RELAY_MARK + '<b>Relay</b></div>'
      + '<div class="sm-findrow"><div class="sm-find">' + ICO.find + '<input id="sm-q" placeholder="Find a session" autocomplete="off" spellcheck="false"></div>'
      + '<button class="sm-newsq" id="sm-new" title="New session (Ctrl+N)" aria-label="New session">' + ICO.plusS + '</button><button class="sm-newsq" id="sm-collapse" title="Make sessions compact (Ctrl+B)" aria-label="Make sessions compact"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 6l-6 6 6 6"/></svg></button></div></div>'
      + '<div class="sm-mode" id="sm-mode" role="tablist"><span class="sm-thumb"></span><button data-m="sessions" role="tab">Sessions</button><button data-m="projects" role="tab">Projects</button></div>'
      + '<button id="sm-expand" title="Expand sessions (Ctrl+B)" aria-label="Expand sessions"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6l6 6-6 6"/></svg></button>'
      + '<div id="sm-list" role="navigation" aria-label="Sessions"></div><div id="sm-plist" role="navigation" aria-label="Projects" style="display:none"></div>'
      + '<div class="sm-foot"><div id="sm-meters"></div><div class="sm-foot-row"><button class="sm-sq" id="sm-gear" title="Settings, plans, agent files, stats" aria-label="Menu"><span>' + ICO.gear + '</span></button><span class="info" id="sm-info"></span></div></div>';
    app.insertBefore(side, app.firstChild);
    const tb = $('cl-titlebar');
    if (tb) { tb.insertBefore(side.querySelector('.sm-brand'), tb.firstChild); document.body.classList.add('sm-tb'); }
    // show/hide the side bars (like VS Code): Sessions on the left, Files on the right in the Code view
    if (tb) {
      const pl = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/><path class="fill" d="M4 5h5v14H4z"/></svg>';
      const pr = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M15 4v16"/><path class="fill" d="M15 5h5v14h-5z"/></svg>';
      const panes = document.createElement('div'); panes.className = 'sm-panes';
      panes.innerHTML = '<button id="sm-pane-l" title="Hide sessions (Ctrl+B)" aria-label="Sessions sidebar">' + pl + '</button><button id="sm-pane-r" title="Hide files (Ctrl+Alt+B)" aria-label="Files column">' + pr + '</button>';
      tb.appendChild(panes);
    }
    document.documentElement.style.setProperty('--sm-side-w', prefs.width + 'px');

    const bar = document.createElement('header');
    bar.id = 'sm-bar';
    bar.innerHTML = '<div class="loc"><h1 id="sm-title"></h1><div class="sub" id="sm-sub"></div></div>'
      + '<div class="sm-actions"><div class="sm-tabs" role="tablist"><span class="sm-thumb"></span><button class="sm-tab" data-v="chat">Chat</button><button class="sm-tab" data-v="terminal">Terminal</button>' + (window.__rlShim ? '<button class="sm-tab" data-v="split">Split</button>' : '') + '</div>'
      + '<button class="sm-hbtn sm-remote" id="sm-remote" title="Remote Control" aria-label="Remote Control">' + ICO.remote + '</button>'
      + '<button class="sm-hbtn sm-stopsq" id="sm-stop" title="Stop this session" aria-label="Stop">' + ICO.stop + '</button>' + (window.__rlShim ? '<button class="sm-hbtn sm-power" id="sm-power" title="Shut down when all sessions finish" aria-label="Shut down when all sessions finish" aria-pressed="false"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3v9"/><path d="M6.4 6.6a8 8 0 1 0 11.2 0"/></svg></button>' : '') + '<button class="sm-hbtn sm-updbtn" id="sm-upd" hidden title="A new version is downloaded. Click to restart Relay and finish updating.">Update</button><button class="sm-hbtn sm-gearbtn" id="sm-gear2" title="Settings, plans, agent files, stats" aria-label="Menu">' + ICO.gear + '</button></div>';
    area.insertBefore(bar, area.firstChild);

    const veil = document.createElement('div');
    veil.id = 'sm-veil'; veil.className = 'sm-layer';
    veil.innerHTML = '<div id="sm-sheet" role="dialog" aria-modal="true"><div class="s-head"><h2 id="sm-s-title"></h2><div class="s-tabs" id="sm-s-tabs" role="tablist"></div><span class="sub" id="sm-s-sub"></span><button class="sm-sq" id="sm-s-close" aria-label="Close"><span>' + ICO.x + '</span></button></div><div class="s-body" id="sm-s-body"></div><div class="s-grip" title="Drag to resize"></div></div>';
    document.body.appendChild(veil);
    sheetResize(veil.querySelector('#sm-sheet'));

    wire();
    return true;
  }

  // ------------------------------------------------------------------ sidebar
  let listSig = '';
  let renaming = false;

  // ---- right-click on a session
  function sessionMenu(row, id) {
    const x = findSession(id); if (!x) return;
    const live = g('activePtyIds'); const running = !!(live && live.has && live.has(id));
    const dir = x.s.projectPath || x.p.projectPath;
    menu(row, [
      id === g('activeSessionId') ? null : { icon: 'play', label: 'Open', run: () => openId(id) },
      running ? { icon: 'stop', label: 'Stop session', run: () => setTimeout(() => askStop(row, id), 0) } : null,
      '-',
      { icon: 'edit', label: 'Rename', run: () => renameRow(id) },
      { icon: x.s.starred ? 'pinOn' : 'pin', label: x.s.starred ? 'Unpin' : 'Pin', run: () => act(id, 'pin') },
      { icon: 'archive', label: 'Archive', run: () => act(id, 'archive') },
      '-',
      { icon: 'open', label: 'Open folder location', run: () => window.api.openPath(dir) },
      { icon: 'copy', label: 'Copy session ID', run: () => { (window.api.writeClipboard ? Promise.resolve(window.api.writeClipboard(id)) : navigator.clipboard.writeText(id)).then(() => toast('Session ID copied'), () => toast('Could not copy')); } },
      '-',
      { icon: 'trash', danger: true, label: 'Delete session', run: () => {
        if (running) { toast('Stop the session first'); return; }
        menu(row, [
          { head: 'Delete "' + titleOf(x.s).slice(0, 40) + '"?' },
          { icon: 'x', label: 'Cancel', run: () => {} },
          { icon: 'trash', danger: true, label: 'Delete session', hint: 'to Recycle Bin', run: async () => {
            if (typeof window.api.clTrashSessions !== 'function') { toast('Not available'); return; }
            const r = await window.api.clTrashSessions([id]).catch(() => null);
            if (!r || r.error || !r.trashed) { toast('Could not delete'); return; }
            for (const p of g('cachedProjects') || []) p.sessions = (p.sessions || []).filter((s2) => s2.sessionId !== id);
            toast('Session moved to the Recycle Bin'); renderList(true);
            const lp = g('loadProjects'); if (lp) lp().catch(() => {});
          } },
        ]);
      } },
    ].filter(Boolean));
  }
  function renameRow(id) {
    const x = findSession(id); const row = document.querySelector('.sm-row[data-id="' + CSS.escape(id) + '"]'); if (!x || !row) return;
    const t = row.querySelector('.t'); if (!t) return;
    renaming = true;
    const input = document.createElement('input'); input.className = 'sm-rename'; input.value = titleOf(x.s); input.setAttribute('aria-label', 'Session name');
    t.replaceWith(input); input.focus(); input.select();
    let done = false;
    const finish = async (save) => {
      if (done) return; done = true;
      const name = input.value.trim();
      if (save && name && name !== titleOf(x.s)) {
        try { await window.api.renameSession(id, name); x.s.name = name; x.s.customTitle = name; toast('Renamed'); } catch { toast('Could not rename'); }
      }
      renaming = false; renderList(true);
      const lp = g('loadProjects'); if (lp) lp().catch(() => {});
    };
    input.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter') finish(true); if (e.key === 'Escape') finish(false); });
    input.addEventListener('blur', () => finish(true));
    ['click', 'mousedown', 'dblclick'].forEach((ev) => input.addEventListener(ev, (e) => e.stopPropagation()));
  }
  // ---- Projects mode: our own list; the app's project pages show in the main area
  let sideMode = localStorage.smSideMode === 'projects' ? 'projects' : 'sessions', plistSig = '';
  function setSideMode(m, quiet) {
    sideMode = m; localStorage.smSideMode = m;
    document.body.classList.toggle('sm-projects', m === 'projects');
    $('sm-list').style.display = m === 'projects' ? 'none' : '';
    $('sm-plist').style.display = m === 'projects' ? '' : 'none';
    const mo = $('sm-mode'); mo.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b.dataset.m === m)); mo.dataset.m = m;
    $('sm-q').placeholder = m === 'projects' ? 'Find a project' : 'Find a session';
    $('sm-new').title = m === 'projects' ? 'New project' : 'New session (Ctrl+N)';
    const tab = document.querySelector('.sidebar-tab[data-tab="sessions"]');
    if (tab && g('activeTab') !== 'sessions') tab.click();
    if (m !== 'projects') closeProj();
    plistSig = ''; if (m === 'projects') { loadProj(); renderProjects(); } else if (!quiet) renderList(true);
  }
  const PSTATE = { attention: 'Needs you', working: 'Working', unread: 'New replies', woke: 'Back from snooze' };
  function renderProjects() {
    const box = $('sm-plist'); if (!box || sideMode !== 'projects') return;
    let projects = projTree.slice();
    const q = query.trim().toLowerCase();
    const sel = projOpen;
    const live = g('activePtyIds'), att = g('attentionSessions');
    const info = projects.map((p) => { const ss = projSessions(p); const st = ss.some((x) => att && att.has && att.has(x.sessionId)) ? 'attention' : ss.some((x) => live && live.has && live.has(x.sessionId)) ? 'working' : '';
      const t = Math.max(Date.parse(p.modified || 0) || 0, ...ss.map((x) => Date.parse(x.modified || 0) || 0));
      return { p, st, sub: ss.length + ' session' + (ss.length === 1 ? '' : 's') + ' · ' + relTime(new Date(t).toISOString()), t }; })
      .filter((x) => !q || (x.p.name + ' ' + (x.p.folders || []).map((f) => f.path).join(' ')).toLowerCase().includes(q));
    const open = info.filter((x) => x.p.status !== 'done').sort((a, b) => b.t - a.t), done = info.filter((x) => x.p.status === 'done');
    const sig = JSON.stringify([q, sel, info.map((x) => [x.p.id, x.p.name, x.st, x.sub, x.p.status])]);
    if (sig === plistSig) return; plistSig = sig;
    const row = (x) => '<div class="sm-row sm-prow' + (x.p.id === sel ? ' active' : '') + (x.p.status === 'done' ? ' done' : '') + '" data-pid="' + esc(x.p.id) + '" title="' + esc(x.p.root || '') + '"><span class="sm-dia ' + (x.st === 'attention' ? 'needs' : x.st === 'working' ? 'working' : '') + '"></span><span class="txt"><span class="t">' + esc(x.p.name) + '</span><span class="why">' + esc(PSTATE[x.st] || x.sub) + '</span></span></div>';
    patch(box, !projects.length
      ? '<div class="sm-pempty"><b>No projects yet</b><p>A project is one piece of work: its folders, a brief Claude reads, a plan with progress, and the sessions working on it.</p><button class="sm-pnew" type="button">' + ICO.plusS + '<span>New project</span></button></div>'
      : (open.length ? '<div class="sm-rows">' + open.map(row).join('') + '</div>' : '')
        + (done.length ? '<div class="sm-plabel">Done · ' + done.length + '</div><div class="sm-rows">' + done.map(row).join('') + '</div>' : '')
        + (!info.length ? '<div class="sm-empty">No project matches “' + esc(q) + '”.</div>' : ''));
  }
  function newProject() { smNewProject(); }
  /* ================================================================ Relay projects
     One page per project: sessions, the brief, plan, todos, folders. The data is
     the app's project store (projects.js); only the interface is Relay's. */
  let projTree = [], projOpen = null, projOpenedFrom = null, projLoading = false;
  const relTime = (iso) => { const t = Date.parse(iso || ''); if (!t) return ''; const m = Math.round((Date.now() - t) / 60000); if (m < 1) return 'just now'; if (m < 60) return m + 'm ago'; const h = Math.round(m / 60); if (h < 24) return h + 'h ago'; const d = Math.round(h / 24); return d < 30 ? d + 'd ago' : new Date(t).toLocaleDateString(); };
  const MANAGED = /<!--\s*relay:managed\s*-->[\s\S]*?<!--\s*\/relay:managed\s*-->\r?\n?/;
  async function loadProj() {
    if (projLoading) return; projLoading = true;
    try { const t = await window.api.getProjectTree(false); projTree = (t && t.projects) || []; } catch {} finally { projLoading = false; }
    // warm the cache so opening any project draws at once
    for (const p of projTree) if (!projData.has(p.id)) fetchProjData(p).catch(() => {});
    plistSig = ''; renderProjects();
    if (projOpen) { if (!projTree.some((p) => p.id === projOpen)) closeProj(); else refreshProj(); }
  }
  /* What the page shows besides the checklist; when this is unchanged nothing is rebuilt. */
  function pageSig(p) {
    const live = g('activePtyIds'), att = g('attentionSessions');
    return JSON.stringify([p.name, p.status, p.root, (p.folders || []).map((f) => f.path), Math.floor(Date.now() / 60000),
      projSessions(p).map((x) => [x.sessionId, x.name || x.summary || '', att && att.has && att.has(x.sessionId) ? 2 : live && live.has && live.has(x.sessionId) ? 1 : 0])]);
  }
  // the user is typing or editing on the page: rebuilding now would drop focus, the caret or half-typed text
  const busyOnPage = (el) => !!planModel || (el.contains(document.activeElement) && /^(INPUT|TEXTAREA)$/.test(document.activeElement.tagName));
  function refreshProj() {
    const el = $('sm-proj'), p = projTree.find((x) => x.id === projOpen); if (!el || !p) return;
    if (el.dataset.sig !== pageSig(p)) { if (busyOnPage(el)) el.dataset.dirty = '1'; else paintProj(false); return; }
    if (!planModel) fetchProjData(p).then((n) => { if (projOpen === p.id && !planModel) paintPlan(p, n.plan); }).catch(() => {});
  }
  if (window.api.onProjectsChanged) window.api.onProjectsChanged(() => loadProj());
  if (window.api.onProjectPlanChanged) window.api.onProjectPlanChanged((pid) => {
    const p = projTree.find((x) => x.id === pid); if (!p) return;
    fetchProjData(p).then((n) => { if (projOpen === pid && !planModel) paintPlan(p, n.plan); plistSig = ''; renderProjects(); }).catch(() => {});
  });
  // opening any session (search, shortcuts, notifications) leaves the project page
  setInterval(() => { if (projOpen && g('activeSessionId') !== projOpenedFrom) closeProj(); else if (projOpen && !document.hidden) { const el = $('sm-proj'); const p = projTree.find((x) => x.id === projOpen); if (el && p && el.dataset.sig !== pageSig(p) && !busyOnPage(el)) paintProj(false); } }, 1500);
  setInterval(() => { if (sideMode === 'projects' && !document.hidden) loadProj(); }, 15000);
  function projSessions(p) {
    const all = [];
    for (const f of g('cachedProjects') || []) for (const x of f.sessions || []) if (!x.archived && (x.projectId === p.id || (p.sessions || []).some((y) => (y.sessionId || y.id || y) === x.sessionId))) all.push(x);
    // a session started here but not saved yet (no message sent) is only in the open terminals
    const os = g('openSessions'), live = g('activePtyIds');
    if (os) for (const [id, e] of os) { const x = e && e.session; if (x && !e.closed && x.projectId === p.id && live && live.has && live.has(id) && !all.some((y) => y.sessionId === id)) all.push({ ...x, sessionId: id }); }
    return all.sort((a, b) => Date.parse(b.modified || 0) - Date.parse(a.modified || 0));
  }
  function closeProj() { planModel = null; const el = $('sm-proj'); if (el) el.remove(); projOpen = null; plistSig = ''; renderProjects(); }
  let openTok = 0;
  async function openProj(id) {
    if (projOpen === id && $('sm-proj') && planModel) return;   // already open and being edited: keep the edits
    const tok = ++openTok;
    if (projOpen !== id) { planModel = null; planMeta = null; }
    const pp = projTree.find((x) => x.id === id);
    if (pp && !projData.has(id)) { try { await fetchProjData(pp); } catch {} }
    if (tok !== openTok) return;   // another project was clicked meanwhile
    projOpen = id; projOpenedFrom = g('activeSessionId');
    let el = $('sm-proj');
    if (!el) { el = document.createElement('section'); el.id = 'sm-proj'; $('main').appendChild(el); wireProj(el); }
    plistSig = ''; renderProjects(); paintProj(true);
  }
  function askStop(anchor, id) {
    if (!id) return;
    menu(anchor, [
      { head: 'Stop this session?' },
      { icon: 'x', label: 'Keep it running', run: () => {} },
      { icon: 'stop', danger: true, label: 'Stop session', hint: 'resume it any time', run: () => { const f = g('confirmAndStopSession'); if (f) f(id, { confirmed: true }); else if (window.api.stopSession) window.api.stopSession(id); } },
    ], true);
  }
  async function newInProject(p, runtime) {
    if (!runtime) { pickAgent((rt) => newInProject(p, rt)); return; }
    const target = { projectPath: p.defaultCwd || p.root, projectId: p.id, trackId: null, projectName: p.name };
    let opts = {}; try { if (typeof window.resolveDefaultSessionOptions === 'function') opts = await window.resolveDefaultSessionOptions(target); } catch {}
    opts = { ...(opts || {}), runtime };
    const ln = g('launchNewSession'); if (!ln) { toast('Could not start a session'); return; }
    closeProj(); await ln(target, opts);
  }
  function projMenu(anchor, p) {
    menu(anchor, [
      { head: p.name },
      { icon: 'plusS', label: 'New chat', run: () => newInProject(p) },
      { icon: 'open', label: 'Open folder', run: () => window.api.openPath(p.root) },
      p.status === 'done'
        ? { icon: 'check', label: 'Reopen', run: async () => { await window.api.updateProject(p.id, { status: 'active' }); loadProj(); } }
        : { icon: 'check', label: 'Mark as done', run: async () => { await window.api.updateProject(p.id, { status: 'done' }); loadProj(); } },
      '-',
      { icon: 'trash', danger: true, label: 'Delete project', run: () => menu(anchor, [
        { head: 'Delete "' + p.name + '"?' },
        { icon: 'x', label: 'Cancel', run: () => {} },
        { icon: 'trash', danger: true, label: 'Delete project', hint: 'files stay on disk', run: async () => {
          const r = await window.api.deleteProject(p.id).catch(() => null);
          if (!r || r.error) { toast('Could not delete'); return; }
          if (projOpen === p.id) closeProj(); toast('Deleted "' + p.name + '"'); loadProj();
        } },
      ], true) },
    ], true);
  }
  /* Each project's notes and checklist are cached, so switching draws the whole page at once
     from memory (no Loading, no flicker) and refreshes quietly afterwards. */
  const projData = new Map();
  async function fetchProjData(p) {
    const [f, plan] = await Promise.all([
      window.api.readProjectFile(p.root, 'CLAUDE.md').catch(() => null),
      window.api.getProjectPlan(p.id).catch(() => null),
    ]);
    const failed = !f || f.ok === false || !!f.error;
    const text = (f && (f.content != null ? f.content : f.text)) || '';
    const m = text.match(MANAGED);
    const d = { failed, block: m ? m[0] : '', note: (m ? text.replace(MANAGED, '') : text).replace(/^\n+/, ''), plan: plan && !plan.error ? plan : null };
    projData.set(p.id, d); return d;
  }
  function planView(r) {
    const ph = (r && r.plan && r.plan.phases) || [], todos = (r && r.todos) || [];
    // groups of checkable lines; a plan written as a plain list (no ## headings) is one group of its own
    const grp = [];
    let loose = null;
    for (const x of ph) {
      if (x.single) { if (!loose) { loose = { title: 'Plan', items: [] }; grp.push(loose); } loose.items.push({ kind: 'plan', line: x.line, text: x.title, done: !!x.headingDone }); continue; }
      if (x.items.length) grp.push({ title: x.title.replace(/^Phase\s*\d+\s*:\s*/i, ''), items: x.items.map((it) => ({ kind: 'plan', line: it.line, text: it.text, done: it.done })) });
    }
    if (todos.length) grp.push({ title: grp.length ? 'Other' : 'To do', items: todos.map((it) => ({ kind: 'todos', line: it.line, text: it.text, done: it.done })) });
    const flat = grp.flatMap((g2) => g2.items);
    const all = flat.length, done = flat.filter((i) => i.done).length;
    const item = (it) => '<label class="smp-chk"><input type="checkbox" data-kind="' + it.kind + '" data-line="' + it.line + '"' + (it.done ? ' checked' : '') + '><span>' + esc(it.text) + '</span></label>';
    const groups = grp.map((g2) => { const t = g2.items.filter((i) => i.done).length; return '<div class="smp-grp' + (t === g2.items.length ? ' done' : '') + '"><div class="smp-gt">' + esc(g2.title) + '<small>' + t + '/' + g2.items.length + '</small></div>' + g2.items.map(item).join('') + '</div>'; });
    const list = !r ? '<div class="smp-empty">Could not read the checklist.</div>' : groups.length ? groups.join('')
      : '<div class="smp-blank"><b>Nothing to do yet</b><p>Add tasks below, or let Claude write a step-by-step plan.</p><div class="smp-two"><button class="smp-btn ghost smp-plan-write">' + ICO.edit + '<span>Write a plan</span></button><button class="smp-btn ghost smp-plan-ask">' + ICO.agent + '<span>Ask Claude to plan</span></button></div></div>';
    return { list, groups: grp, flat, count: all ? done + ' of ' + all + ' done' : '', pct: all ? Math.round(done / all * 100) : 0, any: !!all, sig: JSON.stringify(grp.map((g2) => [g2.title, g2.items.map((i) => i.kind + i.text)])) };
  }
  async function paintProj(fresh) {
    const el = $('sm-proj'); let p = projTree.find((x) => x.id === projOpen); if (!el || !p) return;
    let d = projData.get(p.id);
    if (!d) { d = await fetchProjData(p); if (projOpen !== p.id) return; p = projTree.find((x) => x.id === projOpen) || p; }
    const sess = projSessions(p); el.dataset.n = sess.length;
    const base = (f) => f.replace(/[\\/]+$/, '').split(/[\\/]/).pop();
    const live = g('activePtyIds'), att = g('attentionSessions');
    const last = sess[0];
    const folders = '<span class="smp-w">Works in</span>'
      + '<button class="smp-chip" data-open="' + esc(p.root) + '" title="' + esc(p.root) + '">' + ICO.folder + '<b>' + esc(base(p.root)) + '</b></button>'
      + (p.folders || []).map((f) => '<span class="smp-chip" title="' + esc(f.path) + '"><button data-open="' + esc(f.path) + '">' + ICO.folder + '<b>' + esc(base(f.path)) + '</b></button><button class="x" data-detach="' + esc(f.path) + '" title="Remove from project">' + ICO.x + '</button></span>').join('')
      + '<button class="smp-chip add smp-addf">' + ICO.plusS + '<b>Add folder</b></button>';
    const state = (x) => att && att.has && att.has(x.sessionId) ? 'needs' : live && live.has && live.has(x.sessionId) ? 'working' : '';
    const pv = planView(d.plan);
    // a background repaint keeps whatever the user is typing in the notes box
    const prevTa = el.querySelector('.smp-note textarea'); const keepNote = !fresh && el.dataset.pid === p.id && prevTa && document.activeElement === prevTa ? prevTa.value : null;
    const scroll = el.dataset.pid === p.id ? el.scrollTop : 0;
    el.dataset.pid = p.id; el.dataset.sig = pageSig(p); delete el.dataset.dirty;
    el.innerHTML =
      '<div class="smp-in"><header class="smp-head"><div class="smp-title"><h1>' + esc(p.name) + (p.status === 'done' ? ' <i class="smp-done">Done</i>' : '') + '</h1><div class="smp-ws">' + folders + '</div></div>'
      + '<div class="smp-acts">' + (last ? '<button class="smp-cont" data-sid="' + esc(last.sessionId) + '">' + ICO.play + '<span>Continue</span></button>' : '')
      + '<button class="smp-new' + (last ? ' ghost' : '') + '">' + ICO.plusS + '<span>New chat</span></button><button class="smp-more" title="More">' + ICO.dots + '</button></div></header>'
      + '<div class="smp-note"><label>' + ICO.edit + '<span>Notes for Claude</span><em class="smp-saved"></em></label>'
      + '<textarea rows="2" spellcheck="true" placeholder="Optional. What should Claude know about this project? Every chat here reads it."></textarea></div>'
      + '<div class="smp-cols">'
      + '<section class="smp-col"><div class="smp-ch"><h2>Chats</h2><em>' + (sess.length || '') + '</em></div>'
      + (sess.length ? '<div class="smp-sess">' + sess.map((x) => { const st = state(x); return '<button class="smp-srow" data-sid="' + esc(x.sessionId) + '"><span class="sm-dia' + (st === 'working' ? ' working' : st === 'needs' ? ' needs' : '') + '"></span><span class="t">' + esc(x.name || x.summary || 'Chat') + '</span><small>' + (st === 'working' ? 'Working' : st === 'needs' ? 'Needs you' : esc(relTime(x.modified))) + '</small></button>'; }).join('') + '</div>'
        : '<div class="smp-blank"><b>No chats yet</b><p>Start one and Claude works in this project\'s folder.</p><button class="smp-btn smp-new2">' + ICO.plusS + '<span>Start the first chat</span></button></div>')
      + '</section>'
      + '<section class="smp-col smp-check"><div class="smp-ch"><h2>Checklist</h2><em class="smp-cnt">' + pv.count + '</em><button class="smp-act smp-plan-edit" title="Edit the plan">' + ICO.edit + '<span>Edit plan</span></button></div>'
      + '<div class="smp-bar"' + (pv.any ? '' : ' style="display:none"') + '><i style="width:' + pv.pct + '%"></i></div><div class="smp-list" data-sig="' + esc(pv.sig) + '">' + pv.list + '</div>'
      + '<input class="smp-todo-add" placeholder="Add something to do, then press Enter"></section>'
      + '</div></div>';
    const ta = el.querySelector('.smp-note textarea'); ta.dataset.block = d.block; ta.value = keepNote != null ? keepNote : d.note;
    if (d.failed) { ta.readOnly = true; ta.value = ''; ta.placeholder = 'Couldn’t read this project’s CLAUDE.md, so notes are read-only for now (nothing will be overwritten).'; }
    if (keepNote != null) { ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); }
    const grow = () => { ta.style.height = 'auto'; const h = ta.scrollHeight; ta.style.height = Math.min(260, Math.max(52, h)) + 'px'; ta.style.overflowY = h > 260 ? 'auto' : 'hidden'; };
    ta.addEventListener('input', grow); grow();
    el.scrollTop = fresh ? 0 : scroll;
    if (fresh) { const inn = el.firstChild; inn.classList.add('enter'); setTimeout(() => inn.classList.remove('enter'), 400); }
    if (planModel) { showPlanEd(el); return; }
    // refresh from disk without redrawing unless something changed
    fetchProjData(p).then((n) => {
      if (projOpen !== p.id || !$('sm-proj')) return;
      const t2 = $('sm-proj').querySelector('.smp-note textarea');
      if (t2 && !t2.readOnly && document.activeElement !== t2 && t2.value !== n.note) { t2.value = n.note; t2.dataset.block = n.block; grow(); }
      if (!planModel) paintPlan(p, n.plan);
    });
  }
  function showPlanEd(el) { drawPlanEd(); const card = el.querySelector('.smp-check'); card.querySelector('.smp-bar').style.display = 'none'; card.querySelector('.smp-todo-add').style.display = 'none'; card.querySelector('.smp-plan-edit').style.display = 'none'; }
  async function paintPlan(p, known) {
    const el = $('sm-proj'); if (!el || el.dataset.pid !== p.id) return;
    if (planModel) return;   // the editor is open; it is never redrawn under the user
    let r = known; if (r === undefined) { try { r = await window.api.getProjectPlan(p.id); if (r && r.error) r = null; } catch { r = null; } const d = projData.get(p.id); if (d) d.plan = r; }
    if (planModel || projOpen !== p.id || el.dataset.pid !== p.id || !el.isConnected) return;   // switched away or started editing meanwhile
    const box = el.querySelector('.smp-list'); if (!box) return;
    const eb = el.querySelector('.smp-plan-edit'); if (eb) eb.style.display = '';
    el.querySelector('.smp-todo-add').style.display = '';
    const pv = planView(r);
    el.querySelector('.smp-cnt').textContent = pv.count;
    const bar = el.querySelector('.smp-bar'); bar.style.display = pv.any ? '' : 'none'; bar.firstChild.style.width = pv.pct + '%';
    if (box.dataset.sig === pv.sig && box.querySelector('.smp-chk, .smp-blank')) {
      // same items: sync ticks and group counts in place, so nothing blinks
      // same items in the same order: refresh tick state AND line numbers (lines move when Claude edits above them)
      const boxes = [...box.querySelectorAll('.smp-chk input')];
      if (boxes.length === pv.flat.length) boxes.forEach((c, i) => { const it = pv.flat[i]; c.dataset.kind = it.kind; c.dataset.line = it.line; if (c.checked !== it.done) c.checked = it.done; });
      const grps = [...box.querySelectorAll('.smp-grp')];
      pv.groups.forEach((g2, i) => { const gEl = grps[i]; if (!gEl) return; const t = g2.items.filter((x) => x.done).length; gEl.classList.toggle('done', t === g2.items.length); const sm = gEl.querySelector('.smp-gt small'); if (sm) sm.textContent = t + '/' + g2.items.length; });
      return;
    }
    const prev = new Set([...box.querySelectorAll('.smp-chk span')].map((x) => x.textContent));
    box.dataset.sig = pv.sig; box.innerHTML = pv.list;
    if (prev.size) box.querySelectorAll('.smp-chk').forEach((c) => { if (!prev.has(c.querySelector('span').textContent)) c.classList.add('new'); });
  }
  /* Visual plan editor: phases and steps as fields; Relay writes the markdown. */
  let planModel = null;
  let planMeta = null;   // { pre, numbered } for the file being edited
  function parsePlanText(text) {
    const lines = String(text || '').replace(/\r\n/g, '\n').split('\n');
    const isHead = (l) => /^##\s+/.test(l), isItem = (l) => /^- \[[ xX]\]/.test(l);
    const first = lines.findIndex((l) => isHead(l) || isItem(l));
    const pre = (first < 0 ? lines : lines.slice(0, first)).join('\n').replace(/\s+$/, '');
    const phases = []; let cur = null, odd = false;
    for (const l of first < 0 ? [] : lines.slice(first)) {
      const h = l.match(/^##\s+(\[[ xX]\]\s*)?(.*)$/);
      if (h) { const raw = h[2].trim(), pm = raw.match(/^Phase\s*\d+\s*[:.\-–]\s*(.*)$/i); cur = { title: pm ? pm[1] : raw, numbered: !!pm, tick: h[1] ? h[1].trim() : '', items: [] }; phases.push(cur); continue; }
      const it = l.match(/^- \[([ xX])\]\s?(.*)$/);
      if (it) { if (!cur) { cur = { title: '', bare: true, items: [] }; phases.push(cur); } cur.items.push({ text: it[2], done: it[1] !== ' ' }); continue; }
      if (l.trim()) odd = true;   // notes, sub-items or other text inside the plan
    }
    return { pre, phases, odd, numbered: phases.some((x) => x.numbered) || !phases.some((x) => !x.bare) };
  }
  function planToText() {
    let n = 0;
    const parts = planModel.map((x) => {
      const items = x.items.filter((it) => it.text.trim()).map((it) => '- [' + (it.done ? 'x' : ' ') + '] ' + it.text.trim());
      const title = (x.title || '').trim();
      if (x.bare && !title) return items.join('\n');
      if (!title && !items.length) return '';
      n++;
      const num = x.numbered != null ? x.numbered : planMeta.numbered;
      return '## ' + (x.tick ? x.tick + ' ' : '') + (num ? 'Phase ' + n + ': ' : '') + (title || 'Steps') + (items.length ? '\n' + items.join('\n') : '');
    }).filter(Boolean);
    return (planMeta.pre ? planMeta.pre + '\n\n' : '') + parts.join('\n\n');
  }
  async function editPlan(p) {
    const el = $('sm-proj'); if (!el) return;
    const r = await window.api.rlPlanRead(p.id, 'plan').catch(() => null);
    if (projOpen !== p.id) return;
    if (!r || r.error || typeof r.text !== 'string') { toast('Couldn’t read the plan file, so it can’t be edited right now'); return; }
    const m = parsePlanText(r.text);
    const card = el.querySelector('.smp-check');
    if (m.odd) {   // notes or nested items the visual editor can't show: edit the file as text, nothing is dropped
      planModel = 'text'; planMeta = null;
      card.querySelector('.smp-bar').style.display = 'none'; card.querySelector('.smp-todo-add').style.display = 'none'; card.querySelector('.smp-plan-edit').style.display = 'none';
      card.querySelector('.smp-list').innerHTML = '<p class="smp-ped-note">This plan has notes in it, so it opens as text.</p><textarea class="smp-ped" spellcheck="false">' + esc(r.text) + '</textarea>'
        + '<div class="smp-ped-foot"><span>Ctrl+S saves · Esc cancels</span><button class="smp-btn ghost smp-ped-cancel">Cancel</button><button class="smp-btn smp-ped-save">Save plan</button></div>';
      const ta = card.querySelector('.smp-ped'); ta.focus(); return;
    }
    planMeta = { pre: m.pre, numbered: m.numbered };
    planModel = m.phases.length ? m.phases : [{ title: '', items: [] }];
    planModel.forEach((x) => { if (!x.items.length) x.items.push({ text: '', done: false }); });
    showPlanEd(el); const first = card.querySelector('.smp-pe input.pt'); if (first) first.focus();
  }
  function drawPlanEd(focus) {
    const el = $('sm-proj'); if (!el || !Array.isArray(planModel)) return;
    const box = el.querySelector('.smp-list');
    box.innerHTML = '<div class="smp-pe">' + planModel.map((x, i) =>
      '<div class="pe-ph" data-i="' + i + '"><div class="pe-ph-h"><span class="pe-n">' + (i + 1) + '</span><input class="pt" data-i="' + i + '" value="' + esc(x.title) + '" placeholder="Phase name, e.g. ' + (['Design', 'Build', 'Test', 'Ship'][i] || 'Next') + '"><button class="pe-x" data-delph="' + i + '" title="Delete this phase">' + ICO.x + '</button></div>'
      + x.items.map((it, j) => '<div class="pe-step"><input type="checkbox" class="pe-c" data-i="' + i + '" data-j="' + j + '"' + (it.done ? ' checked' : '') + '><input class="ps" data-i="' + i + '" data-j="' + j + '" value="' + esc(it.text) + '" placeholder="A step"><button class="pe-x" data-del="' + i + ',' + j + '" title="Delete step">' + ICO.x + '</button></div>').join('')
      + '<button class="pe-add" data-add="' + i + '">' + ICO.plusS + '<span>Add step</span></button></div>').join('')
      + '<button class="pe-addph">' + ICO.plusS + '<span>Add phase</span></button></div>'
      + '<div class="smp-ped-foot"><span>Enter adds the next step</span><button class="smp-btn ghost smp-ped-cancel">Cancel</button><button class="smp-btn smp-ped-save">Save plan</button></div>';
    if (focus) { const f = box.querySelector(focus); if (f) { f.focus(); const v = f.value.length; try { f.setSelectionRange(v, v); } catch {} } }
  }
  function planEdKeys(e) {
    const t = e.target; if (!Array.isArray(planModel) || !t.closest || !t.closest('.smp-pe')) return false;
    const i = +t.dataset.i, j = +t.dataset.j;
    if (e.key === 'Enter') {
      e.preventDefault();
      if (t.classList.contains('pt')) { if (!planModel[i].items.length || planModel[i].items[0].text.trim()) planModel[i].items.unshift({ text: '', done: false }); drawPlanEd('.ps[data-i="' + i + '"][data-j="0"]'); }
      else if (t.classList.contains('ps')) { planModel[i].items.splice(j + 1, 0, { text: '', done: false }); drawPlanEd('.ps[data-i="' + i + '"][data-j="' + (j + 1) + '"]'); }
      return true;
    }
    if (e.key === 'Backspace' && t.classList.contains('ps') && !t.value) {
      e.preventDefault();
      if (planModel[i].items.length > 1) { planModel[i].items.splice(j, 1); drawPlanEd(j > 0 ? '.ps[data-i="' + i + '"][data-j="' + (j - 1) + '"]' : '.pt[data-i="' + i + '"]'); }
      else drawPlanEd('.pt[data-i="' + i + '"]');
      return true;
    }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const all = [...document.querySelectorAll('#sm-proj .smp-pe input.pt, #sm-proj .smp-pe input.ps')]; const k = all.indexOf(t);
      const n = all[k + (e.key === 'ArrowDown' ? 1 : -1)]; if (n) { e.preventDefault(); n.focus(); }
      return true;
    }
    return false;
  }
  function planEdClick(e) {
    if (!Array.isArray(planModel)) return false;
    const t = e.target.closest('[data-add], [data-del], [data-delph], .pe-addph'); if (!t) return false;
    if (t.dataset.add != null) { const i = +t.dataset.add; planModel[i].items.push({ text: '', done: false }); drawPlanEd('.ps[data-i="' + i + '"][data-j="' + (planModel[i].items.length - 1) + '"]'); }
    else if (t.dataset.del != null) { const [i, j] = t.dataset.del.split(',').map(Number); planModel[i].items.splice(j, 1); if (!planModel[i].items.length) planModel[i].items.push({ text: '', done: false }); drawPlanEd(); }
    else if (t.dataset.delph != null) { planModel.splice(+t.dataset.delph, 1); if (!planModel.length) planModel.push({ title: '', items: [{ text: '', done: false }] }); drawPlanEd(); }
    else { planModel.push({ title: '', items: [{ text: '', done: false }] }); drawPlanEd('.pt[data-i="' + (planModel.length - 1) + '"]'); }
    return true;
  }
  function planEdInput(e) {
    const t = e.target; if (!Array.isArray(planModel) || !t.closest || !t.closest('.smp-pe')) return;
    const i = +t.dataset.i, j = +t.dataset.j;
    if (t.classList.contains('pt')) planModel[i].title = t.value;
    else if (t.classList.contains('ps')) planModel[i].items[j].text = t.value;
    else if (t.classList.contains('pe-c')) planModel[i].items[j].done = t.checked;
  }
  async function savePlan(p) {
    if (!planModel) return;
    const el = $('sm-proj'); if (!el || el.dataset.pid !== p.id) return;
    const md = planModel === 'text' ? (el.querySelector('.smp-ped') || {}).value : planToText();
    if (typeof md !== 'string') return;
    const r = await window.api.rlPlanWrite(p.id, 'plan', md).catch(() => null);
    if (!r || r.error) { toast('Could not save the plan'); return; }
    planModel = null; planMeta = null;
    if (projOpen === p.id) paintPlan(p);
  }
  async function askPlan(p) {
    await newInProject(p);
    const fill = (n) => { const ta = document.querySelector('#cl-composer textarea'); if (ta && ta.offsetParent) { ta.value = 'Make a plan for this project: '; ta.dispatchEvent(new Event('input', { bubbles: true })); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); } else if (n > 0) setTimeout(() => fill(n - 1), 400); };
    setTimeout(() => fill(20), 600);
  }
  function wireProj(el) {
    let saveT = null;
    el.addEventListener('click', async (e) => {
      const p = projTree.find((x) => x.id === projOpen); if (!p) return;
      const sr = e.target.closest('.smp-srow, .smp-cont'); if (sr) { const id = sr.dataset.sid; closeProj(); openId(id); return; }
      if (e.target.closest('.smp-new, .smp-new2')) { newInProject(p); return; }
      if (e.target.closest('.smp-plan-edit, .smp-plan-write')) { editPlan(p); return; }
      if (e.target.closest('.smp-plan-ask')) { askPlan(p); return; }
      if (e.target.closest('.smp-ped-cancel')) { planModel = null; planMeta = null; paintPlan(p); return; }
      if (planEdClick(e)) return;
      if (e.target.closest('.smp-ped-save')) { savePlan(p); return; }
      if (e.target.closest('.smp-more')) { projMenu(e.target.closest('.smp-more'), p); return; }
      const op = e.target.closest('[data-open]'); if (op) { window.api.openPath(op.dataset.open); return; }
      const dt = e.target.closest('[data-detach]'); if (dt) { const r = await window.api.detachProjectFolder(p.id, dt.dataset.detach, {}).catch(() => null); if (!r || r.error) toast((r && r.error) || 'Could not remove'); loadProj(); return; }
      if (e.target.closest('.smp-addf')) { const f = await window.api.browseFolder(); if (!f) return; const r = await window.api.attachProjectFolder(p.id, { path: f, mode: 'in-place' }).catch((er) => ({ error: er.message })); if (!r || r.error) toast((r && r.error) || 'Could not add'); loadProj(); }
    });
    el.addEventListener('focusout', () => setTimeout(() => { if (el.dataset.dirty && !busyOnPage(el)) paintProj(false); }, 0));
    el.addEventListener('change', async (e) => {
      if (e.target.classList && e.target.classList.contains('pe-c')) { planEdInput(e); return; }
      const c = e.target.closest('.smp-chk input'); if (!c) return;
      const p = projTree.find((x) => x.id === projOpen); if (!p || el.dataset.pid !== p.id) return;
      const r = await window.api.setPlanItem(p.id, c.dataset.kind, +c.dataset.line, c.checked).catch(() => null);
      if (!r || r.error) { c.checked = !c.checked; toast('Could not update that item'); }
      paintPlan(p);
    });
    el.addEventListener('keydown', async (e) => {
      if (planModel && e.target.closest && e.target.closest('.smp-pe')) {
        const p = projTree.find((x) => x.id === projOpen); if (!p) return;
        if (e.key === 's' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); savePlan(p); return; }
        if (e.key === 'Escape') { e.preventDefault(); planModel = null; planMeta = null; paintPlan(p); return; }
        planEdKeys(e); return;
      }
      if (e.target.classList.contains('smp-ped')) {
        const p = projTree.find((x) => x.id === projOpen); if (!p) return;
        if (e.key === 's' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); savePlan(p); }
        else if (e.key === 'Escape') { e.preventDefault(); planModel = null; planMeta = null; paintPlan(p); }
        return;
      }
      if (e.key !== 'Enter' || !e.target.classList.contains('smp-todo-add')) return;
      const v = e.target.value.trim(); const p = projTree.find((x) => x.id === projOpen); if (!v || !p) return;
      e.target.value = ''; await window.api.appendPlanItem(p.id, 'todos', v).catch(() => {}); paintPlan(p);
    });
    el.addEventListener('input', (e) => {
      if (e.target.closest && e.target.closest('.smp-pe')) { planEdInput(e); return; }
      if (!e.target.matches || !e.target.matches('.smp-note textarea')) return;   // only the notes box saves the brief
      const ta = e.target, p = projTree.find((x) => x.id === projOpen); if (!p || ta.readOnly) return;
      const em = el.querySelector('.smp-saved'); em.textContent = 'Editing…';
      clearTimeout(saveT); saveT = setTimeout(async () => {
        const body = ta.value.replace(/\s+$/, '');
        const r = await window.api.saveProjectBrief(p.id, (ta.dataset.block || '') + (body ? '\n' + body + '\n' : '')).catch(() => null);
        const cd = projData.get(p.id); if (cd && r && !r.error) cd.note = ta.value;
        if (em.isConnected) em.textContent = r && !r.error ? 'Saved' : 'Could not save';
      }, 700);
    });
  }
  /* Relay's own New project card: one column, name as the headline, folders as chips. */
  function smNewProject(opts) {
    opts = opts || {};
    const old = $('sm-np');
    if (old && old.classList.contains('out')) old.remove();   // still fading out: replace it
    else if (old) { old.querySelector('.sm-np-name').focus(); return; }
    const folders = [];
    const ov = document.createElement('div'); ov.id = 'sm-np';
    ov.innerHTML = '<div class="sm-np-card" role="dialog" aria-label="New project">'
      + '<div class="sm-np-top"><span class="sm-np-kick"><i></i>New project</span><kbd>Esc</kbd></div>'
      + '<input class="sm-np-name" placeholder="Name it" spellcheck="false" autocomplete="off" maxlength="80">'
      + '<div class="sm-np-path"></div>'
      + '<div class="sm-np-sec"><span>Works in</span><em>optional</em></div>'
      + '<div class="sm-np-chips"></div>'
      + '<div class="sm-np-err"></div>'
      + '<div class="sm-np-foot"><p>Claude gets a brief, a plan and todos in the project folder, and can read every folder above.</p><button class="sm-np-go" disabled><span>Create</span><kbd>Enter</kbd></button></div>'
      + '</div>';
    document.body.appendChild(ov);
    const card = ov.querySelector('.sm-np-card'), name = ov.querySelector('.sm-np-name'), go = ov.querySelector('.sm-np-go'), err = ov.querySelector('.sm-np-err');
    const slug = () => (typeof window.slugifyClient === 'function' ? window.slugifyClient(name.value) : name.value.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '') || 'project');
    const paint = () => {
      ov.querySelector('.sm-np-path').innerHTML = ICO.folder + '<span>~/Relay/<b>' + esc(name.value.trim() ? slug() : 'project-name') + '</b></span>';
      go.disabled = !name.value.trim();
      const base = (p) => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop();
      ov.querySelector('.sm-np-chips').innerHTML = folders.map((f, i) => '<span class="sm-np-chip" title="' + esc(f) + '">' + ICO.folder + '<b>' + esc(base(f)) + '</b><button data-i="' + i + '" aria-label="Remove">' + ICO.x + '</button></span>').join('')
        + '<button class="sm-np-add">' + ICO.plusS + '<span>Add folder</span></button>';
    };
    const close = () => { if (ov.classList.contains('out')) return; ov.classList.add('out'); document.removeEventListener('keydown', onKey, true); setTimeout(() => ov.remove(), 140); };
    const create = async () => {
      const n = name.value.trim(); if (!n || go.classList.contains('busy')) return;
      if (projTree.some((p) => p.name.trim().toLowerCase() === n.toLowerCase())) { err.textContent = 'You already have a project called “' + n + '”. Pick another name.'; name.focus(); name.select(); return; }
      go.classList.add('busy'); go.querySelector('span').textContent = 'Creating'; err.textContent = '';
      let r; try { r = await window.api.createProject({ name: n, folders: folders.map((p) => ({ path: p, mode: 'in-place', branch: '', copyEnv: [] })), sharedBranch: true, branchName: '' }); } catch (e) { r = { error: e.message }; }
      if (!r || r.error) { go.classList.remove('busy'); go.querySelector('span').textContent = 'Create'; err.textContent = (r && r.error) || 'Could not create the project.'; return; }
      close();
      try { if (typeof window.loadProjects === 'function') await window.loadProjects(); } catch {}
      setSideMode('projects');
      await loadProj(); const id = r.project && r.project.id; if (id) openProj(id);
    };
    const onKey = (e) => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(); }
      else if (e.key === 'Enter' && !e.shiftKey && (e.target === name || document.activeElement === name)) { e.preventDefault(); create(); }
    };
    document.addEventListener('keydown', onKey, true);
    ov.addEventListener('mousedown', (e) => { if (e.target === ov) close(); });
    name.addEventListener('input', paint);
    go.addEventListener('click', create);
    ov.querySelector('.sm-np-chips').addEventListener('click', async (e) => {
      const rm = e.target.closest('button[data-i]'); if (rm) { folders.splice(+rm.dataset.i, 1); paint(); return; }
      if (e.target.closest('.sm-np-add')) { const f = await window.api.browseFolder(); if (f && !folders.includes(f)) folders.push(f); paint(); name.focus(); }
    });
    if (opts.name) name.value = opts.name;
    (opts.folders || []).forEach((f) => { const p = typeof f === 'string' ? f : f && f.path; if (p && !folders.includes(p)) folders.push(p); });
    paint();
    requestAnimationFrame(() => { ov.classList.add('in'); name.focus(); });
  }
  window.showNewProjectDialog = (o) => smNewProject(o || {});
  /* Update a container in place: only changed rows and text are touched, so hover states,
     running transitions and scroll position survive the half-second refresh. */
  function patch(box, html) {
    const md = window.morphdom;
    if (!md) { box.innerHTML = html; return; }
    const next = box.cloneNode(false); next.innerHTML = html;
    md(box, next, { childrenOnly: true, onBeforeElUpdated: (a, b) => !a.isEqualNode(b), getNodeKey: (n) => (n.nodeType === 1 && (n.dataset.pid || n.dataset.key)) || n.id || undefined });
  }
  let sessionDrag = false;
  const sideOrder = new Map();   // sessionId -> the time used for its place in the sidebar
  function renderList(force) {
    if (sessionDrag) return;   // redrawing mid-drag would pull the row out from under the pointer
    const list = $('sm-list'); if (!list || renaming) return;
    const active = g('activeSessionId');
    const rows = allSessions();
    const q = query.trim().toLowerCase();
    const match = (x) => !q || (titleOf(x.s) + ' ' + (x.s.summary || '') + ' ' + lastSeg(x.p.projectPath)).toLowerCase().includes(q);
    const sig = JSON.stringify([q, active, prefs.closed, prefs.expanded, prefs.moved, rows.map((x) => [x.s.sessionId, titleOf(x.s), x.s.modified, x.s.starred, stateOf(x.s.sessionId)]), Math.floor(Date.now() / 60000)]);
    if (!force && sig === listSig) return;
    listSig = sig;
    // Order is fixed when a session is first seen (newest first at start-up, new sessions on top);
    // activity afterwards doesn't move rows or folders around.
    const frozenAt = (s) => { let t = sideOrder.get(s.sessionId); if (t === undefined) { t = Date.parse(s.modified || s.created) || 0; sideOrder.set(s.sessionId, t); } return t; };
    const byTime = (a, b) => frozenAt(b.s) - frozenAt(a.s);
    const shown = rows.filter(match).sort(byTime);
    const used = new Set();
    let html = '';
    const rowHtml = (x, why) => {
      const id = x.s.sessionId, st = stateOf(id), t = titleOf(x.s);
      // highlight on the raw text, then escape each piece (searching "amp" or "lt" must not break &amp; / &lt;)
      const tt = q ? String(t).split(new RegExp('(' + q.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + ')', 'ig')).map((x, i) => i % 2 ? '<mark>' + esc(x) + '</mark>' : esc(x)).join('') : esc(t);
      const moved = prefs.moved[id] && prefs.moved[id] !== (x.p.projectPath || x.s.projectPath);
      return '<div class="sm-row' + (id === active ? ' active' : '') + '" draggable="true" data-id="' + esc(id) + '" title="' + esc(t + (moved ? '\nRuns in ' + (x.p.projectPath || x.s.projectPath) : '')) + '">' + rowMark(x.s.runtime, st) + '<span class="txt"><span class="t">' + (x.s.runtime && x.s.runtime !== 'claude' && !agentIcons() ? '<em class="sm-agent">' + esc(agentLabel(x.s.runtime)) + '</em>' : '') + tt + '</span>' + (why ? '<span class="why">' + esc(why) + '</span>' : '') + '</span>'
        + '<span class="when">' + esc(ago(x.s.modified || x.s.created)) + '</span>'
        + '<span class="acts"><button data-act="pin" class="' + (x.s.starred ? 'on' : '') + '" title="' + (x.s.starred ? 'Unpin' : 'Pin') + '">' + (x.s.starred ? ICO.pinOn : ICO.pin) + '</button><button data-act="archive" title="Archive">' + ICO.archive + '</button></span></div>';
    };
    const section = (key, name, items, opts = {}) => {
      if (!items.length && !opts.keep) return '';
      const closed = !q && prefs.closed[key];
      const limit = q || prefs.expanded[key] || opts.all ? Infinity : 5;
      const vis = items.slice(0, limit);
      return '<div class="sm-sec' + (closed ? ' closed' : '') + (opts.cls ? ' ' + opts.cls : '') + '" data-key="' + esc(key) + '"><div class="sm-sec-h" title="' + esc(opts.full || name) + '">' + ICO.chev + '<span class="nm">' + esc(name) + '</span>'
        + (opts.path ? '<button class="add" data-new="' + esc(opts.path) + '" title="New session here">' + ICO.plusS + '</button><button class="add fmenu" data-fmenu="' + esc(opts.path) + '" title="More">' + ICO.dots + '</button>' : '')
        + '<span class="n' + (opts.hot ? ' hot' : '') + '">' + items.length + '</span></div>'
        + '<div class="sm-rows">' + vis.map((x) => rowHtml(x, opts.why ? opts.why(x) : '')).join('') + '</div>'
        + (items.length > vis.length ? '<span class="sm-more" data-more="' + esc(key) + '">' + (items.length - vis.length) + ' more</span>' : '')
        + (prefs.expanded[key] && items.length > 5 && !q ? '<span class="sm-more" data-less="' + esc(key) + '">Show less</span>' : '') + '</div>';
    };
    const needs = shown.filter((x) => stateOf(x.s.sessionId) === 'needs');
    needs.forEach((x) => used.add(x.s.sessionId));
    html += section('_needs', 'Needs you', needs, { cls: 'needs', hot: true, all: true, why: () => 'Waiting for your answer' });
    const pinned = shown.filter((x) => x.s.starred && !used.has(x.s.sessionId));
    pinned.forEach((x) => used.add(x.s.sessionId));
    html += section('_pinned', 'Pinned', pinned, { all: true });
    const groups = new Map();
    const known = new Set(rows.map((x) => x.p.projectPath || x.s.projectPath));
    for (const x of shown) {
      if (used.has(x.s.sessionId)) continue;
      const home = x.p.projectPath || x.s.projectPath || '?';
      const k = prefs.moved[x.s.sessionId] && known.has(prefs.moved[x.s.sessionId]) ? prefs.moved[x.s.sessionId] : home;
      if (!groups.has(k)) groups.set(k, []);
      groups.get(k).push(x);
    }
    if (!q) for (const x of rows) { const home = x.p.projectPath || x.s.projectPath; if (prefs.moved[x.s.sessionId] && prefs.moved[x.s.sessionId] !== home && !groups.has(home)) groups.set(home, []); }
    for (const [path, items] of groups) html += section(path, lastSeg(path), items, { full: path, path, keep: true });
    patch(list, html || '<div class="sm-nothing">' + (q ? 'No session matches "' + esc(query) + '".' : 'No sessions yet. Press New to start one.') + '</div>');
  }

  async function act(id, what) {
    const x = findSession(id); if (!x) return;
    try {
      if (what === 'pin') { await window.api.toggleStar(id); x.s.starred = x.s.starred ? 0 : 1; }
      if (what === 'archive') { await window.api.archiveSession(id, 1); x.s.archived = 1; toast('Archived'); }
    } catch (e) { console.warn('[sm] ' + what, e); }
    renderList(true);
    const lp = g('loadProjects'); if (lp) lp().catch(() => {});
  }
  function openId(id) {
    const x = findSession(id);
    if (!x) { const e = (g('openSessions') || new Map()).get(id); const os = g('openSession'); if (e && e.session && os) os({ ...e.session, sessionId: id }); return; }
    const os = g('openSession'); if (os) os(x.s);
  }
  // which agent a new chat uses: asked only when more than one is installed and switched on
  let lastPt = null, agentsCache = null;
  document.addEventListener('pointerdown', (e) => { lastPt = { x: e.clientX, y: e.clientY }; }, true);
  // Session row icons: the status diamond (default), or each agent's own mark. Either way the
  // mark shows status: blinking accent while working, solid when it needs you.
  const AGENT_SVG = {
    claude: '<path d="M12 3v5.2M12 15.8V21M3 12h5.2M15.8 12H21M5.6 5.6l3.7 3.7M14.7 14.7l3.7 3.7M18.4 5.6l-3.7 3.7M9.3 14.7l-3.7 3.7" stroke-width="2.4" stroke-linecap="round"/>',
    codex: '<path d="M12 2.8 20 7.4v9.2L12 21.2 4 16.6V7.4z" stroke-width="2" stroke-linejoin="round"/><path d="M8.8 10.2 11 12l-2.2 1.8M12.8 14h2.6" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>',
    gemini: '<path d="M12 2.5c.7 5 4.5 8.8 9.5 9.5-5 .7-8.8 4.5-9.5 9.5-.7-5-4.5-8.8-9.5-9.5 5-.7 8.8-4.5 9.5-9.5z" fill="currentColor" stroke="none"/>',
    opencode: '<path d="M8.5 4H5v16h3.5M15.5 4H19v16h-3.5" stroke-width="2.2" stroke-linecap="square"/>',
    cursor: '<path d="M5 3.5 19 11l-6.2 1.6L10 19z" fill="currentColor" stroke-width="1.6" stroke-linejoin="round"/>',
    copilot: '<circle cx="8" cy="12" r="3.6" stroke-width="2"/><circle cx="16" cy="12" r="3.6" stroke-width="2"/><path d="M11.6 12h.8M4.4 12H3M21 12h-1.4" stroke-width="2" stroke-linecap="round"/>',
    amp: '<path d="M13.5 2.5 5 13.5h6l-1 8 9-11.5h-6z" fill="currentColor" stroke="none"/>',
    antigravity: '<path d="M4 19.5 12 4l8 15.5" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/><path d="M8.6 14.2h6.8" stroke-width="2.2" stroke-linecap="round"/>',
    kiro: '<path d="M6 20.5V10a6 6 0 0 1 12 0v10.5l-2.4-1.8-2.4 1.8-1.2-.9-1.2.9-2.4-1.8z" stroke-width="2" stroke-linejoin="round"/><path d="M10 10.5h.01M14 10.5h.01" stroke-width="2.6" stroke-linecap="round"/>',
  };
  const agentIcons = () => { try { return JSON.parse(localStorage.smUi || '{}').icons === 'agent'; } catch { return false; } };
  function rowMark(rt, st) {
    if (!agentIcons()) return '<span class="sm-dia ' + st + '"></span>';
    const svg = AGENT_SVG[rt || 'claude'];
    if (!svg) return '<span class="sm-dia ' + st + '"></span>';
    return '<span class="sm-ag ' + st + '" title="' + esc(agentLabel(rt || 'claude')) + '"><svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" aria-hidden="true">' + svg + '</svg></span>';
  }
  const AGENT_NAMES = { claude: 'Claude', codex: 'Codex', gemini: 'Gemini', opencode: 'OpenCode', cursor: 'Cursor', copilot: 'Copilot', amp: 'Amp', kiro: 'Kiro', antigravity: 'Antigravity' };
  function agentLabel(id) { return (agentsCache && (agentsCache.find((h) => h.id === id) || {}).label) || AGENT_NAMES[id] || id; }
  async function agentsOn() {
    try { agentsCache = await window.api.getHarnesses(); } catch { agentsCache = agentsCache || []; }
    return (agentsCache || []).filter((h) => h.enabled && h.available !== false);
  }
  agentsOn();
  window.smAgentLabel = agentLabel;
  async function pickAgent(go) {
    const list = await agentsOn();
    if (list.length <= 1) { go((list[0] && list[0].id) || 'claude'); return; }
    const items = [{ head: 'New chat with' }].concat(list.map((h) => ({ icon: 'plusS', label: h.label, run: () => go(h.id) })));
    if (lastMenu && Date.now() - lastMenu.at < 2000 && lastMenu.anchor.isConnected) { menu(lastMenu.anchor, items, lastMenu.below); return; }
    const a = document.createElement('div');
    const pt = lastPt || { x: innerWidth / 2, y: innerHeight / 3 };
    a.style.cssText = 'position:fixed;width:1px;height:1px;pointer-events:none;left:' + pt.x + 'px;top:' + pt.y + 'px';
    document.body.appendChild(a);
    menu(a, items, true);
    setTimeout(() => a.remove(), 0);
  }
  async function newIn(projectPath, runtime) {
    if (!runtime) { pickAgent((rt) => newIn(projectPath, rt)); return; }
    const proj = (g('cachedProjects') || []).find((p) => p.projectPath === projectPath) || { projectPath, sessions: [] };
    // Same defaults as every other launch: Settings' model, effort and permissions.
    let opts = {}; try { if (typeof window.resolveDefaultSessionOptions === 'function') opts = await window.resolveDefaultSessionOptions(proj) || {}; } catch {}
    opts = { ...opts, runtime };
    const fn = g('launchNewSession'); if (!fn) { toast('Could not start a session'); return; }
    fn(proj, opts);
  }
  async function newElsewhere() {
    try {
      const dir = await window.api.browseFolder(); if (!dir) return;
      const p = typeof dir === 'string' ? dir : dir.path || dir.projectPath; if (!p) return;
      try { await window.api.addProject(p); } catch {}
      newIn(p);
    } catch (e) { console.warn('[sm] browse', e); }
  }

  // ------------------------------------------------------------------ header + empty state

  // ---- drop files anywhere: one overlay catches the drag, so nothing underneath is hit-tested
  function setupFileDrop() {
    const ov = document.createElement('div');
    ov.id = 'sm-drop';
    ov.innerHTML = '<div class="sm-drop-card"><div class="sm-drop-ico"></div><b></b><span></span></div>';
    document.body.appendChild(ov);
    let watchdog = 0;
    const hasFiles = (e) => !!(e.dataTransfer && [...(e.dataTransfer.types || [])].includes('Files'));
    const bar = document.createElement('div'); bar.id = 'sm-hold'; bar.innerHTML = '<i></i>'; document.body.appendChild(bar);
    let holdId = null, holdTimer = 0, switched = null;
    const cancelHold = () => { clearTimeout(holdTimer); holdId = null; bar.classList.remove('on', 'run'); };
    const startHold = (row) => {
      const id = row.dataset.id;
      if (id === holdId || id === switched) return;
      cancelHold();
      if (id === g('activeSessionId')) return;
      holdId = id;
      const ms = stateOf(id) === 'idle' ? 2000 : 1000;
      const r = row.getBoundingClientRect();
      bar.style.cssText = 'left:' + r.left + 'px;top:' + r.top + 'px;width:' + r.width + 'px;height:' + r.height + 'px;--hold:' + ms + 'ms';
      bar.classList.add('on'); void bar.offsetWidth; bar.classList.add('run');
      holdTimer = setTimeout(() => { holdId = null; switched = id; bar.classList.remove('on', 'run'); openId(id); setTimeout(() => { if (ov.classList.contains('on')) show(); }, 400); }, ms);
    };
    const place = () => {
      const side = $('sm-side'), tb = $('cl-titlebar');
      ov.style.left = (side ? Math.round(side.getBoundingClientRect().right) : 0) + 'px';
      ov.style.top = (tb ? Math.round(tb.getBoundingClientRect().bottom) : 0) + 'px';
    };
    const hide = () => { clearTimeout(watchdog); cancelHold(); switched = null; ov.classList.remove('on'); };
    // Split view: the terminal is on the left, the chat on the right; a drop goes to the side it lands on.
    const toTerm = (x) => {
      if (document.body.classList.contains('sm-term')) return true;
      if (!document.body.classList.contains('rl-split') || x == null) return false;
      const chat = document.getElementById('cl-chat');
      return !!chat && x < chat.getBoundingClientRect().left;
    };
    let lastX = null;
    const show = () => {
      const id = g('activeSessionId'); const os = g('openSessions');
      const open = !!(id && os && os.get && os.get(id));
      const term = toTerm(lastX); ov.dataset.term = term ? '1' : '0';
      ov.dataset.ok = open ? '1' : '0';
      ov.querySelector('b').textContent = open ? 'Let go to add' : 'Open a session first';
      ov.querySelector('span').textContent = open ? (term ? 'The file paths are typed into the terminal.' : 'Files are attached to your message.') : 'Pick a session on the left, then drop your files.';
      place(); ov.classList.add('on');
    };
    const keepAlive = () => { clearTimeout(watchdog); watchdog = setTimeout(hide, 450); };
    window.addEventListener('dragenter', (e) => { if (!hasFiles(e)) return; e.preventDefault(); lastX = e.clientX; if (!ov.classList.contains('on')) show(); keepAlive(); }, true);
    ov.addEventListener('dragover', (e) => { e.preventDefault(); e.dataTransfer.dropEffect = ov.dataset.ok === '1' ? 'copy' : 'none'; keepAlive(); lastX = e.clientX; if ((toTerm(lastX) ? '1' : '0') !== ov.dataset.term) show(); });
    ov.addEventListener('dragleave', (e) => { if (!e.relatedTarget) hide(); });
    ov.addEventListener('drop', (e) => {
      e.preventDefault(); hide();
      if (ov.dataset.ok !== '1') return;
      const files = e.dataTransfer.files; if (!files || !files.length) return;
      if (toTerm(e.clientX)) {
        const esc = typeof window.shellEscape === 'function' ? window.shellEscape : (p) => (/[\s"'&()]/.test(p) ? '"' + p + '"' : p);
        const raw = [...files].map((f) => { try { return window.api.getPathForFile(f); } catch { return ''; } }).filter(Boolean);
        if (raw.length && !(window.rlTermImages && window.rlTermImages.drop(g('activeSessionId'), raw))) window.api.sendInput(g('activeSessionId'), raw.map(esc).join(' ') + ' ');
      } else if (typeof window.clAddFiles === 'function') {
        window.clAddFiles(files);
        const t = document.querySelector('#cl-composer textarea'); if (t) t.focus();
      }
    });
    window.addEventListener('drop', (e) => { if (hasFiles(e)) { e.preventDefault(); hide(); } });
    window.addEventListener('dragover', (e) => {
      if (!hasFiles(e)) return;
      e.preventDefault(); keepAlive();
      if (!ov.classList.contains('on')) show();
      const list = $('sm-list');
      const row = list && list.contains(e.target) ? e.target.closest('.sm-row') : null;
      if (row) startHold(row); else { if (holdId) cancelHold(); switched = null; }
      if (!ov.contains(e.target)) e.dataTransfer.dropEffect = 'none';
    }, true);
  }

  // ---- Kit: skills, plugins and artifacts for the open session; click to add to the message
  let kitSkills = null, kitPlugins = null, kitEl = null, kitSel = 0, kitItems = [], kitSlash = false, kitCat = '', kitMcps = null, kitMcpFor = '', kitCmds = null;
  async function kitData() {
    if (!kitSkills) kitSkills = await window.api.rlSkills().catch(() => []);
    if (!kitPlugins) { const r = plugCache || await window.api.rlPlugins().catch(() => null); if (r && !r.error) { plugCache = plugCache || r; kitPlugins = (r.installed || []).filter((x) => x.enabled && !x.id.endsWith('@builtin')); } else kitPlugins = []; }
  }
  const skillCmd = (x) => x.plugin ? x.plugin + ':' + x.name : x.name;
  const baseName = (p) => String(p).split(/[\\/]/).pop();
  function kitClose() { if (kitEl) { kitEl.remove(); kitEl = null; } document.removeEventListener('mousedown', kitOut, true); }
  function kitOut(e) { if (kitEl && !kitEl.contains(e.target) && !e.target.closest('.cl-plus')) kitClose(); }
  async function kitOpen(query, fromSlash, cat) {
    kitCat = cat || '';
    await kitData();
    const sid = g('activeSessionId'), sx = sid ? findSession(sid) : null, dir = sx ? (sx.s.projectPath || sx.p.projectPath) : '';
    if (kitMcpFor !== dir || !kitMcps || !kitCmds) { [kitMcps, kitCmds] = await Promise.all([window.api.rlMcps(dir).catch(() => []), window.api.rlCmds(dir).catch(() => [])]); kitMcpFor = dir; }
    const id = g('activeSessionId'); if (!id) { toast('Open a session first'); return; }
    // the lookups above can take a moment the first time: if the message changed meanwhile, don't pop up late
    if (fromSlash) { const box = document.querySelector('#cl-composer textarea'); if (!box || document.activeElement !== box || !/^\/\S*$/.test(box.value)) return; }
    kitSlash = !!fromSlash;
    if (!kitEl) {
      kitEl = document.createElement('div'); kitEl.id = 'sm-kit'; kitEl.className = 'sm-layer';
      kitEl.innerHTML = (fromSlash ? '' : '<div class="kit-search"><div class="sm-find">' + ICO.find + '<input id="sm-kit-q" placeholder="Search" autocomplete="off" spellcheck="false"></div></div>') + '<div class="kit-list" role="listbox"></div>';
      document.body.appendChild(kitEl);
      setTimeout(() => document.addEventListener('mousedown', kitOut, true), 0);
      const q = kitEl.querySelector('#sm-kit-q');
      if (q) { q.addEventListener('input', () => kitDraw(q.value)); q.addEventListener('keydown', kitKey); setTimeout(() => q.focus(), 0); }
      kitEl.addEventListener('mousemove', (e) => { const it = e.target.closest('[data-i]'); if (it && +it.dataset.i !== kitSel) { kitSel = +it.dataset.i; kitMark(); } });
      kitEl.addEventListener('click', (e) => { const v = e.target.closest('[data-view]'); if (v) { e.stopPropagation(); const f = kitItems[+v.dataset.view].file; kitClose(); openSkillView(f); return; } const it = e.target.closest('[data-i]'); if (it) kitPick(kitItems[+it.dataset.i]); });
    }
    const boxEl = document.querySelector('#cl-composer .cl-composer-box'); const r = boxEl.getBoundingClientRect();
    kitEl.style.left = Math.round(r.left) + 'px'; kitEl.style.width = Math.round(Math.min(r.width, 640)) + 'px';
    kitEl.style.bottom = Math.round(document.documentElement.clientHeight - r.top + 8) + 'px';
    kitEl.style.maxHeight = Math.max(160, Math.min(460, r.top - 60)) + 'px';
    const q2 = kitEl.querySelector('#sm-kit-q'); if (q2) q2.placeholder = { skills: 'Search skills', plugins: 'Search plugins', mcps: 'Search MCP servers', agents: 'Search agents', artifacts: 'Search files and artifacts' }[kitCat] || 'Search skills, plugins, MCPs and files';
    kitDraw(query || '');
  }
  function kitDraw(query) {
    const id = g('activeSessionId'); const used = (window.clChatUsage && window.clChatUsage(id)) || null;
    const t = String(query || '').trim().toLowerCase();
    const hit = (...xs) => !t || xs.some((x) => String(x || '').toLowerCase().includes(t));
    const usedSkills = used ? [...used.skills.keys()].reverse() : [];
    const groups = [];
    // In this session
    const inS = [];
    const skOf = (k) => (kitSkills || []).find((x) => skillCmd(x) === k || x.name === k);
    const usedPlug = new Map(); // plugin -> how many of its skills this session used
    for (const k of usedSkills) { const sk = skOf(k), pg = (sk && sk.plugin) || (k.includes(':') ? k.split(':')[0] : ''); if (pg) usedPlug.set(pg, (usedPlug.get(pg) || 0) + 1);
      if (hit(k)) inS.push({ kind: 'skill', label: '/' + k, sub: (pg ? 'From ' + pg + ' · ' : '') + 'used ' + used.skills.get(k).count + '× here', icon: 'kit', cmd: k, used: true, file: sk && sk.file }); }
    for (const [pg, n] of usedPlug) { const pl = (kitPlugins || []).find((x) => x.id.split('@')[0] === pg); if (hit(pg, pl && pl.displayName)) inS.push({ kind: 'plugin', label: (pl && pl.displayName) || pg, sub: n + ' of its skills used here', icon: 'plug', plugin: pg, used: true }); }
    if (used) for (const [k, v] of [...used.tools].reverse()) if (hit(k)) inS.push({ kind: 'tool', label: k, sub: 'MCP · used ' + v.count + '× here', icon: 'tool', text: 'Use ' + k + ' to ', used: true });
    if (used) for (const [k, v] of [...used.links].reverse()) if (hit(k, v.title)) inS.push({ kind: 'link', label: v.title || 'Published artifact', sub: k.replace('https://', ''), icon: 'link', text: k + ' ', used: true });
    if (used) for (const [k, v] of [...used.files].reverse().slice(0, 30)) if (hit(k)) inS.push({ kind: 'file', label: baseName(k), sub: (v.made ? 'Made' : 'Edited') + ' · ' + k, icon: 'file', path: k, used: true });
    const want = (k) => !kitCat || kitCat === k;
    const inCat = inS.filter((x) => !kitCat || (kitCat === 'skills' ? x.kind === 'skill' : kitCat === 'plugins' ? x.kind === 'plugin' : kitCat === 'mcps' ? x.kind === 'tool' : kitCat === 'artifacts' ? (x.kind === 'file' || x.kind === 'link') : false));
    if (inCat.length) groups.push([kitCat === 'artifacts' ? 'Made in this session' : 'Used in this session', inCat]);
    if (!kitSlash && want('mcps')) {
      const usedT = used ? new Set(used.tools.keys()) : new Set();
      const mc = (kitMcps || []).filter((x) => !usedT.has(x.name) && hit(x.name)).map((x) => ({ kind: 'tool', label: x.name, sub: 'MCP server · ' + (x.scope === 'user' ? 'all sessions' : 'this folder') + ' · ' + x.type, icon: 'tool', text: 'Use ' + x.name + ' to ' }));
      if (mc.length) groups.push(['MCP servers', mc]);
    }
    if (want('skills')) {
      const cm = (kitCmds || []).filter((x) => x.kind === 'command' && !usedSkills.includes(x.name) && hit(x.name, x.description)).map((x) => ({ kind: 'skill', label: '/' + x.name, sub: x.description || 'Command', icon: 'tool', cmd: x.name }));
      if (cm.length) groups.push(['Commands', cm]);
    }
    if (!kitSlash && want('agents')) {
      const ag = (kitCmds || []).filter((x) => x.kind === 'agent' && hit(x.name, x.description)).map((x) => ({ kind: 'agent', label: x.name, sub: x.description || 'Agent', icon: 'kit', text: 'Use the ' + x.name + ' agent to ' }));
      groups.push(['Agents', ag]);
    }
    if (want('skills')) {
      const sk = (kitSkills || []).filter((x) => !usedSkills.includes(skillCmd(x)) && hit(skillCmd(x), x.description)).map((x) => ({ kind: 'skill', label: '/' + skillCmd(x), sub: x.description || '', icon: 'kit', cmd: skillCmd(x), file: x.file }));
      if (sk.length) groups.push(['Skills', sk]);
    }
    if (!kitSlash && want('plugins')) {
      const pl = (kitPlugins || []).filter((x) => !usedPlug.has(x.id.split('@')[0]) && hit(x.id, x.displayName, x.summary)).map((x) => ({ kind: 'plugin', label: x.displayName || x.id.split('@')[0], sub: 'Plugin · show its skills', icon: 'plug', plugin: x.id.split('@')[0] }));
      if (pl.length) groups.push(['Plugins', pl]);
    }
    kitItems = []; let html = '';
    for (const [title, items] of groups) {
      if (!items.length) continue;
      html += '<div class="kit-g">' + esc(title) + '</div>';
      for (const it of items) { html += '<div class="kit-it' + (it.used ? ' used' : '') + '" role="option" data-i="' + kitItems.length + '">' + (ICO[it.icon] || '') + '<span class="kt"><b>' + esc(it.label) + (it.used ? '<em class="kit-tag">Used here</em>' : '') + '</b>' + (it.sub ? '<small>' + esc(it.sub) + '</small>' : '') + '</span>' + (it.file ? '<button type="button" class="kit-view" data-view="' + kitItems.length + '" title="Read this skill">View</button>' : '') + '</div>'; kitItems.push(it); }
    }
    if (!kitItems.length && !t && kitCat === 'agents') html = '<div class="kit-g">Agents</div><div class="kit-empty">No agents yet. Make one in Settings → Skills &amp; plugins → Commands &amp; agents.</div>';
    if (!kitItems.length && !t && kitCat === 'artifacts') html = '<div class="kit-g">Made in this session</div><div class="kit-empty">Files Claude makes or edits, and pages it publishes, show up here.</div>';
    kitEl.querySelector('.kit-list').innerHTML = html || '<div class="kit-empty">' + (t ? 'Nothing matches "' + esc(t) + '".' : 'Nothing yet.') + '</div>';
    kitSel = 0; kitMark();
  }
  function kitMark() { kitEl.querySelectorAll('.kit-it').forEach((n) => n.classList.toggle('sel', +n.dataset.i === kitSel)); const cur = kitEl.querySelector('.kit-it.sel'); if (cur) cur.scrollIntoView({ block: 'nearest' }); }
  function kitKey(e) {
    if (!kitEl) return false;
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); e.stopImmediatePropagation(); if (kitItems.length) { kitSel = (kitSel + (e.key === 'ArrowDown' ? 1 : -1) + kitItems.length) % kitItems.length; kitMark(); } return true; }
    if (e.key === 'Enter' || e.key === 'Tab') { if (!kitItems.length) return false; e.preventDefault(); e.stopImmediatePropagation(); kitPick(kitItems[kitSel]); return true; }
    if (e.key === 'Escape') { e.preventDefault(); e.stopImmediatePropagation(); kitClose(); const t = document.querySelector('#cl-composer textarea'); if (t) t.focus(); return true; }
    return false;
  }
  function kitPick(it) {
    if (!it) return;
    const t = document.querySelector('#cl-composer textarea'); if (!t) return;
    if (it.kind === 'plugin') { const q = kitEl.querySelector('#sm-kit-q'); if (q) { q.value = it.plugin; kitDraw(it.plugin); q.focus(); } return; }
    let v = t.value;
    if (kitSlash) v = v.replace(/^\/\S*\s?/, '');
    if (it.kind === 'skill') v = '/' + it.cmd + ' ' + v.replace(/^\s+/, '');
    else if (it.kind === 'file') { if (window.clAddPath) window.clAddPath(it.path); }
    else if (it.text) v = (v && !/\s$/.test(v) ? v + ' ' : v) + it.text;
    t.value = v; t.dispatchEvent(new Event('input', { bubbles: true }));
    kitClose(); if (window.smPlusClose) window.smPlusClose(); t.focus(); t.setSelectionRange(t.value.length, t.value.length);
  }
  function kitWire() {
    const tools = document.querySelector('#cl-composer .cl-composer-box'); const t = document.querySelector('#cl-composer textarea');
    if (!tools || !t || tools.querySelector('.cl-plus')) return;
    const attach = tools.querySelector('.cl-composer-attach');
    const wrap = document.createElement('div'); wrap.className = 'cl-plus';
    wrap.innerHTML = '<button type="button" class="cl-plus-btn" aria-expanded="false" aria-label="Add files, skills, plugins, MCPs or artifacts" title="Add">' + ICO.plusS + '</button>'
      + '<div class="cl-plus-opts" aria-hidden="true"><div>'
      + [['files', 'file', 'Files'], ['skills', 'kit', 'Skills'], ['agents', 'agent', 'Agents'], ['plugins', 'plug', 'Plugins'], ['mcps', 'tool', 'MCPs'], ['artifacts', 'link', 'Artifacts']].map(([k, ic, l]) => '<button type="button" data-k="' + k + '" tabindex="-1">' + ICO[ic] + '<span>' + l + '</span></button>').join('')
      + '</div></div>';
    attach.before(wrap); attach.classList.add('cl-attach-hidden');
    const pb = wrap.querySelector('.cl-plus-btn'), opts = wrap.querySelector('.cl-plus-opts');
    const setOpen = (on) => { wrap.classList.toggle('open', on); pb.setAttribute('aria-expanded', on); opts.setAttribute('aria-hidden', !on); opts.querySelectorAll('button').forEach((x) => { x.tabIndex = on ? 0 : -1; x.classList.remove('on'); }); if (!on && kitEl && !kitSlash) kitClose(); };
    pb.addEventListener('click', () => setOpen(!wrap.classList.contains('open')));
    opts.addEventListener('click', (e) => {
      const o = e.target.closest('[data-k]'); if (!o) return;
      if (o.dataset.k === 'files') { setOpen(false); attach.click(); return; }
      const same = o.classList.contains('on') && kitEl;
      opts.querySelectorAll('button').forEach((x) => x.classList.toggle('on', x === o && !same));
      if (kitEl) kitClose();
      if (!same) kitOpen('', false, o.dataset.k);
    });
    document.addEventListener('mousedown', (e) => { if (wrap.classList.contains('open') && !wrap.contains(e.target) && !(kitEl && kitEl.contains(e.target))) setOpen(false); }, true);
    document.addEventListener('keydown', (e) => { if (e.key === 'Escape' && wrap.classList.contains('open') && !kitEl) setOpen(false); });
    window.smPlusClose = () => setOpen(false);
    t.addEventListener('input', () => {
      const m = t.value.match(/^\/(\S*)$/);
      if (m) kitOpen(m[1], true); else if (kitEl && kitSlash) kitClose();
    });
    t.addEventListener('keydown', (e) => { if (kitEl && kitSlash) kitKey(e); }, true);
  }
  // A session that crashed or could not start: say what happened instead of leaving the raw terminal.
  const NO_CLAUDE = /(is not recognized as (the name of )?a cmdlet|is not recognized as an internal or external command|command not found|no such file or directory|cannot find the path)/i;
  function paintStopped(id, entry) {
    let box = $('sm-stopped');
    const dead = !!(id && entry && entry.closed && entry.exitInfo && !entry.smShowOutput);
    if (!dead) { if (box) box.remove(); return; }
    const t = entry.terminal, b = t && t.buffer && t.buffer.active, lines = [];
    // join lines the terminal wrapped, so text reads as written ("crashes th / e whole server")
    if (b) for (let i = Math.max(0, b.length - 80); i < b.length; i++) { const ln = b.getLine(i); if (!ln) continue; const txt = ln.translateToString(true); if (ln.isWrapped && lines.length) lines[lines.length - 1] += txt; else lines.push(txt); }
    for (let i = lines.length - 1; i >= 0; i--) { lines[i] = lines[i].trim(); if (!lines[i]) lines.splice(i, 1); }
    // keep what the process printed; drop Claude's own screen furniture (rules, prompt, status lines)
    const out = lines.filter((l) => !/session exited \(|restored terminal history/.test(l) && !/^[\u2500-\u257f\-=\s]+$/.test(l) && !/^[\u276f>]\s*$/.test(l) && !/[\u2588\u2591\u23f3\u23f8\u2502]|esc to |shift\+tab|mode on\b/i.test(l));
    const text = out.join('\n');
    const missing = NO_CLAUDE.test(text) && /claude/i.test(text);
    const pending = !!((g('pendingSessions') || new Map()).has && g('pendingSessions').has(id));
    const sig = id + '|' + (missing ? 'm' : '') + (pending ? 'p' : '') + '|' + (entry.exitInfo.error || entry.exitInfo.reason || '');
    if (box && box.dataset.sig === sig) return;
    if (!box) { box = document.createElement('div'); box.id = 'sm-stopped'; const host = $('terminals'); if (!host) return; host.appendChild(box); }
    box.dataset.sig = sig;
    const why = entry.exitInfo.error ? 'It could not start.' : agentLabel(document.documentElement.dataset.agent || 'claude') + ' exited on its own' + (entry.exitInfo.reason ? ' (' + entry.exitInfo.reason + ')' : '') + '.';
    const detail = (entry.exitInfo.error ? [entry.exitInfo.error] : out.slice(-4)).join('\n');
    // A normal stop keeps the conversation readable: a slim bar where the message box was.
    // its folder was moved or deleted: resuming can't work, so keep the chat readable and offer to archive it
    const gone = !missing && /(directory|folder) (no longer exists|not found|does not exist)|ENOENT[^\n]*(chdir|cwd|uv_cwd)/i.test(entry.exitInfo.error || '');
    const slim = gone || (!missing && !pending && !entry.exitInfo.error);
    box.classList.toggle('slim', slim);
    if (gone) {
      box.innerHTML = '<div class="in"><b class="k">Folder gone</b><span>This session\u2019s folder was moved or deleted, so it can\u2019t continue. You can still read it.</span><div class="acts"><button class="pri" data-a="archive">Archive</button></div></div>';
    } else if (slim) {
      box.innerHTML = '<div class="in"><b class="k">Stopped</b><span>' + esc(why) + ' Your conversation is saved.</span><div class="acts"><button class="pri" data-a="resume">Resume</button></div></div>';
    } else box.innerHTML = '<div class="in">'
      + '<b class="k">' + (missing ? 'Setup needed' : 'Stopped') + '</b>'
      + '<h2>' + (missing ? 'Claude Code isn\u2019t installed' : 'This session stopped') + '</h2>'
      + '<p>' + (missing ? 'Relay runs your sessions with Claude Code. Install it, open a terminal and run <code>claude</code> once to sign in, then try again.' : esc(why) + (pending ? ' It never got going, so there is nothing to resume.' : ' Your conversation is saved.')) + '</p>'
      + (detail && !missing ? '<pre>' + esc(detail) + '</pre>' : '')
      + '<div class="acts">'
      + (missing ? '<button class="pri" data-a="get">Get Claude Code</button><button data-a="retry">Try again</button>'
        : pending ? '<button class="pri" data-a="new">Start a new session here</button>' : '<button class="pri" data-a="resume">Resume</button>')
      + '<button data-a="out">Show terminal output</button></div></div>';
    box.onclick = (e) => {
      const a = e.target.closest('button') && e.target.closest('button').dataset.a; if (!a) return;
      if (a === 'out') { entry.smShowOutput = true; box.remove(); return; }
      if (a === 'archive') { box.remove(); act(id, 'archive'); return; }
      if (a === 'get') { window.api.openExternal('https://docs.anthropic.com/en/docs/claude-code/setup'); return; }
      const where = (entry.session && entry.session.projectPath) || ((findSession(id) || {}).p || {}).projectPath;
      box.remove();
      if (a === 'resume' || (a === 'retry' && !pending)) openId(id);
      else if (where) newIn(where);
    };
  }
  let barSig = '';
  function renderBar() {
    const id = g('activeSessionId'), grid = g('gridViewActive');
    const x = id ? findSession(id) : null;
    const bar = $('sm-bar'); if (!bar) return;
    let empty = $('sm-empty-main');
    const os = g('openSessions');
    const showing = !!(id && os && os.get && os.get(id));
    paintStopped(showing ? id : null, showing ? os.get(id) : null);
    const pv = $('project-viewer'); const projPage = !!(pv && pv.style.display && pv.style.display !== 'none');
    if (!showing && !grid && !projPage) {
      const any = (g('cachedProjects') || []).some((p) => (p.sessions || []).some((x) => !x.archived));
      const nproj = ((typeof window.currentProjectTree === 'function' && window.currentProjectTree()) || {}).projects || [];
      const kind = sideMode === 'projects' ? (nproj.length ? 'proj' : 'noproj') : any ? 'pick' : 'none';
      if (!empty) { empty = document.createElement('div'); empty.id = 'sm-empty-main'; $('main').appendChild(empty); }
      if (empty.dataset.kind !== kind) {
        empty.dataset.kind = kind;
        empty.innerHTML = kind === 'proj' ? '<div><h2>Pick a project</h2><p>Choose one on the left to see its plan, todos, files and sessions.</p><button class="sm-empty-new" data-p="1">' + ICO.plusS + '<span>New project</span></button></div>'
          : kind === 'noproj' ? '<div><h2>No projects yet</h2><p>A project is one piece of work: its folders, a brief Claude reads, a plan with progress, and the sessions working on it.</p><button class="sm-empty-new" data-p="1">' + ICO.plusS + '<span>New project</span></button></div>'
          : any
          ? '<div><h2>Pick a session</h2><p>Choose one on the left, or start a new one in any folder.</p><button class="sm-empty-new">' + ICO.plusS + '<span>New session</span></button></div>'
          : '<div><h2>No sessions yet</h2><p>Create a session to get started. Pick a folder and Claude starts working there.</p><button class="sm-empty-new">' + ICO.plusS + '<span>Create a session</span></button></div>';
        empty.querySelector('.sm-empty-new').addEventListener('click', (e) => { if (e.currentTarget.dataset.p) newProject(); else pickFolder(e.currentTarget); });
      }
      empty.style.display = '';
    } else if (empty) empty.style.display = 'none';
    const st = id ? stateOf(id) : 'idle';
    const mode = id ? (window.clModeOf ? window.clModeOf(id) : (localStorage.getItem('clChatMode:' + id) === 'terminal' ? 'terminal' : 'chat')) : 'chat';
    document.body.classList.toggle('sm-term', mode === 'terminal');
    document.body.classList.toggle('rl-split', mode === 'split');
    const rcNow = remoteState();
    const sig = [id, x ? titleOf(x.s) : '', x ? x.p.projectPath : '', st, mode, rcNow, !!(id && os && os.get && os.get(id) && os.get(id).closed)].join('|');
    if (sig === barSig) return;
    barSig = sig;
    $('sm-title').textContent = x ? titleOf(x.s) : (id ? 'New session' : '');
    const rt = (x && x.s.runtime) || (() => { const e = os && os.get && os.get(id); return (e && e.session && e.session.runtime) || 'claude'; })();
    document.documentElement.classList.toggle('rt-other', rt !== 'claude');
    document.documentElement.dataset.agent = rt;
    document.querySelectorAll('.cl-composer-box textarea').forEach((t) => { t.placeholder = 'Message ' + agentLabel(rt); });
    $('sm-sub').innerHTML = x ? esc(lastSeg(x.p.projectPath)) + '<i></i><span class="st ' + st + '">' + STATE_TEXT[st] + '</span>' : '';
    bar.querySelectorAll('.sm-tab').forEach((b) => b.classList.toggle('on', b.dataset.v === mode));
    bar.querySelector('.sm-tabs').dataset.v = mode;
    const ended = !!(id && os && os.get && os.get(id) && os.get(id).closed);
    $('sm-stop').style.display = st === 'idle' || ended ? 'none' : '';
    const rc = rcNow;
    const rb = $('sm-remote');
    rb.style.display = rc === null ? 'none' : '';
    rb.classList.toggle('on', rc === true);
    rb.title = rc ? 'Remote Control is on: continue this session from your phone or claude.ai. Click to turn off.' : 'Remote Control is off. Click to turn on.';
  }
  window.smSetMode = (v) => setMode(v);
  function setMode(v) {
    const b = document.querySelector('#cl-chat-tabs button[data-v="' + v + '"]');
    if (b) b.click(); else { const id = g('activeSessionId'); if (id) { if (v === 'terminal' || v === 'split') localStorage.setItem('clChatMode:' + id, v); else localStorage.removeItem('clChatMode:' + id); } }
    barSig = ''; renderBar();
    // the terminal area changes size with the message box: refit so it uses every line
    [60, 250].forEach((ms) => setTimeout(() => window.dispatchEvent(new Event('resize')), ms));
    if (v === 'terminal' || v === 'split') setTimeout(() => { const os = g('openSessions'), e = os && os.get(g('activeSessionId')); if (e && e.terminal) e.terminal.focus(); }, 50);
  }

  // ------------------------------------------------------------------ usage meters
  // Limits: drawn at once from the last numbers saved, then refreshed. A failed or rate-limited
  // fetch keeps what's shown and tries again soon instead of blanking the meters for a minute.
  let meterTimer = 0, meterBusy = false;
  function drawMeters(rows) {
    const el = $('sm-meters'); if (!el) return;
    const name = (r) => r.kind === 'session' ? '5 hours' : r.kind === 'weekly_all' ? 'Week' : r.model || r.label;
    const reset = (r) => String(r.reset || '').replace(/\s*\(.*?\)\s*/, '').replace(/^tomorrow at /i, 'tmrw ');
    el.innerHTML = rows.map((r) => { const pct = Math.max(0, Math.min(100, Math.round(r.percent || 0))); return '<div class="sm-meter' + (pct >= 100 ? ' full' : '') + '" style="margin-bottom:12px"><span class="lab">' + esc(name(r)) + (r.reset ? '<small>Resets ' + esc(reset(r)) + '</small>' : '') + '</span><span class="pct">' + pct + '%</span><span class="bar"><i style="width:' + pct + '%"></i></span></div>'; }).join('');
    if (el.lastElementChild) el.lastElementChild.style.marginBottom = '0';
  }
  async function renderMeters() {
    if (!window.api.getUsage || meterBusy) return;
    meterBusy = true; clearTimeout(meterTimer);
    let next = 60000;
    try {
      const u = await window.api.getUsage();
      const rows = (u && u.limits) || [];
      if (rows.length) { drawMeters(rows); try { localStorage.smMeters = JSON.stringify({ at: Date.now(), rows }); } catch {} }
      else next = u && u._rateLimited ? Math.min(120, Math.max(10, u.retryAfterSeconds || 20)) * 1000 : 15000;
    } catch { next = 15000; }
    meterBusy = false;
    meterTimer = setTimeout(renderMeters, next);
  }
  function showSavedMeters() { try { const m = JSON.parse(localStorage.smMeters || 'null'); if (m && m.rows && m.rows.length) drawMeters(m.rows); } catch {} }
  function renderInfo() {
    const all = allSessions(), live = g('activePtyIds');
    const n = live ? all.filter((x) => live.has(x.s.sessionId)).length : 0;
    const t = n + ' running · ' + all.length + ' sessions';
    if ($('sm-info') && $('sm-info').textContent !== t) $('sm-info').textContent = t;
  }

  // ------------------------------------------------------------------ shut down when all finish
  // Relay watches every session; once all have finished it counts down (cancellable) and
  // shuts the computer down. A Claude session can turn the switch on through Relay's tools.
  let sdState = { armed: false };
  function paintPower(st) {
    sdState = st || { armed: false };
    const b = $('sm-power'); if (!b) return;
    const on = !!sdState.armed;
    b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on));
    const wait = [sdState.working ? sdState.working + ' working' : '', sdState.needsYou ? sdState.needsYou + ' waiting for you' : ''].filter(Boolean).join(', ');
    b.title = on ? 'Shut down when all sessions finish: on' + (wait ? ' (' + wait + ')' : '') + '. Click to turn off.' : 'Shut down when all sessions finish';
    let bar = document.getElementById('sm-sdbar');
    const counting = on && sdState.countdown != null;
    if (!counting) { if (bar) bar.remove(); return; }
    if (!bar) {
      bar = document.createElement('div'); bar.id = 'sm-sdbar'; bar.className = 'sm-sdbar'; bar.setAttribute('role', 'alert');
      bar.innerHTML = '<i></i><span></span><button type="button">Cancel</button>';
      bar.querySelector('button').addEventListener('click', () => setPower(false));
      document.body.appendChild(bar);
    }
    bar.querySelector('span').textContent = 'All sessions finished. Shutting down in ' + sdState.countdown + 's';
  }
  async function setPower(on) {
    try { paintPower(await window.api.rlShutdownSet(on)); } catch {}
    toast(on ? 'Relay will shut down the PC when all sessions finish' : 'Shutdown cancelled');
  }
  function wirePower() {
    const b = $('sm-power'); if (!b || !window.api.rlShutdownSet) return;
    b.addEventListener('click', () => setPower(!sdState.armed));
    window.api.onRlShutdownState((st) => {
      if (st && st.armed && !sdState.armed) toast('Relay will shut down the PC when all sessions finish');
      paintPower(st);
    });
    window.api.rlShutdownGet().then(paintPower).catch(() => {});
  }

  // ------------------------------------------------------------------ menus
  let lastMenu = null; // the menu just picked from: a follow-up menu (New chat with) opens in the same place
  function menu(anchor, items, below) {
    // drop missing items, and separators at the ends or next to each other
    items = items.filter(Boolean).filter((it, i, a) => it !== '-' || (i > 0 && i < a.length - 1 && a[i - 1] !== '-'));
    document.querySelectorAll('.sm-menu').forEach((m) => m.remove());
    const m = document.createElement('div'); m.className = 'sm-menu sm-layer'; m.setAttribute('role', 'menu');
    m.innerHTML = items.map((it, i) => it === '-' ? '<hr>' : it.head ? '<div class="h">' + esc(it.head) + '</div>' : '<button role="menuitem" data-i="' + i + '"' + (it.danger ? ' class="danger"' : '') + (it.title ? ' title="' + esc(it.title) + '"' : '') + '>' + (ICO[it.icon] || (it.icon === '' ? '<span style="width:16px;flex:none"></span>' : '')) + '<span>' + esc(it.label) + '</span>' + (it.hint ? '<small>' + esc(it.hint) + '</small>' : '') + '</button>').join('');
    document.body.appendChild(m);
    const r = anchor.getBoundingClientRect();
    const group = anchor.closest('.sm-actions, .smp-acts') || (anchor.matches('.sm-row, .sm-sec-h') ? anchor : null)
      || (anchor.id === 'sm-new' ? anchor.parentElement : null) // the + menu spans the search row, inside the sidebar
    if (group && document.body.classList.contains('sm-mini-left') && group.closest && group.closest('#sm-side')) {   // compact strip: open beside it
      const g = group.getBoundingClientRect();
      m.style.minWidth = '240px'; m.style.width = 'auto'; m.style.left = Math.round(g.right + 8) + 'px';
    } else if (group) { // header menu / sidebar row menu: exactly as wide as what it belongs to
      const g = group.getBoundingClientRect();
      m.style.minWidth = '0'; m.style.boxSizing = 'border-box'; m.style.width = Math.round(g.width) + 'px'; m.style.left = Math.round(g.left) + 'px';
    } else m.style.left = Math.max(8, Math.min(r.left, innerWidth - m.offsetWidth - 10)) + 'px';
    // stay inside the window: the asked side if it fits, else the roomier side; too tall -> scroll inside
    const vh = document.documentElement.clientHeight, vw = document.documentElement.clientWidth, h = m.offsetHeight;
    const spaceBelow = vh - 8 - (r.bottom + 6), spaceAbove = r.top - 8 - 8;
    const goBelow = below ? (h <= spaceBelow || spaceBelow >= spaceAbove) : !(h <= spaceAbove || spaceAbove >= spaceBelow);
    const room = Math.min(440, Math.max(120, goBelow ? spaceBelow : spaceAbove)); // at most ~10 items, then it scrolls
    m.style.maxHeight = room + 'px';
    m.classList.toggle('scrolls', m.scrollHeight > m.clientHeight + 1); // pinned title/last item only for long menus
    const hh = Math.min(h, room);
    m.style.top = Math.round(goBelow ? r.bottom + 6 : r.top - 8 - hh) + 'px';
    const L = parseFloat(m.style.left) || 0; m.style.left = Math.round(Math.max(8, Math.min(L, vw - m.offsetWidth - 8))) + 'px';
    const first = m.querySelector('button'); if (first) first.focus();
    const close = () => { m.remove(); document.removeEventListener('mousedown', out, true); };
    const out = (ev) => { if (!m.contains(ev.target)) close(); };
    setTimeout(() => document.addEventListener('mousedown', out, true), 0);
    m.addEventListener('click', (ev) => { const b = ev.target.closest('button'); if (b) { close(); lastMenu = { anchor, below, at: Date.now() }; items[+b.dataset.i].run(); } });
    m.addEventListener('keydown', (ev) => {
      const bs = [...m.querySelectorAll('button')], i = bs.indexOf(document.activeElement);
      if (ev.key === 'ArrowDown') { ev.preventDefault(); bs[(i + 1) % bs.length].focus(); }
      if (ev.key === 'ArrowUp') { ev.preventDefault(); bs[(i - 1 + bs.length) % bs.length].focus(); }
      if (ev.key === 'Escape') { ev.preventDefault(); ev.stopPropagation(); close(); anchor.focus(); }
    });
  }
  function pickFolder(anchor) {
    const projects = (g('cachedProjects') || []).slice().sort((a, b) => {
      const t = (p) => Math.max(0, ...(p.sessions || []).map((s) => Date.parse(s.modified || s.created) || 0));
      return t(b) - t(a);
    });
    menu(anchor, [{ head: 'New session in' }].concat(projects.map((p) => ({ icon: 'folder', label: lastSeg(p.projectPath), hint: (p.sessions || []).filter((s) => !s.archived).length + '', run: () => newIn(p.projectPath) })), ['-', { icon: 'plusS', label: 'Choose another folder…', run: newElsewhere }]), true);
  }
  function folderMenu(anchor, path) {
    const proj = (g('cachedProjects') || []).find((p) => p.projectPath === path);
    const all = proj ? (proj.sessions || []) : [];
    menu(anchor, [
      { head: lastSeg(path) },
      { icon: 'plusS', label: 'New session here', run: () => newIn(path) },
      { icon: 'open', label: 'Open folder location', run: () => window.api.openPath(path) },
      { icon: 'plan', label: 'Make it a project', run: () => smNewProject({ name: lastSeg(path), folders: [path] }) },
      '-',
      { icon: 'archive', label: 'Archive folder', hint: 'sessions are kept', run: () => removeFolder(path, 'Archived "' + lastSeg(path) + '"') },
      all.length
        ? { icon: 'trash', danger: true, label: 'Delete all sessions', hint: all.length + '', run: () => deleteAll(anchor, path, all) }
        : { icon: 'trash', danger: true, label: 'Remove empty folder', run: () => removeFolder(path, 'Removed') },
    ], true);
  }
  // Two confirmations, then the session files go to the Recycle Bin and the folder leaves the list.
  function deleteAll(anchor, path, all) {
    const live = g('activePtyIds');
    const running = all.filter((x) => live && live.has && live.has(x.sessionId));
    if (running.length) { toast('Stop the ' + running.length + ' running session' + (running.length > 1 ? 's' : '') + ' in this folder first'); return; }
    const n = all.length + ' session' + (all.length > 1 ? 's' : '');
    menu(anchor, [
      { head: 'Delete ' + n + ' in "' + lastSeg(path) + '"?' },
      { icon: 'x', label: 'Cancel', run: () => {} },
      { icon: 'trash', danger: true, label: 'Delete ' + n, hint: 'to Recycle Bin', run: () => menu(anchor, [
        { head: 'Are you sure? All ' + n + ' will be gone from Relay Session Manager.' },
        { icon: 'x', label: 'No, keep them', run: () => {} },
        { icon: 'trash', danger: true, label: 'Yes, delete ' + n, run: async () => {
          if (typeof window.api.clTrashSessions !== 'function') { toast('Not available'); return; }
          const r = await window.api.clTrashSessions(all.map((x) => x.sessionId)).catch(() => null);
          if (!r || r.error) { toast('Could not delete'); return; }
          await removeFolder(path, 'Deleted ' + r.trashed + ' session' + (r.trashed === 1 ? '' : 's'));
        } },
      ], true) },
    ], true);
  }
  async function removeFolder(path, msg) {
    try {
      const r = await window.api.removeProject(path);
      if (r && r.error) { toast('Could not update the list'); return; }
      const cp = g('cachedProjects'); if (cp) { const i = cp.findIndex((p) => p.projectPath === path); if (i >= 0) cp.splice(i, 1); }
      toast(msg || 'Archived'); renderList(true);
      const lp = g('loadProjects'); if (lp) lp().catch(() => {});
    } catch (e) { toast('Could not update the list'); }
  }
  window.smMenu = (a, items, below) => menu(a, items, below);
  window.smToast = (t) => toast(t);

  // ---- side bars: full / compact / hidden (remembered)
  const PANES = 'smPanes';
  const panesGet = () => { try { return JSON.parse(localStorage.getItem(PANES) || '{}'); } catch { return {}; } };
  const codeOn = () => document.body.classList.contains('rl-code-on');
  const PCLS = { left: ['sm-mini-left', 'sm-hide-left'], right: ['rl-mini-files', 'rl-hide-files'] };
  const norm = (v) => v === 'mini' || v === 'hidden' ? v : v === false ? 'hidden' : 'full';
  let peeking = false;
  function paneGet(side) { if (side === 'left' && peeking) return 'mini'; const [m, h] = PCLS[side]; return document.body.classList.contains(h) ? 'hidden' : document.body.classList.contains(m) ? 'mini' : 'full'; }
  let animT = 0;
  function animate(ms) { document.body.classList.add('pane-anim'); clearTimeout(animT); animT = setTimeout(() => document.body.classList.remove('pane-anim'), ms || 260); }
  function paneApply(side, v, save) {
    animate();
    if (side === 'left' && peeking) endPeek(true, true);
    const [m, h] = PCLS[side]; v = norm(v);
    document.body.classList.toggle(m, v === 'mini'); document.body.classList.toggle(h, v === 'hidden');
    if (save) { const o = panesGet(); o[side] = v; try { localStorage.setItem(PANES, JSON.stringify(o)); } catch {} }
    paneState(); setTimeout(() => window.dispatchEvent(new Event('resize')), 30);
  }
  function paneState() {
    const l = $('sm-pane-l'), r = $('sm-pane-r'); if (!l || !r) return;
    const L = paneGet('left'), R = paneGet('right');
    l.classList.toggle('on', L === 'full'); l.title = (L === 'full' ? 'Make sessions compact' : 'Expand sessions') + ' (Ctrl+B)';
    r.hidden = !codeOn(); r.classList.toggle('on', R === 'full'); r.title = (R === 'full' ? 'Make files compact' : 'Expand files') + ' (Ctrl+Alt+B)';
  }
  const flip = (side) => paneApply(side, paneGet(side) === 'full' ? 'mini' : 'full', true);
  window.smPaneGet = paneGet;
  window.smPaneSet = (side, v) => paneApply(side, v, true);
  { const p = panesGet(); paneApply('left', p.left, false); paneApply('right', p.right, false); }
  document.addEventListener('click', (e) => { if (e.target.closest('#sm-expand')) paneApply('left', 'full', true); else if (e.target.closest('#sm-collapse')) paneApply('left', 'mini', true); else if (e.target.closest('#sm-pane-l')) flip('left'); else if (e.target.closest('#sm-pane-r')) flip('right'); });
  window.addEventListener('keydown', (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.shiftKey || (e.key !== 'b' && e.key !== 'B')) return;
    if (e.target.closest && e.target.closest('.xterm')) return;      // Ctrl+B stays a terminal key there
    e.preventDefault(); e.stopImmediatePropagation();
    if (e.altKey) { if (codeOn()) flip('right'); } else flip('left');
  }, true);
  // compact sessions strip: the name shows on hover; clicking the strip's search/tabs area expands it
  document.addEventListener('mouseover', (e) => {
    if (!document.body.classList.contains('sm-mini-left')) return;
    const r = e.target.closest && e.target.closest('#sm-side .sm-row'); if (r && !r.title) { const t = r.querySelector('.txt'); if (t) r.title = t.textContent.trim(); }
  });
  document.addEventListener('click', (e) => {
    if (document.body.classList.contains('sm-mini-left') && e.target.closest('#sm-side .sm-find, #sm-side .sm-sec-h')) { e.preventDefault(); paneApply('left', 'full', true); }
  }, true);
  // hovering the compact Sessions strip opens the full list over the chat until the mouse leaves
  let peekIn = 0, peekOut = 0;
  // the sidebar really opens (the chat makes room) and folds back when the mouse leaves
  let peekDone = 0;
  const fullW = () => Math.round(parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--sm-side-w')) || 300);
  function startPeek() {
    const side = $('sm-side'); if (!side || peeking) return;
    clearTimeout(peekDone);
    document.body.classList.remove('sm-peek-fold');
    if (!document.body.classList.contains('sm-peek')) {
      if (!document.body.classList.contains('sm-mini-left')) return;
      side.style.width = side.getBoundingClientRect().width + 'px';
      document.body.classList.add('sm-peek'); document.body.classList.remove('sm-mini-left');
      void side.offsetWidth;                                           // start from the strip's width
    }
    peeking = true; animate(320);
    side.style.setProperty('--peek-w', fullW() + 'px');
    side.style.width = fullW() + 'px';
    peekDone = setTimeout(() => window.dispatchEvent(new Event('resize')), 240);
  }
  function endPeek(keepFull, now) {
    if (!peeking && !document.body.classList.contains('sm-peek')) return;
    clearTimeout(peekOut); clearTimeout(peekDone); peeking = false;
    const side = $('sm-side');
    const settle = (full) => {
      document.body.classList.remove('sm-peek', 'sm-peek-fold');
      if (!full) document.body.classList.add('sm-mini-left', 'sm-mini-in');
      setTimeout(() => document.body.classList.remove('sm-mini-in'), 220);
      if (side) side.style.width = '';
      window.dispatchEvent(new Event('resize'));
    };
    if (keepFull || now || !side) { settle(keepFull); return; }
    animate(320);
    document.body.classList.add('sm-peek-fold');                       // list fades out while it narrows
    side.style.width = '60px';                                          // fold back, then switch to the strip layout
    peekDone = setTimeout(() => { if (!peeking) settle(false); }, 210);
  }
  document.addEventListener('mouseover', (e) => {
    const inSide = e.target.closest && e.target.closest('#sm-side');
    if (inSide) {
      clearTimeout(peekOut);
      if (!peeking && (document.body.classList.contains('sm-mini-left') || document.body.classList.contains('sm-peek')) && !e.target.closest('#sm-new, #sm-expand')) { clearTimeout(peekIn); peekIn = setTimeout(startPeek, document.body.classList.contains('sm-peek') ? 0 : 70); }
    } else {
      clearTimeout(peekIn);
      if (peeking && !(e.target.closest && e.target.closest('.sm-menu'))) { clearTimeout(peekOut); peekOut = setTimeout(() => { if (!document.querySelector('.sm-menu')) endPeek(); }, 120); }
    }
  });
  document.addEventListener('mouseleave', () => { clearTimeout(peekIn); if (peeking && !document.querySelector('.sm-menu')) endPeek(); });
  document.addEventListener('click', (e) => { if (peeking && e.target.closest('#sm-collapse')) { e.stopImmediatePropagation(); paneApply('left', 'full', true); } }, true);   // "keep open"
  document.addEventListener('mouseover', (e) => { const c = e.target.closest && e.target.closest('#sm-collapse'); if (c) c.title = peeking ? 'Keep sessions open (Ctrl+B)' : 'Make sessions compact (Ctrl+B)'; });
  new MutationObserver(paneState).observe(document.body, { attributes: true, attributeFilter: ['class'] });
  setTimeout(paneState, 0);
  // Remote Control: Claude Code shows "/rc" at the end of its status line while it is connected
  function liveEntry() { const id = g('activeSessionId'), os = g('openSessions'); const e = id && os && os.get(id); return e && e.terminal ? { id, e } : null; }
  function remoteState() {
    const x = liveEntry(); if (!x) return null;
    const b = x.e.terminal.buffer.active; let seen = false;
    for (let i = b.baseY; i < b.baseY + x.e.terminal.rows; i++) { const l = b.getLine(i); const t = l ? l.translateToString(true) : ''; if (/\/rc\s*$/.test(t)) { seen = true; break; } }
    return seen;
  }
  let rcBusy = false;
  async function toggleRemote() {
    const x = liveEntry(); if (!x || rcBusy) return;
    const st = g('sessionBusyState'); if (st && st.get && st.get(x.id)) { toast('Wait until Claude is done'); return; }
    rcBusy = true; const was = remoteState();
    window.api.sendInput(x.id, '\x15'); await new Promise((r) => setTimeout(r, 150));
    window.api.sendInput(x.id, '/remote-control'); await new Promise((r) => setTimeout(r, 250));
    window.api.sendInput(x.id, '\r');
    toast(was ? 'Turning Remote Control off' : 'Turning Remote Control on');
    setTimeout(() => { rcBusy = false; }, 1500);
  }
  // Terminals follow the mode: the mode's background everywhere, and in Light a light palette
  // (dark text, deeper colours) so the raw session stays readable.
  const LIGHT_TERM = {
    foreground: '#1f2125', black: '#3a3b3f', red: '#b3343f', green: '#3f7a24', yellow: '#8a6100', blue: '#2f5f9e', magenta: '#8a4aa8', cyan: '#1f7672', white: '#5c5d62',
    brightBlack: '#6e6f74', brightRed: '#c9414c', brightGreen: '#4d8f2e', brightYellow: '#a07400', brightBlue: '#3a6fb5', brightMagenta: '#9d58bd', brightCyan: '#278a85', brightWhite: '#16181c',
  };
  let termSig = '';
  function matchTerminals(force) {
    const os = g('openSessions'); if (!os || !os.forEach) return;
    const cs = getComputedStyle(document.documentElement);
    const bg = (cs.getPropertyValue('--void') || '#0b0c0e').trim(), acc = (cs.getPropertyValue('--accent') || '#b4f02a').trim();
    const light = document.documentElement.classList.contains('light');
    const sig = bg + acc + light;
    const base = g('TERMINAL_THEME') || {};
    const theme = Object.assign({}, base, light ? LIGHT_TERM : {}, { background: bg, cursorAccent: bg, cursor: acc, selectionBackground: light ? 'rgba(0,0,0,0.14)' : 'rgba(255,255,255,0.16)' });
    os.forEach((e) => {
      const t = e && e.terminal; if (!t || !t.options) return;
      if (force || sig !== termSig || t._smSig !== sig) { t.options.theme = theme; t._smSig = sig; }
    });
    termSig = sig;
  }
  setInterval(() => { if (!document.hidden) matchTerminals(); }, 1500);
  // Error messages from the code Relay is built on show as Relay notices, not grey system boxes.
  window.alert = (m) => toast(String(m == null ? '' : m));
  // a quiet "Saved" beside a setting's name, instead of a popup over the page
  function savedAt(grp) {
    const b = grp.closest('.opt') && grp.closest('.opt').querySelector('b'); if (!b) return;
    let e = b.querySelector('.sm-saved'); if (!e) { e = document.createElement('em'); e.className = 'sm-saved'; e.textContent = 'Saved'; b.appendChild(e); }
    e.classList.remove('on'); void e.offsetWidth; e.classList.add('on');
    clearTimeout(e._t); e._t = setTimeout(() => e.classList.remove('on'), 1400);
  }
  // One toast at a time, at the top of the main area under the header. A new message
  // updates the one on screen instead of replacing it, so nothing flickers.
  let toastEl = null, toastT = 0, toastGone = 0;
  function toast(t) {
    if (!t) return;
    clearTimeout(toastT); clearTimeout(toastGone);
    let d = toastEl && toastEl.isConnected ? toastEl : null;
    if (!d) {
      d = toastEl = document.createElement('div'); d.className = 'sm-toast'; d.setAttribute('role', 'status'); d.setAttribute('aria-live', 'polite');
      d.innerHTML = '<span></span>';
      document.body.appendChild(d);
    }
    // where: centred over the main area, just below the header bar
    const bar = document.getElementById('sm-bar');
    const br = bar && bar.offsetParent ? bar.getBoundingClientRect() : { left: 0, width: innerWidth, bottom: 56 };
    d.style.left = '50%';                                         // always the middle of the window
    d.style.top = Math.round(br.bottom + 10) + 'px';
    d.style.maxWidth = Math.round(Math.min(520, innerWidth - 48)) + 'px';
    const span = d.firstChild;
    if (d.classList.contains('on') && span.textContent !== t) { d.classList.remove('bump'); void d.offsetWidth; d.classList.add('bump'); }
    span.textContent = t;
    if (!d.classList.contains('on')) { void d.offsetWidth; requestAnimationFrame(() => requestAnimationFrame(() => d.classList.add('on'))); }
    const ms = Math.min(6000, 2000 + t.length * 35);
    toastT = setTimeout(() => { d.classList.remove('on'); toastGone = setTimeout(() => { if (!d.classList.contains('on')) { d.remove(); if (toastEl === d) toastEl = null; } }, 260); }, ms);
  }

  // ------------------------------------------------------------------ pages
  function sheet(title, sub, html, after) {
    $('sm-s-title').textContent = title; $('sm-s-sub').textContent = sub || '';
    // a fresh body per tab: listeners from the previous tab (or an earlier draw of this one) go with the old node
    const ob = $('sm-s-body'), nb = ob.cloneNode(false); ob.replaceWith(nb); nb.innerHTML = html;
    const tabs = $('sm-s-tabs');
    if (!tabs.childElementCount) {
      tabs.innerHTML = [['Settings', 'set'], ['Skills & plugins', 'plug'], ['MCPs', 'tool'], ['Hooks', 'hook'], ['Plans', 'plan'], ['Agent files', 'agent'], ['Stats', 'stats']].map(([t, ic]) => '<button role="tab" title="' + t + '" data-t="' + t + '">' + (ICO[ic] || '') + '<span>' + t + '</span></button>').join('');
      tabs.addEventListener('click', (e) => { const b = e.target.closest('[data-t]'); if (!b || b.classList.contains('on')) return; const t = b.dataset.t;
        if (t === 'Settings') openSettings(); else if (t === 'Skills & plugins') openPlugins(); else if (t === 'Hooks') openHooks(); else if (t === 'MCPs') openMcps(); else if (t === 'Plans') openPlans(0); else if (t === 'Agent files') openAgent(); else openStats(); });
    }
    tabs.querySelectorAll('[data-t]').forEach((b) => { const on = b.dataset.t === title; b.classList.toggle('on', on); b.setAttribute('aria-selected', on); });
    $('sm-veil').classList.add('on'); if (after) after($('sm-s-body'));
  }
  const closeSheet = () => $('sm-veil').classList.remove('on');
  function md(t) {
    const lines = String(t || '').split(/\r?\n/); let out = '', inCode = false, list = false;
    const inline = (s) => esc(s).replace(/`([^`]+)`/g, '<code>$1</code>').replace(/\*\*([^*]+)\*\*/g, '<b>$1</b>');
    for (const l of lines) {
      if (/^```/.test(l)) { out += inCode ? '</pre>' : (list ? '</ul>' : '') + '<pre>'; if (!inCode) list = false; inCode = !inCode; continue; }
      if (inCode) { out += esc(l) + '\n'; continue; }
      const li = l.match(/^\s*[-*] (?:\[( |x)\] )?(.*)/);
      if (li) { if (!list) { out += '<ul>'; list = true; } out += '<li' + (li[1] !== undefined ? ' style="list-style:none;margin-left:-18px"' : '') + '>' + (li[1] === 'x' ? '<span class="chk">◆</span> ' : li[1] === ' ' ? '◇ ' : '') + inline(li[2]) + '</li>'; continue; }
      if (list) { out += '</ul>'; list = false; }
      const h = l.match(/^(#{1,4}) (.*)/);
      if (h) { out += '<h' + Math.min(4, h[1].length + (h[1].length === 1 ? 1 : 0)) + '>' + inline(h[2]) + '</h' + Math.min(4, h[1].length + (h[1].length === 1 ? 1 : 0)) + '>'; continue; }
      if (l.trim()) out += '<p>' + inline(l) + '</p>';
    }
    return out + (inCode ? '</pre>' : '') + (list ? '</ul>' : '');
  }

  const MODELS = [['', 'Default'], ['fable', 'Fable'], ['opus', 'Opus'], ['sonnet', 'Sonnet'], ['haiku', 'Haiku']];
  const EFFORTS = [['', 'Default'], ['low', 'Low'], ['medium', 'Medium'], ['high', 'High'], ['xhigh', 'X-High'], ['max', 'Max']];
  const MODES = [['', 'Manual'], ['acceptEdits', 'Edits'], ['plan', 'Plan'], ['auto', 'Auto'], ['bypassPermissions', 'Bypass']];
  const THEMES = [['lime', 'Lime', '#b4f02a', '180,240,42'], ['ember', 'Ember', '#ff8a3d', '255,138,61'], ['ice', 'Ice', '#5cc8ff', '92,200,255'], ['violet', 'Violet', '#a98bff', '169,139,255'], ['rose', 'Rose', '#ff6b9a', '255,107,154'], ['mono', 'Mono', '#e9e9e4', '233,233,228']];

  // ---- Skills & plugins tab
  let plugCache = null, plugView = 'installed', plugQuery = '';
  const fmtN = (n) => n >= 1e6 ? (n / 1e6).toFixed(1).replace(/\.0$/, '') + 'M' : n >= 1e3 ? Math.round(n / 1e3) + 'K' : String(n || 0);
  async function openPlugins(view) {
    if (view) plugView = view;
    const views = [['installed', 'Installed'], ['browse', 'Browse'], ['skills', 'Skills'], ['cmds', 'Commands & agents']];
    const head = '<div class="sm-plug-top"><div class="sm-seg" id="sm-plug-v">' + views.map(([v, l]) => '<button data-v="' + v + '" class="' + (plugView === v ? 'on' : '') + '">' + l + '</button>').join('') + '</div><span class="note">Changes apply to sessions you start or resume afterwards.</span></div>';
    sheet('Skills & plugins', 'Extend what Claude can do', '<div class="sm-plug">' + head + '<div class="sm-plug-body" id="sm-plug-body"><div class="sm-empty">Loading…</div></div></div>', (body) => {
      body.querySelector('#sm-plug-v').addEventListener('click', (e) => { const b = e.target.closest('[data-v]'); if (b && b.dataset.v !== plugView) openPlugins(b.dataset.v); });
    });
    const box = $('sm-plug-body');
    if (plugView === 'skills') return renderSkills(box);
    if (plugView === 'cmds') return renderCmds(box);
    if (!plugCache) {
      const r = await window.api.rlPlugins().catch((e) => ({ error: String(e) }));
      if (r.error) { box.innerHTML = '<div class="sm-empty">Could not load plugins: ' + esc(r.error) + '</div>'; return; }
      plugCache = r;
    }
    if (!$('sm-plug-body')) return;
    plugView === 'browse' ? renderBrowse(box) : renderInstalled(box);
  }
  const descOf = (id) => { const a = (plugCache && plugCache.available || []).find((x) => x.pluginId === id); return a ? a.description : ''; };
  async function plugAct(btn, action, id, label) {
    btn.disabled = true; const old = btn.innerHTML; btn.innerHTML = '<span>' + label + '…</span>';
    const r = await window.api.rlPlugin(action, id).catch((e) => ({ error: String(e) }));
    if (r.error) { toast('Could not ' + action + ': ' + r.error.split('\n').pop().slice(0, 80)); btn.disabled = false; btn.innerHTML = old; return; }
    toast({ install: 'Installed', uninstall: 'Removed', enable: 'Turned on', disable: 'Turned off', update: 'Updated' }[action] + ' ' + (((plugCache && plugCache.installed || []).find((x) => x.id === id) || {}).displayName || id.split('@')[0]));
    plugCache = null; kitPlugins = null; kitSkills = null; openPlugins();
  }
  function renderInstalled(box) {
    const list = (plugCache.installed || []).slice().sort((a, b) => (a.id.endsWith('@builtin') - b.id.endsWith('@builtin')) || a.id.localeCompare(b.id));
    if (!list.length) { box.innerHTML = '<div class="sm-empty">No plugins yet. Find some under Browse.</div>'; return; }
    box.innerHTML = list.map((x) => {
      const built = x.id.endsWith('@builtin'); const name = x.displayName || x.id.split('@')[0];
      const desc = x.summary || descOf(x.id);
      return '<div class="sm-plug-row" data-id="' + esc(x.id) + '"><div class="txt"><b>' + esc(name) + '</b><i>' + esc(built ? 'Built into Claude Code' : x.id.split('@')[1] + (x.version && x.version !== 'unknown' ? ' · v' + x.version : '')) + '</i>' + (desc ? '<small>' + esc(desc) + '</small>' : '') + '</div>'
        + '<div class="acts">' + (built ? '' : '<button class="sm-plug-btn ghost" data-a="uninstall" title="Remove">' + ICO.trash + '</button>')
        + '<button class="sm-switch' + (x.enabled ? ' on' : '') + '" data-a="' + (x.enabled ? 'disable' : 'enable') + '" role="switch" aria-checked="' + !!x.enabled + '" title="' + (x.enabled ? 'On' : 'Off') + '"><i></i></button></div></div>';
    }).join('');
    box.onclick = (e) => {
      const b = e.target.closest('[data-a]'); if (!b) return; const id = b.closest('[data-id]').dataset.id; const a = b.dataset.a;
      if (a === 'uninstall') { menu(b, [{ head: 'Remove ' + id.split('@')[0] + '?' }, { icon: 'x', label: 'Cancel', run: () => {} }, { icon: 'trash', danger: true, label: 'Remove plugin', run: () => plugAct(b, 'uninstall', id, 'Removing') }]); return; }
      plugAct(b, a, id, a === 'enable' ? 'Turning on' : 'Turning off');
    };
  }
  function renderBrowse(box) {
    const inst = new Set((plugCache.installed || []).map((x) => x.id));
    box.innerHTML = '<div class="sm-plug-search"><div class="sm-find">' + ICO.find + '<input id="sm-plug-q" placeholder="Search ' + fmtN((plugCache.available || []).length) + ' plugins" autocomplete="off" spellcheck="false"></div></div><div id="sm-plug-res"></div>'
      + '<div class="sm-plug-mkt"><span>Add a marketplace</span><input id="sm-plug-mkt" placeholder="owner/repo or URL" spellcheck="false"><button class="sm-plug-btn" id="sm-plug-mkt-add"><span>Add</span></button></div>';
    const q = $('sm-plug-q'); q.value = plugQuery; q.focus();
    const draw = () => {
      plugQuery = q.value; const t = plugQuery.trim().toLowerCase();
      let a = (plugCache.available || []).filter((x) => !t || x.name.toLowerCase().includes(t) || (x.description || '').toLowerCase().includes(t));
      a.sort((p1, p2) => (p2.installCount || 0) - (p1.installCount || 0));
      const total = a.length; a = a.slice(0, 60);
      $('sm-plug-res').innerHTML = (a.length ? a.map((x) => '<div class="sm-plug-row" data-id="' + esc(x.pluginId) + '"><div class="txt"><b>' + esc(x.name) + '</b><i>' + esc(x.marketplaceName || '') + (x.installCount ? ' · ' + fmtN(x.installCount) + ' installs' : '') + '</i><small>' + esc(x.description || '') + '</small></div><div class="acts">'
        + (inst.has(x.pluginId) ? '<span class="sm-plug-done">Installed</span>' : '<button class="sm-plug-btn" data-a="install"><span>Install</span></button>') + '</div></div>').join('') : '<div class="sm-empty">No plugins match "' + esc(t) + '".</div>')
        + (total > a.length ? '<div class="sm-plug-more">Showing the ' + a.length + ' most installed of ' + total + '. Search to narrow it down.</div>' : '');
    };
    let tm = 0; q.addEventListener('input', () => { clearTimeout(tm); tm = setTimeout(draw, 120); }); draw();
    $('sm-plug-res').onclick = (e) => { const b = e.target.closest('[data-a=install]'); if (b) plugAct(b, 'install', b.closest('[data-id]').dataset.id, 'Installing'); };
    $('sm-plug-mkt-add').onclick = async (e) => {
      const v = $('sm-plug-mkt').value.trim(); if (!v) return; const b = e.currentTarget; b.disabled = true; b.innerHTML = '<span>Adding…</span>';
      const r = await window.api.rlMarketplaceAdd(v).catch((er) => ({ error: String(er) }));
      if (r.error) { toast('Could not add: ' + r.error.split('\n').pop().slice(0, 80)); b.disabled = false; b.innerHTML = '<span>Add</span>'; return; }
      toast('Marketplace added'); plugCache = null; openPlugins('browse');
    };
  }
  async function renderSkills(box) {
    const list = await window.api.rlSkills().catch(() => []);
    if (!$('sm-plug-body')) return;
    if (skillView) { const v = list.find((x) => x.file === skillView) || { file: skillView, name: skillView.split(/[\\/]/).slice(-2, -1)[0], dir: skillView.replace(/[\\/][^\\/]+$/, '') }; skillView = null; return showSkill(box, v); }
    const yours = list.filter((x) => x.source === 'yours'), fromPlug = list.filter((x) => x.source !== 'yours');
    const row = (x) => '<div class="sm-plug-row" data-file="' + esc(x.file) + '" data-dir="' + esc(x.dir) + '" data-name="' + esc(x.name) + '"><div class="txt"><b>/' + esc(x.name) + '</b>' + (x.plugin ? '<i>from ' + esc(x.plugin) + '</i>' : '') + '<small>' + esc(x.description || 'No description') + '</small></div><div class="acts">'
      + '<button class="sm-plug-btn ghost" data-a="view" title="Read this skill"><span>View</span></button>'
      + '<button class="sm-plug-btn ghost" data-a="use" title="Put /' + esc(x.name) + ' in the message box"><span>Use</span></button>'
      + '<button class="sm-plug-btn ghost" data-a="edit" title="Open SKILL.md">' + ICO.edit + '</button>'
      + '<button class="sm-plug-btn ghost" data-a="folder" title="Open folder">' + ICO.open + '</button></div></div>';
    box.innerHTML = '<div class="sm-plug-new"><input id="sm-skill-name" placeholder="new-skill-name" spellcheck="false"><button class="sm-plug-btn" id="sm-skill-add">' + ICO.plusS + '<span>New skill</span></button></div>'
      + '<div class="sm-plug-g">Your skills · ' + yours.length + '</div>' + (yours.length ? yours.map(row).join('') : '<div class="sm-empty">No skills of your own yet.</div>')
      + (fromPlug.length ? '<div class="sm-plug-g">From plugins · ' + fromPlug.length + '</div>' + fromPlug.map(row).join('') : '');
    box.onclick = async (e) => {
      if (e.target.closest('#sm-skill-add')) {
        const r = await window.api.rlSkillNew($('sm-skill-name').value).catch((er) => ({ error: String(er) }));
        if (r.error) { toast(r.error); return; }
        kitSkills = null; toast('Skill created'); window.api.rlOpenFile(r.file); openPlugins('skills'); return;
      }
      const b = e.target.closest('[data-a]'); if (!b) return; const r = b.closest('.sm-plug-row');
      if (b.dataset.a === 'view') return showSkill(box, list.find((x) => x.file === r.dataset.file));
      if (b.dataset.a === 'edit') { const sk = list.find((y) => y.file === r.dataset.file); const t = await window.api.rlReadSkill(sk.file).catch(() => ({})); if (t.error) { toast(t.error); return; } return editSkill(box, sk, t.text); }
      if (b.dataset.a === 'folder') window.api.openPath(r.dataset.dir);
      if (b.dataset.a === 'use') {
        const t = document.querySelector('#cl-composer textarea');
        if (!t || !g('activeSessionId')) { toast('Open a session first'); return; }
        closeSheet(); t.value = '/' + r.dataset.name + ' ' + t.value; t.dispatchEvent(new Event('input', { bubbles: true })); t.focus(); t.setSelectionRange(t.value.length, t.value.length);
      }
    };
  }
  // Settings window: drag the bottom-right corner to resize; the size is remembered
  function sheetResize(sh) {
    const fit = (w, h) => [Math.round(Math.max(640, Math.min(w, innerWidth - 24))), Math.round(Math.max(420, Math.min(h, innerHeight - 24)))];
    const set = (w, h) => { const [a, b] = fit(w, h); sh.style.width = a + 'px'; sh.style.height = b + 'px'; return [a, b]; };
    try { const s = JSON.parse(localStorage.smSheet || 'null'); if (s) set(s[0], s[1]); } catch {}
    sh.querySelector('.s-grip').addEventListener('pointerdown', (e) => {
      e.preventDefault(); const g0 = e.currentTarget; g0.setPointerCapture(e.pointerId);
      const r = sh.getBoundingClientRect(), x0 = e.clientX, y0 = e.clientY; let last = [r.width, r.height];
      sh.classList.add('sizing');
      const mv = (ev) => { last = set(r.width + (ev.clientX - x0) * 2, r.height + (ev.clientY - y0) * 2); }; // centred, so it grows both ways
      const up = () => { g0.removeEventListener('pointermove', mv); sh.classList.remove('sizing'); localStorage.smSheet = JSON.stringify(last); };
      g0.addEventListener('pointermove', mv); g0.addEventListener('pointerup', up, { once: true }); g0.addEventListener('pointercancel', up, { once: true });
    });
    addEventListener('resize', () => { if (sh.style.width) set(parseFloat(sh.style.width), parseFloat(sh.style.height)); });
  }

  // read a skill inside Relay: its name, what it's for, then the instructions Claude follows
  let skillView = null;
  async function showSkill(box, x) {
    if (!x) return;
    const r = await window.api.rlReadSkill(x.file).catch((er) => ({ error: String(er) }));
    let body = r.text || '', fm = '';
    const m = body.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n?/); if (m) { fm = m[1]; body = body.slice(m[0].length); }
    const get = (k) => { const y = fm.match(new RegExp('^' + k + ':\\s*(.*)$', 'm')); return y ? y[1].trim().replace(/^["']|["']$/g, '') : ''; };
    const desc = x.description || get('description');
    box.innerHTML = '<div class="sm-skill-view"><div class="sk-top"><button class="sm-plug-btn ghost" data-a="back">' + ICO.back + '<span>All skills</span></button><div class="sk-acts">'
      + '<button class="sm-plug-btn" data-a="use"><span>Use</span></button>'
      + (r.error ? '' : '<button class="sm-plug-btn ghost" data-a="edit" title="Edit this skill">' + ICO.edit + '<span>Edit</span></button>')
      + '<button class="sm-plug-btn ghost" data-a="folder" title="Open folder">' + ICO.open + '</button></div></div>'
      + '<h2>/' + esc(x.name || get('name')) + '</h2>' + (x.plugin ? '<i class="sk-from">from ' + esc(x.plugin) + '</i>' : '')
      + (desc ? '<p class="sk-desc">' + esc(desc) + '</p>' : '')
      + (r.error ? '<div class="sm-empty">' + esc(r.error) + '</div>' : '<section class="sm-doc">' + md(body.replace(/^ *(-{3,}|\*{3,}|_{3,}) *$/gm, '')) + '</section>') + '</div>';
    box.scrollTop = 0;
    box.onclick = (e) => {
      const b = e.target.closest('[data-a]'); if (!b) return;
      if (b.dataset.a === 'back') return renderSkills(box);
      if (b.dataset.a === 'edit') return editSkill(box, x, r.text);
      if (b.dataset.a === 'folder') window.api.openPath(x.dir);
      if (b.dataset.a === 'use') {
        const t = document.querySelector('#cl-composer textarea');
        if (!t || !g('activeSessionId')) { toast('Open a session first'); return; }
        closeSheet(); t.value = '/' + x.name + ' ' + t.value; t.dispatchEvent(new Event('input', { bubbles: true })); t.focus(); t.setSelectionRange(t.value.length, t.value.length);
      }
    };
  }
  // edit SKILL.md in place: the whole file (name and description at the top), saved with Save or Ctrl+S
  function editSkill(box, x, text) {
    box.innerHTML = '<div class="sm-skill-view editing"><div class="sk-top"><button class="sm-plug-btn ghost" data-a="cancel">' + ICO.back + '<span>Back</span></button><div class="sk-acts">'
      + '<span class="sk-state"></span><button class="sm-plug-btn ghost" data-a="ext" title="Open in your own editor">' + ICO.open + '</button><button class="sm-plug-btn" data-a="save" disabled><span>Save</span></button></div></div>'
      + '<h2>/' + esc(x.name) + '</h2><p class="sk-desc">The name and description at the top tell Claude when to use this skill. Everything after them is what it follows.</p>'
      + '<textarea class="sk-edit" spellcheck="false"></textarea></div>';
    const ta = box.querySelector('textarea'), sv = box.querySelector('[data-a=save]'), st = box.querySelector('.sk-state');
    ta.value = text || ''; let saved = ta.value;
    const fit = () => { ta.style.height = 'auto'; ta.style.height = Math.max(320, ta.scrollHeight + 4) + 'px'; };
    fit(); ta.focus(); ta.setSelectionRange(0, 0); box.scrollTop = 0;
    ta.addEventListener('input', () => { sv.disabled = ta.value === saved; st.textContent = ta.value === saved ? '' : 'Unsaved'; fit(); });
    ta.addEventListener('keydown', (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); save(); }
      if (e.key === 'Tab' && !e.shiftKey) { e.preventDefault(); ta.setRangeText('  ', ta.selectionStart, ta.selectionEnd, 'end'); ta.dispatchEvent(new Event('input')); }
    });
    async function save() {
      if (ta.value === saved) return;
      const r = await window.api.rlWriteSkill(x.file, ta.value).catch((er) => ({ error: String(er) }));
      if (r && r.error) { st.textContent = r.error; return; }
      saved = ta.value; sv.disabled = true; st.textContent = 'Saved'; kitSkills = null;
    }
    box.onclick = (e) => {
      const b = e.target.closest('[data-a]'); if (!b) return;
      if (b.dataset.a === 'save') save();
      if (b.dataset.a === 'ext') window.api.rlOpenFile(x.file);
      if (b.dataset.a === 'cancel') { if (ta.value !== saved && !b.dataset.sure) { b.dataset.sure = 1; st.textContent = 'Unsaved \u2014 press Back again to discard'; return; } showSkill(box, x); }
    };
  }
  function openSkillView(file) { skillView = file; openPlugins('skills'); }
  async function renderCmds(box) {
    const list = await window.api.rlCmds(null).catch(() => []);
    if (!$('sm-plug-body')) return;
    const cmds = list.filter((x) => x.kind === 'command'), agents = list.filter((x) => x.kind === 'agent');
    const row = (x) => '<div class="sm-plug-row" data-file="' + esc(x.file) + '" data-name="' + esc(x.name) + '" data-kind="' + x.kind + '"><div class="txt"><b>' + (x.kind === 'command' ? '/' : '') + esc(x.name) + '</b>' + (x.plugin ? '<i>from ' + esc(x.plugin) + '</i>' : '') + '<small>' + esc(x.description || 'No description') + '</small></div><div class="acts">'
      + '<button class="sm-plug-btn ghost" data-a="use" title="Add to the message box"><span>Use</span></button>'
      + '<button class="sm-plug-btn ghost" data-a="edit" title="Open the file">' + ICO.edit + '</button></div></div>';
    box.innerHTML = '<div class="sm-plug-new"><input id="sm-cmd-name" placeholder="new-name" spellcheck="false"><button class="sm-plug-btn" data-new="command">' + ICO.plusS + '<span>New command</span></button><button class="sm-plug-btn" data-new="agent">' + ICO.plusS + '<span>New agent</span></button></div>'
      + '<div class="sm-plug-g">Commands · ' + cmds.length + '</div>' + (cmds.length ? cmds.map(row).join('') : '<div class="sm-empty">No custom commands yet. A command is a saved prompt you run with /name.</div>')
      + '<div class="sm-plug-g">Agents · ' + agents.length + '</div>' + (agents.length ? agents.map(row).join('') : '<div class="sm-empty">No agents yet. An agent is a specialist Claude can hand work to.</div>');
    box.onclick = async (e) => {
      const nb = e.target.closest('[data-new]');
      if (nb) {
        const r = await window.api.rlCmdNew(nb.dataset.new, $('sm-cmd-name').value).catch((er) => ({ error: String(er) }));
        if (r.error) { toast(r.error); return; }
        kitCmds = null; toast(nb.dataset.new === 'agent' ? 'Agent created' : 'Command created'); window.api.rlOpenFile(r.file); openPlugins('cmds'); return;
      }
      const b = e.target.closest('[data-a]'); if (!b) return; const r = b.closest('.sm-plug-row');
      if (b.dataset.a === 'edit') window.api.rlOpenFile(r.dataset.file);
      if (b.dataset.a === 'use') {
        const t = document.querySelector('#cl-composer textarea');
        if (!t || !g('activeSessionId')) { toast('Open a session first'); return; }
        closeSheet();
        t.value = r.dataset.kind === 'agent' ? (t.value ? t.value + ' ' : '') + 'Use the ' + r.dataset.name + ' agent to ' : '/' + r.dataset.name + ' ' + t.value;
        t.dispatchEvent(new Event('input', { bubbles: true })); t.focus(); t.setSelectionRange(t.value.length, t.value.length);
      }
    };
  }
  // ---- MCPs tab: servers with health, add, remove, sign in
  const SCOPE_NAME = { user: 'All sessions', local: 'This folder', project: 'Folder .mcp.json' };
  let mcpHealth = { dir: null, at: 0, list: null };
  async function openMcps() {
    const sid = g('activeSessionId'), sx = sid ? findSession(sid) : null, dir = sx ? (sx.s.projectPath || sx.p.projectPath) : '';
    const conf = await window.api.rlMcps(dir || null).catch(() => []);
    const fresh = mcpHealth.dir === dir && Date.now() - mcpHealth.at < 120000 && mcpHealth.list;
    const health = fresh ? mcpHealth.list : null;
    const names = [...new Set(conf.map((x) => x.name).concat(health ? health.map((x) => x.name) : []))];
    const rowHtml = (n) => {
      const c = conf.find((x) => x.name === n), h = health && health.find((x) => x.name === n);
      const src = c ? SCOPE_NAME[c.scope] : /^claude\.ai /.test(n) ? 'claude.ai connector' : 'From a plugin';
      const st = !health ? '<span class="sm-mcp-st wait">Checking…</span>' : h ? '<span class="sm-mcp-st ' + (h.ok ? 'ok' : /auth|sign|login/i.test(h.status) ? 'auth' : 'bad') + '"' + (h.detail ? ' title="' + esc(h.detail) + '"' : '') + '>' + esc(h.status) + '</span>' : '<span class="sm-mcp-st">Not checked</span>';
      const needsAuth = h && !h.ok && /auth|sign|login/i.test(h.status);
      return '<div class="sm-plug-row" data-n="' + esc(n) + '" data-scope="' + (c ? c.scope : '') + '"><div class="txt"><b>' + esc(n) + '</b><i>' + esc(src) + '</i><small>' + esc(h ? h.target : c ? c.type : '') + '</small></div><div class="acts">' + st
        + (needsAuth ? '<button class="sm-plug-btn" data-a="auth"><span>Sign in</span></button>' : '')
        + (c ? '<button class="sm-plug-btn ghost" data-a="del" title="Remove server">' + ICO.trash + '</button>' : '') + '</div></div>';
    };
    sheet('MCPs', 'Tools Claude can connect to', '<div class="sm-plug"><div class="sm-plug-top"><span class="note">' + (dir ? 'Showing servers for sessions in ' + esc(dir) + '.' : 'Open a session to also see servers for its folder.') + ' Changes apply to sessions you start or resume afterwards.</span></div>'
      + '<div class="sm-mcp-new"><input id="sm-mc-n" placeholder="name" spellcheck="false"><input id="sm-mc-v" placeholder="Command (npx some-mcp) or URL (https://…)" spellcheck="false"><input id="sm-mc-e" placeholder="Env: KEY=value; KEY2=value (optional)" spellcheck="false">'
      + '<div class="sm-seg" id="sm-mc-s"><button data-v="user" class="on">All sessions</button><button data-v="local"' + (dir ? '' : ' disabled') + '>This folder</button></div><button class="sm-plug-btn" id="sm-mc-add">' + ICO.plusS + '<span>Add</span></button></div>'
      + '<div class="sm-plug-body">' + (names.length ? names.map(rowHtml).join('') : '<div class="sm-empty">No MCP servers yet. A server gives Claude new tools, like a database, a browser or an app.</div>') + '</div></div>', (body) => {
      let scope = 'user';
      body.querySelector('#sm-mc-s').addEventListener('click', (e) => { const b = e.target.closest('[data-v]'); if (!b || b.disabled) return; scope = b.dataset.v; body.querySelectorAll('#sm-mc-s button').forEach((x) => x.classList.toggle('on', x === b)); });
      body.querySelector('#sm-mc-add').addEventListener('click', async (e) => {
        const btn = e.currentTarget; btn.disabled = true; btn.querySelector('span').textContent = 'Adding…';
        const r = await window.api.rlMcpAdd(dir || null, { name: $('sm-mc-n').value, value: $('sm-mc-v').value, env: $('sm-mc-e').value, scope }).catch((er) => ({ error: String(er) }));
        if (r.error) { toast(r.error); btn.disabled = false; btn.querySelector('span').textContent = 'Add'; return; }
        toast('Server added'); kitMcps = null; mcpHealth.at = 0; openMcps();
      });
      body.addEventListener('click', (e) => {
        const b = e.target.closest('[data-a]'); if (!b) return; const row = b.closest('[data-n]'); const n = row.dataset.n;
        if (b.dataset.a === 'auth') { const id = g('activeSessionId'); if (!id) { toast('Open a session first'); return; } closeSheet(); window.api.sendInput(id, '/mcp'); setTimeout(() => window.api.sendInput(id, '\r'), 120); toast('Pick ' + n + ' in the list to sign in'); if (document.body.classList.contains('sm-term') === false) { const tb = document.querySelector('.sm-tab[data-v=terminal]'); if (tb) tb.click(); } }
        if (b.dataset.a === 'del') menu(b, [{ head: 'Remove ' + n + '?' }, { icon: 'x', label: 'Cancel', run: () => {} }, { icon: 'trash', danger: true, label: 'Remove', run: async () => {
          const r = await window.api.rlMcpRemove(dir || null, n, row.dataset.scope).catch((er) => ({ error: String(er) }));
          if (r.error) { toast(r.error); return; } toast('Server removed'); kitMcps = null; mcpHealth.at = 0; openMcps(); } }], 'below');
      });
    });
    if (!fresh) {
      const want = dir; const r = await window.api.rlMcpList(dir || null).catch(() => ({ error: 'failed' }));
      if (!r.error) { mcpHealth = { dir: want, at: Date.now(), list: r.list }; const tab = document.querySelector('#sm-s-tabs button.on, #sm-s-tabs button[aria-selected=true]'); if ($('sm-mc-add') && $('sm-veil').classList.contains('on') && (!tab || /mcp/i.test(tab.innerText))) openMcps(); }
    }
  }
  // ---- Hooks tab
  const HOOK_EVENTS = [
    ['PreToolUse', 'Before a tool runs', true], ['PostToolUse', 'After a tool runs', true], ['UserPromptSubmit', 'When you send a message', false],
    ['Stop', 'When Claude finishes replying', false], ['SubagentStop', 'When an agent finishes', false], ['Notification', 'When Claude needs you', false],
    ['SessionStart', 'When a session starts', false], ['SessionEnd', 'When a session ends', false], ['PreCompact', 'Before compacting', false],
  ];
  let hookList = [];
  async function openHooks() {
    const r = await window.api.rlHooks().catch((e) => ({ error: String(e) }));
    if (r.error) { sheet('Hooks', 'Commands that run on Claude events', '<div class="sm-empty">' + esc(r.error) + '</div>'); return; }
    hookList = r.list;
    const evName = (ev) => (HOOK_EVENTS.find((x) => x[0] === ev) || [ev, ev])[1];
    const desc = (h) => h.type === 'command' ? h.command : h.type === 'prompt' ? 'Prompt: ' + (h.prompt || '') : (h.type || 'hook');
    const rows = HOOK_EVENTS.map((x) => x[0]).concat([...new Set(hookList.map((x) => x.event))].filter((e) => !HOOK_EVENTS.some((x) => x[0] === e)))
      .map((ev) => { const items = hookList.map((x, i) => [x, i]).filter(([x]) => x.event === ev); if (!items.length) return '';
        return '<div class="sm-plug-g">' + esc(evName(ev)) + ' · ' + esc(ev) + '</div>' + items.map(([x, i]) => '<div class="sm-plug-row' + (x.on ? '' : ' off') + '" data-i="' + i + '"><div class="txt"><b class="mono">' + esc(desc(x.hook)) + '</b>' + (x.matcher ? '<small>Only for: ' + esc(x.matcher) + '</small>' : '<small>' + (/ToolUse$/.test(ev) ? 'Every tool' : 'Always') + '</small>') + '</div><div class="acts">'
          + '<button class="sm-switch' + (x.on ? ' on' : '') + '" data-a="toggle" role="switch" aria-checked="' + x.on + '" title="' + (x.on ? 'Switch off' : 'Switch on') + '"><i></i></button>'
          + '<button class="sm-plug-btn ghost" data-a="del" title="Delete hook">' + ICO.trash + '</button></div></div>').join(''); }).join('');
    const evOpts = HOOK_EVENTS.map(([v, l]) => '<option value="' + v + '">' + esc(l) + '</option>').join('');
    sheet('Hooks', 'Commands that run on Claude events', '<div class="sm-plug"><div class="sm-plug-top"><span class="note">Hooks run on your computer with your permissions, in every session. Changes apply to sessions you start or resume afterwards.' + (r.allOff ? ' All hooks are currently disabled in your settings.' : '') + '</span></div>'
      + '<div class="sm-hook-new"><select id="sm-hk-ev">' + evOpts + '</select><input id="sm-hk-m" placeholder="Tools (e.g. Bash or Edit|Write), blank = all" spellcheck="false"><input id="sm-hk-c" placeholder="Command to run" spellcheck="false"><button class="sm-plug-btn" id="sm-hk-add">' + ICO.plusS + '<span>Add hook</span></button></div>'
      + '<div class="sm-plug-body">' + (rows || '<div class="sm-empty">No hooks yet. A hook runs a command when something happens, for example formatting a file after Claude edits it, or a sound when Claude finishes.</div>') + '</div></div>', (body) => {
      const ev = body.querySelector('#sm-hk-ev'), mt = body.querySelector('#sm-hk-m');
      const sync = () => { const tool = (HOOK_EVENTS.find((x) => x[0] === ev.value) || [])[2]; mt.disabled = !tool; if (!tool) mt.value = ''; };
      ev.addEventListener('change', sync); sync();
      const save = async (next, msg) => { const res = await window.api.rlHooksSave(next).catch((e) => ({ error: String(e) })); if (res.error) { toast(res.error); return; } toast(msg); openHooks(); };
      body.querySelector('#sm-hk-add').addEventListener('click', () => {
        const cmd = body.querySelector('#sm-hk-c').value.trim(); if (!cmd) { toast('Type the command to run'); return; }
        save(hookList.concat([{ event: ev.value, matcher: mt.value.trim(), hook: { type: 'command', command: cmd }, on: true }]), 'Hook added');
      });
      body.addEventListener('click', (e) => {
        const b = e.target.closest('[data-a]'); if (!b) return; const i = +b.closest('[data-i]').dataset.i;
        if (b.dataset.a === 'toggle') save(hookList.map((x, j) => j === i ? Object.assign({}, x, { on: !x.on }) : x), hookList[i].on ? 'Hook switched off' : 'Hook switched on');
        if (b.dataset.a === 'del') menu(b, [{ head: 'Delete this hook?' }, { icon: 'x', label: 'Cancel', run: () => {} }, { icon: 'trash', danger: true, label: 'Delete', run: () => save(hookList.filter((_, j) => j !== i), 'Hook deleted') }], 'below');
      });
    });
  }
  // ------------------------------------------------------------------ updates
  // Relay downloads a new version by itself (checked at start and every 4 hours).
  // Settings shows the state and a button; when a download is ready the top bar
  // shows Update, and one click restarts Relay into the new version.
  const upd = { st: 'idle', v: '', pct: 0, ver: '', confirm: 0 };
  let updAuto = true;   // Settings → Install updates
  if (window.api && window.api.getAppVersion) window.api.getAppVersion().then((v) => { upd.ver = v || ''; paintUpd(); }).catch(() => {});
  if (window.api && window.api.onUpdaterEvent) window.api.onUpdaterEvent((type, d) => {
    d = d || {};
    if (type === 'checking') upd.st = upd.st === 'ready' ? 'ready' : 'checking';
    else if (type === 'update-available') { upd.st = 'downloading'; upd.v = d.version || ''; upd.pct = 0; }
    else if (type === 'download-progress') { upd.st = 'downloading'; upd.pct = Math.round(d.percent || 0); }
    else if (type === 'update-downloaded') { upd.st = 'ready'; upd.v = d.version || upd.v; }
    else if (type === 'update-not-available') { if (upd.st !== 'ready') upd.st = 'latest'; }
    else if (type === 'error') { if (upd.st !== 'ready') upd.st = 'error'; }
    paintUpd();
  });
  function runningCount() { const o = g('openSessions'); let n = 0; if (o) for (const e of o.values()) if (e && !e.closed) n++; return n; }
  function installUpd(btn) {
    const n = runningCount();
    if (n && Date.now() - upd.confirm > 4000) {
      upd.confirm = Date.now();
      toast('Updating restarts Relay and stops ' + n + ' running session' + (n === 1 ? '' : 's') + ' (you can resume them after). Click again to update.');
      return;
    }
    if (btn) { btn.disabled = true; btn.textContent = 'Restarting\u2026'; }
    window.api.updaterInstall();
  }
  async function checkUpd() {
    upd.st = 'checking'; paintUpd();
    try { const r = await window.api.updaterCheck(); if (r && r.dev) { upd.st = 'dev'; paintUpd(); } }
    catch { if (upd.st === 'checking') { upd.st = 'error'; paintUpd(); } }
    setTimeout(() => { if (upd.st === 'checking') { upd.st = 'error'; paintUpd(); } }, 30000);
  }
  function paintUpd() {
    const top = $('sm-upd'); if (top) { top.hidden = upd.st !== 'ready'; if (upd.v) top.title = 'Version ' + upd.v + ' is ready. Click to restart Relay and finish updating.'; }
    const t = $('sm-upd-text'), b = $('sm-upd-go'); if (!t || !b) return;
    const cur = upd.ver ? 'Version ' + upd.ver + '. ' : '';
    const S = {
      idle: [cur + (updAuto ? 'Relay checks for new versions by itself.' : 'Relay doesn\u2019t check for new versions by itself.'), 'Check for updates', false],
      checking: [cur + 'Checking for a new version\u2026', 'Checking\u2026', true],
      latest: [cur + 'You have the latest version.', 'Check again', false],
      downloading: [cur + 'Downloading version ' + upd.v + '\u2026 ' + upd.pct + '%', 'Downloading ' + upd.pct + '%', true],
      ready: [cur + 'Version ' + upd.v + ' is downloaded. Restart Relay to finish updating.', 'Restart and update', false],
      error: [cur + 'Couldn\u2019t check for updates right now.', 'Try again', false],
      dev: [cur + 'Updates work in the installed app, not this development copy.', 'Check for updates', false],
    }[upd.st] || [cur, 'Check for updates', false];
    t.textContent = S[0]; b.textContent = S[1]; b.disabled = S[2];
    b.classList.toggle('on', upd.st === 'ready');
  }

  async function openSettings() {
    const glob = (await window.api.getSetting('global').catch(() => null)) || {};
    updAuto = glob.autoUpdate !== 'off';
    const ui = Object.assign({ openIn: window.__rlShim ? 'split' : 'chat', size: 'm' }, JSON.parse(localStorage.smUi || '{}'));
    const seg = (k, opts, cur) => '<div class="sm-seg" data-k="' + k + '">' + opts.map(([v, l]) => '<button data-v="' + esc(v) + '" class="' + (String(cur || '') === v ? 'on' : '') + '">' + esc(l) + '</button>').join('') + '</div>';
    const opt = (b, s, c) => '<div class="opt"><b>' + b + '</b><small>' + s + '</small>' + c + '</div>';
    sheet('Settings', 'Used for new sessions', '<div class="sm-set">'
      + '<div class="grp">Claude</div>'
      + opt('Model', 'Which Claude new sessions start with.', seg('model', MODELS, glob.model))
      + opt('Effort', 'How hard Claude thinks before answering.', seg('effort', EFFORTS, glob.effort))
      + opt('Permissions', 'What Claude may do without asking first.', seg('permissionMode', MODES, glob.dangerouslySkipPermissions ? 'bypassPermissions' : (glob.permissionMode === 'default' ? '' : glob.permissionMode)))
      + opt('Remote Control', 'Always on lets you pick up every session from the Claude app on your phone. Applies to sessions you start or resume afterwards.', seg('remoteControl', [['', 'Off'], ['on', 'Always on']], glob.remoteControl || ''))
      + '<div class="grp">Reading</div>'
      + opt('Open sessions in', 'Chat reads like a conversation. Terminal shows the raw screen.', seg('openIn', [['chat', 'Chat'], ['terminal', 'Terminal']].concat(window.__rlShim ? [['split', 'Split']] : []), ui.openIn))
      + opt('Text size', 'Size of chat messages.', seg('size', [['s', 'Small'], ['m', 'Medium'], ['l', 'Large']], ui.size))
      + opt('File links', 'What happens when you click a file name in the chat. Folders always open in File Explorer.', seg('fileOpen', [['editor', 'Editor'], ['preview', 'Preview'], ['app', 'Default app']], ui.fileOpen || 'editor'))
      + '<div class="grp">Look</div>'
      + opt('Font style', 'Bold is the sharp, slanted look. Clean is calmer. Or use any font you like.', seg('font', FONTS, fontOf(ui)))
      + '<div class="opt sm-myfont"' + (fontOf(ui) === 'custom' ? '' : ' hidden') + '><b>Your font</b><small>Search the fonts installed on this PC, or load a font file.</small><div class="mf-row"><div class="mf-search">'
        + '<div class="sm-find">' + ICO.find + '<input id="sm-font-name" placeholder="Search installed fonts" autocomplete="off" spellcheck="false" value="' + esc(ui.fontName || '') + '"></div><div class="mf-list" hidden></div></div><button class="sm-plug-btn ghost" id="sm-font-file"><span>Load font file\u2026</span></button></div><div class="mf-now"></div></div>'
      + opt('Session icons', 'What the mark beside each session shows: the status diamond, or the agent it runs on (Claude, Codex, Gemini\u2026).', seg('icons', [['status', 'Status'], ['agent', 'Agent']], ui.icons === 'agent' ? 'agent' : 'status'))
      + opt('Sessions sidebar', 'The session list on the left. Compact keeps a slim strip of session icons. The left title-bar button or Ctrl+B switches Full and Compact.', seg('paneL', [['full', 'Full'], ['mini', 'Compact'], ['hidden', 'Hidden']], window.smPaneGet ? window.smPaneGet('left') : 'full'))
      + opt('Files column', 'Files on the right in the Code view. Compact keeps a slim strip of file actions. The right title-bar button or Ctrl+Alt+B switches Full and Compact.', seg('paneR', [['full', 'Full'], ['mini', 'Compact'], ['hidden', 'Hidden']], window.smPaneGet ? window.smPaneGet('right') : 'full'))
      + opt('Names in chat', 'Show the YOU and CLAUDE labels above messages.', seg('names', [['on', 'Show'], ['off', 'Hide']], ui.names || 'off'))
      + opt('Interface size', '100% looks the same on every screen size. Ctrl + and Ctrl − also work.', seg('scale', SCALES, scalePick(ui.scale)))
      + opt('Mode', 'Dark, dark grey, a softer grey, or light. Match Windows follows your system setting.', seg('mode', [['dark', 'Dark'], ['dgrey', 'Dark grey'], ['grey', 'Grey'], ['light', 'Light'], ['system', 'Match Windows']], ['dgrey', 'grey', 'light', 'system'].includes(ui.mode) ? ui.mode : 'dark'))
      + opt('Colour theme', 'Accent colour used for status, buttons and highlights.', '<div class="sm-seg sm-themes" data-k="theme">' + THEMES.map(([v, l, c]) => '<button data-v="' + v + '" class="' + ((ui.theme || 'lime') === v ? 'on' : '') + '"><i style="background:' + c + '"></i>' + l + '</button>').join('')
        + '<button data-v="custom" class="' + (ui.theme === 'custom' ? 'on' : '') + '" title="Pick any colour"><i class="sm-cust-sw" style="background:' + esc(ui.themeColor || '#b4f02a') + '"></i>Custom</button>'
        + '<input type="color" id="sm-theme-color" tabindex="-1" aria-label="Custom colour" value="' + esc(ui.themeColor || '#b4f02a') + '"></div>')
      + '<div class="grp">Relay</div>'
      + opt('Install updates', 'Automatic downloads new versions in the background and installs them when you close Relay. Manual only updates when you press Check for updates and then Restart and update.', seg('autoUpdate', [['', 'Automatic'], ['off', 'Manual']], glob.autoUpdate === 'off' ? 'off' : ''))
      + '<div class="opt sm-upd-row"><b>Updates</b><small id="sm-upd-text"></small><div class="sm-seg"><button id="sm-upd-go"></button></div></div>'
      + '</div>', (b) => {
        paintUpd();
        const tc = b.querySelector('#sm-theme-color');
        if (tc) tc.addEventListener('input', () => {
          const u = Object.assign(JSON.parse(localStorage.smUi || '{}'), { theme: 'custom', themeColor: tc.value });
          localStorage.smUi = JSON.stringify(u); Object.assign(ui, u); applyUi();
          const sw = b.querySelector('.sm-cust-sw'); if (sw) sw.style.background = tc.value;
          tc.closest('.sm-seg').querySelectorAll('button').forEach((y) => y.classList.toggle('on', y.dataset.v === 'custom'));
          clearTimeout(tc._t); tc._t = setTimeout(() => savedAt(tc.closest('.sm-seg')), 250);
        });
        const ug = b.querySelector('#sm-upd-go'); if (ug) ug.addEventListener('click', () => (upd.st === 'ready' ? installUpd(ug) : checkUpd()));
        myFontNow();
        const fn = b.querySelector('#sm-font-name'), save = (patch) => { const u = Object.assign(JSON.parse(localStorage.smUi || '{}'), patch); localStorage.smUi = JSON.stringify(u); Object.assign(ui, patch); applyUi(); setTimeout(myFontNow, 150); };
        if (fn) {
          const list = b.querySelector('.mf-list');
          const draw = () => {
            const q = fn.value.trim().toLowerCase(), all = installedFonts || [];
            const hits = all.filter((f) => !q || f.toLowerCase().includes(q)).slice(0, 80);
            list.innerHTML = installedFonts === null ? '<div class="mf-empty">Reading your fonts\u2026</div>' : hits.length ? hits.map((f) => '<button type="button" data-f="' + esc(f) + '" style="font-family:&quot;' + esc(f.replace(/["\\]/g, '')) + '&quot;, var(--body)">' + esc(f) + '</button>').join('') : '<div class="mf-empty">No installed font matches.</div>';
            list.hidden = false;
          };
          const open = async () => { if (!installedFonts) { draw(); installedFonts = await listFonts(); } draw(); };
          fn.addEventListener('focus', open); fn.addEventListener('click', open); fn.addEventListener('input', draw);
          fn.addEventListener('keydown', (e) => { if (e.key === 'Escape') { list.hidden = true; e.stopPropagation(); } if (e.key === 'Enter') { const f = list.querySelector('[data-f]'); if (f) f.click(); } });
          list.addEventListener('mousedown', (e) => { const f = e.target.closest('[data-f]'); if (!f) return; e.preventDefault(); fn.value = f.dataset.f; list.hidden = true; fn.blur(); save({ fontName: f.dataset.f }); });
          fn.addEventListener('blur', () => setTimeout(() => { list.hidden = true; if (!fn.value.trim() && JSON.parse(localStorage.smUi || '{}').fontName) save({ fontName: '' }); }, 120));
        }
        const ffb = b.querySelector('#sm-font-file'); if (ffb) ffb.addEventListener('click', async () => {
          const r = await window.api.rlPickFont().catch((er) => ({ error: String(er) })); if (!r) return; if (r.error) { toast(r.error); return; }
          myFontLoaded = false; if (fn) fn.value = ''; save({ fontName: '' });
        });
        b.querySelectorAll('.sm-seg').forEach((grp) => grp.addEventListener('click', async (e) => {
          const x = e.target.closest('button'); if (!x) return;
          grp.querySelectorAll('button').forEach((y) => y.classList.toggle('on', y === x));
          const k = grp.dataset.k, v = x.dataset.v;
          if (k === 'theme' && v === 'custom') openColorPicker(x);
          if (k === 'paneL' || k === 'paneR') { window.smPaneSet(k === 'paneL' ? 'left' : 'right', v); savedAt(grp); return; }
          if (k === 'openIn' || k === 'fileOpen' || k === 'size' || k === 'theme' || k === 'scale' || k === 'font' || k === 'names' || k === 'icons' || k === 'mode') { ui[k] = v; localStorage.smUi = JSON.stringify(ui); applyUi(); savedAt(grp); if (k === 'icons') renderList(true); if (k === 'font') { const mf = document.querySelector('.sm-myfont'); if (mf) mf.hidden = v !== 'custom'; myFontNow(); } return; }
          const cur = (await window.api.getSetting('global').catch(() => null)) || {};
          if (k === 'permissionMode') { cur.permissionMode = v || null; cur.dangerouslySkipPermissions = v === 'bypassPermissions'; } else cur[k] = v;
          await window.api.setSetting('global', cur); savedAt(grp);
          if (k === 'autoUpdate') { updAuto = v !== 'off'; paintUpd(); }
        }));
      });
  }
  // Custom colour picker: Relay's own dark popover (shade square, hue bar, hex, a few starting points)
  function openColorPicker(btn) {
    document.querySelectorAll('.sm-cp').forEach((m) => m.remove());
    const hex2rgb = (h) => { const m = /^#?([0-9a-f]{6})$/i.exec(h || ''); return m ? [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16)) : null; };
    const rgb2hex = (c) => '#' + c.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('');
    const rgb2hsv = ([r, g, b]) => { r /= 255; g /= 255; b /= 255; const mx = Math.max(r, g, b), mn = Math.min(r, g, b), d = mx - mn; let h = 0;
      if (d) h = mx === r ? ((g - b) / d) % 6 : mx === g ? (b - r) / d + 2 : (r - g) / d + 4; return [(h * 60 + 360) % 360, mx ? d / mx : 0, mx]; };
    const hsv2rgb = (h, s, v) => { const f = (n) => { const k = (n + h / 60) % 6; return v - v * s * Math.max(0, Math.min(k, 4 - k, 1)); }; return [f(5), f(3), f(1)].map((x) => x * 255); };
    const start = JSON.parse(localStorage.smUi || '{}').themeColor || '#b4f02a';
    let [H, S, V] = rgb2hsv(hex2rgb(start) || [180, 240, 42]);
    const PRE = ['#b4f02a', '#2ee6a6', '#19c3ff', '#4f7dff', '#9b6bff', '#ff5fa2', '#ff5a4e', '#ff9b2f', '#ffd23f', '#e9e9e4'];
    const m = document.createElement('div'); m.className = 'sm-cp sm-layer'; m.setAttribute('role', 'dialog'); m.setAttribute('aria-label', 'Custom colour');
    m.innerHTML = '<div class="cp-sv"><i></i></div><div class="cp-hue"><i></i></div>'
      + '<div class="cp-row"><span class="cp-now"></span><label class="cp-hexw">#<input class="cp-hex" maxlength="6" spellcheck="false" autocomplete="off" aria-label="Hex colour"></label></div>'
      + '<div class="cp-pre">' + PRE.map((c) => '<button type="button" data-c="' + c + '" style="background:' + c + '" title="' + c + '"></button>').join('') + '</div>';
    document.body.appendChild(m);
    const r = btn.getBoundingClientRect(), w = m.offsetWidth, h = m.offsetHeight;
    m.style.left = Math.round(Math.max(8, Math.min(r.right - w, innerWidth - w - 8))) + 'px';
    m.style.top = Math.round(r.bottom + 8 + h > innerHeight - 8 ? r.top - 8 - h : r.bottom + 8) + 'px';
    const sv = m.querySelector('.cp-sv'), hue = m.querySelector('.cp-hue'), hx = m.querySelector('.cp-hex'), now = m.querySelector('.cp-now');
    let t = 0;
    const commit = (hex) => {
      const u = Object.assign(JSON.parse(localStorage.smUi || '{}'), { theme: 'custom', themeColor: hex });
      localStorage.smUi = JSON.stringify(u); applyUi();
      const sw = document.querySelector('.sm-cust-sw'); if (sw) sw.style.background = hex;
      const grp = btn.closest('.sm-seg'); if (grp) { grp.querySelectorAll('button').forEach((y) => y.classList.toggle('on', y === btn)); clearTimeout(t); t = setTimeout(() => savedAt(grp), 300); }
    };
    const paint = (fromHex) => {
      const hex = rgb2hex(hsv2rgb(H, S, V));
      sv.style.background = 'linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff, hsl(' + H + ',100%,50%))';
      sv.firstChild.style.left = (S * 100) + '%'; sv.firstChild.style.top = ((1 - V) * 100) + '%'; sv.firstChild.style.background = hex;
      hue.firstChild.style.left = (H / 360 * 100) + '%';
      now.style.background = hex; if (!fromHex && document.activeElement !== hx) hx.value = hex.slice(1);
      m.querySelectorAll('.cp-pre button').forEach((b) => b.classList.toggle('on', b.dataset.c === hex));
      commit(hex);
    };
    const drag = (el, fn) => el.addEventListener('pointerdown', (e) => {
      e.preventDefault(); el.setPointerCapture(e.pointerId);
      const mv = (ev) => { const b = el.getBoundingClientRect(); fn(Math.min(1, Math.max(0, (ev.clientX - b.left) / b.width)), Math.min(1, Math.max(0, (ev.clientY - b.top) / b.height))); paint(); };
      mv(e); el.addEventListener('pointermove', mv);
      el.addEventListener('pointerup', () => el.removeEventListener('pointermove', mv), { once: true });
    });
    drag(sv, (x, y) => { S = x; V = 1 - y; });
    drag(hue, (x) => { H = x * 360; });
    hx.addEventListener('input', () => { const c = hex2rgb(hx.value.trim()); if (c) { [H, S, V] = rgb2hsv(c); paint(true); } });
    m.querySelector('.cp-pre').addEventListener('click', (e) => { const b = e.target.closest('[data-c]'); if (!b) return; [H, S, V] = rgb2hsv(hex2rgb(b.dataset.c)); paint(); });
    const close = () => { m.remove(); document.removeEventListener('mousedown', out, true); document.removeEventListener('keydown', key, true); };
    const out = (e) => { if (!m.contains(e.target) && e.target !== btn && !btn.contains(e.target)) close(); };
    const key = (e) => { if (e.key === 'Escape') { e.stopPropagation(); close(); btn.focus(); } };
    setTimeout(() => { document.addEventListener('mousedown', out, true); document.addEventListener('keydown', key, true); }, 0);
    paint(); requestAnimationFrame(() => m.classList.add('on'));
  }
  // Custom accent: any colour, lifted just enough that dark text on accent buttons stays readable.
  function customTheme(hex) {
    let m = /^#?([0-9a-f]{6})$/i.exec(String(hex || '')); if (!m) return THEMES[0];
    let c = [0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16));
    const lum = (x) => { const f = x.map((v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }); return 0.2126 * f[0] + 0.7152 * f[1] + 0.0722 * f[2]; };
    for (let i = 0; i < 20 && lum(c) < 0.28; i++) c = c.map((v) => Math.round(v + (255 - v) * 0.12));
    return ['custom', 'Custom', '#' + c.map((v) => v.toString(16).padStart(2, '0')).join(''), c.join(',')];
  }
  function applyUi() {
    const ui = Object.assign({ openIn: window.__rlShim ? 'split' : 'chat', size: 'm' }, JSON.parse(localStorage.smUi || '{}'));
    const th = ui.theme === 'custom' ? customTheme(ui.themeColor) : THEMES.find((t) => t[0] === (ui.theme || 'lime')) || THEMES[0];
    const mode = ['dgrey', 'grey', 'light', 'system'].includes(ui.mode) ? ui.mode : 'dark';   // an old 'sand' falls back to Dark
    const light = mode === 'light' || (mode === 'system' && matchMedia('(prefers-color-scheme: light)').matches);
    document.documentElement.classList.toggle('light', light);
    document.documentElement.classList.toggle('dgrey', mode === 'dgrey');
    document.documentElement.classList.toggle('grey', mode === 'grey');
    const ac = light ? onLight(th[2]) : { hex: th[2], rgb: th[3], ink: '#0b0d05' };
    document.documentElement.style.setProperty('--accent', ac.hex);
    document.documentElement.style.setProperty('--accent-rgb', ac.rgb);
    document.documentElement.style.setProperty('--ink', ac.ink);
    // the window buttons are drawn by Windows: hand it this mode's title-bar colours
    requestAnimationFrame(() => { try { matchTerminals(true); } catch {} });
    requestAnimationFrame(() => { try { const cs = getComputedStyle(document.documentElement); window.api.setTitlebarColors && window.api.setTitlebarColors({ color: cs.getPropertyValue('--void').trim(), symbolColor: light ? '#16181c' : '#ffffff' }); } catch {} });
    document.documentElement.style.setProperty('--chat-size', { s: '15px', m: '16px', l: '18px' }[ui.size] || '16px');
    applyScale(ui.scale || 'auto');
    document.documentElement.classList.toggle('no-names', ui.names !== 'on'); // hidden unless turned on
    const f = fontOf(ui);
    FONTS.forEach(([v]) => document.documentElement.classList.toggle('ft-' + v, v !== 'hud' && f === v));
    if (f === 'custom') loadMyFont(ui);
  }
  // On a light background bright accents (lime, mono) wash out: darken until text in that colour reads,
  // and put white text on accent fills instead of near-black.
  function onLight(hex) {
    let [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
    const lum = (c) => { const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); }; return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]); };
    for (let k = 0; k < 40 && lum([r, g, b]) > 0.16; k++) { r *= 0.93; g *= 0.93; b *= 0.93; }
    const c = [r, g, b].map(Math.round);
    return { hex: '#' + c.map((v) => v.toString(16).padStart(2, '0')).join(''), rgb: c.join(','), ink: '#ffffff' };
  }
  try { matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => { if (JSON.parse(localStorage.smUi || '{}').mode === 'system') applyUi(); }); } catch {}
  const FONTS = [['hud', 'Bold'], ['clean', 'Clean'], ['custom', 'Your font']];
  const fontOf = (u) => (u.font === 'clean' || u.font === 'custom') ? u.font : (u.font === 'classic' || u.font === 'mono') ? 'clean' : 'hud';
  // Your font: a typed installed-font name wins; otherwise the loaded font file (kept in Relay's data folder)
  let myFontFile = null, myFontLoaded = false;
  async function loadMyFont(u) {
    const root = document.documentElement.style;
    if (u.fontName) { root.setProperty('--my-font', '"' + String(u.fontName).replace(/["\\]/g, '') + '"'); return; }
    if (!myFontLoaded) {
      myFontLoaded = true;
      const r = await window.api.rlCustomFont().catch(() => null); myFontFile = r;
      if (r && r.data) { try { const bin = Uint8Array.from(atob(r.data), (c) => c.charCodeAt(0)); const ff = new FontFace('RelayMyFont', bin.buffer); await ff.load(); document.fonts.add(ff); } catch { myFontFile = null; } }
    }
    root.setProperty('--my-font', myFontFile ? 'RelayMyFont' : "'Geist'");
  }
  // installed font families, for the Your font search (Chromium's local font list)
  let installedFonts = null;
  async function listFonts() {
    try { const fs = await window.queryLocalFonts(); return [...new Set(fs.map((f) => f.family))].filter((f) => !/icons?\b|emoji|symbol|mdl2|assets|wingdings|webdings|marlett|dingbat/i.test(f)).sort((x, y) => x.localeCompare(y)); }
    catch { return []; }
  }
  // a font is installed if text drawn in it differs from the plain fallbacks
  function fontInstalled(name) {
    const c = fontInstalled.c || (fontInstalled.c = document.createElement('canvas').getContext('2d')), t = 'mmmmmmmmmmlli1WQ@#';
    const n = String(name).replace(/["\\]/g, '');
    return ['monospace', 'serif', 'sans-serif'].some((fb) => { c.font = '40px ' + fb; const w0 = c.measureText(t).width; c.font = '40px "' + n + '", ' + fb; return c.measureText(t).width !== w0; });
  }
  function myFontNow() {
    const el = document.querySelector('.sm-myfont .mf-now'); if (!el) return;
    const u = JSON.parse(localStorage.smUi || '{}');
    el.textContent = u.fontName ? 'Using \u201c' + u.fontName + '\u201d' + (((installedFonts || []).includes(u.fontName) || fontInstalled(u.fontName)) ? '' : ' \u2014 not found on this PC, so a fallback is shown') : myFontFile ? 'Using ' + myFontFile.name + ' (from file)' : 'No font chosen yet \u2014 showing Clean until you pick one.';
  }
  // 100% keeps the same proportions on every screen: Relay is laid out for a
  // 2048px-wide screen (in Windows' scaled pixels) and resized to the real width,
  // so it fills a 1080p, 1440p or 4K display the same way. Never below 80%, so
  // small laptop screens stay readable.
  const SCALES = [['0.9', '90%'], ['1', '100%'], ['1.1', '110%'], ['1.25', '125%'], ['1.5', '150%']];
  const scalePick = (v) => (SCALES.some((x) => x[0] === String(v)) ? String(v) : '1');
  function screenFit() {
    // screen.availWidth is in device-independent pixels and does not change with zoom
    return Math.min(1.6, Math.max(0.8, screen.availWidth / 2048));
  }
  function applyScale(v) {
    if (!window.api || !window.api.setZoom) return;
    let f = Math.round(screenFit() * parseFloat(scalePick(v)) * 100) / 100;
    // a small window keeps enough room for the layout: never scale up past ~880 x 600 of space
    const z = window.api.getZoom() || 1, dw = innerWidth * z, dh = innerHeight * z;
    if (f > 1) f = Math.max(1, Math.min(f, Math.floor(Math.min(dw / 880, dh / 600) * 20) / 20));
    if (Math.abs(z - f) > 0.001) window.api.setZoom(f);
  }
  let scaleT = 0;
  addEventListener('resize', () => { clearTimeout(scaleT); scaleT = setTimeout(() => applyScale(scalePick(JSON.parse(localStorage.smUi || '{}').scale)), 150); });

  async function openPlans(sel) {
    const plans = (await window.api.getPlans().catch(() => [])) || [];
    if (!plans.length) { sheet('Plans', 'Plans Claude writes in plan mode', '<div class="sm-empty">No plans yet. When Claude writes a plan in plan mode, it shows up here.</div>'); return; }
    sel = Math.min(sel || 0, plans.length - 1);
    const p = plans[sel], name = p.filename || p.name || p.file || String(p);
    const doc = await window.api.readPlan(name).catch(() => null);
    sheet('Plans', plans.length + ' plans Claude wrote in plan mode', '<div class="sm-split"><nav>' + plans.map((x, i) => '<button data-i="' + i + '" class="' + (i === sel ? 'on' : '') + '"><b>' + esc((x.title || x.filename || x.name || '').replace(/\.md$/, '')) + '</b><i>' + esc(ago(x.modified || x.mtime)) + '</i><small>' + esc(x.filename || '') + '</small></button>').join('') + '</nav><section class="sm-doc">' + md(doc && doc.content) + '</section></div>', (b) => {
      b.querySelector('nav').addEventListener('click', (e) => { const x = e.target.closest('button'); if (x) openPlans(+x.dataset.i); });
    });
  }

  async function openAgent(selPath) {
    const m = (await window.api.getMemories().catch(() => null)) || {};
    const files = [];
    for (const f of (m.global && m.global.files) || []) files.push({ g: 'Everywhere', name: f.filename, path: f.filePath });
    for (const p of m.projects || []) for (const f of p.files || []) files.push({ g: p.shortName || lastSeg(p.projectPath), name: f.filename, path: f.filePath });
    if (!files.length) { sheet('Agent files', 'Standing instructions Claude reads', '<div class="sm-empty">No CLAUDE.md or memory files found.</div>'); return; }
    const cur = files.find((f) => f.path === selPath) || files[0];
    let last = '';
    const nav = files.map((f) => { const h = f.g !== last ? '<div class="g">' + esc(f.g) + '</div>' : ''; last = f.g; return h + '<button data-p="' + esc(f.path) + '" class="' + (f === cur ? 'on' : '') + '"><b>' + esc(f.name) + '</b></button>'; }).join('');
    const rd = window.api.rlReadMd ? await window.api.rlReadMd(cur.path).catch((e) => ({ error: String(e) })) : { ok: true, text: await window.api.readMemory(cur.path).catch(() => '') };
    const body = rd && rd.ok ? rd.text : null;
    sheet('Agent files', 'Standing instructions Claude reads', '<div class="sm-split"><nav>' + nav + '</nav><section><div class="sm-ed-bar"><span class="path" data-path="' + esc(cur.path) + '">' + esc(cur.path) + '</span><button class="sm-lime" id="sm-ed-save" disabled>Save</button></div><textarea class="sm-editor" id="sm-ed" spellcheck="false"></textarea></section></div>', (b) => {
      const ed = b.querySelector('#sm-ed'), sv = b.querySelector('#sm-ed-save'); let saved = typeof body === 'string' ? body : '';
      ed.value = saved;
      if (body === null) { ed.readOnly = true; ed.value = ''; ed.placeholder = 'Couldn’t read this file (' + ((rd && rd.error) || 'unknown error') + '). It is read-only here so nothing gets overwritten.'; sv.disabled = true; }
      ed.addEventListener('input', () => { sv.disabled = ed.readOnly || ed.value === saved; });
      sv.addEventListener('click', async () => { const r = await window.api.saveMemory(cur.path, ed.value).catch((e) => ({ ok: false, error: String(e) })); if (r && r.ok === false) toast('Could not save'); else { saved = ed.value; sv.disabled = true; toast('Saved'); } });
      ed.addEventListener('keydown', (e) => { if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); if (!sv.disabled) sv.click(); } });
      b.querySelector('nav').addEventListener('click', (e) => { const x = e.target.closest('button'); if (x) openAgent(x.dataset.p); });
    });
  }

  function openStats() {
    const all = (g('cachedProjects') || []).flatMap((p) => (p.sessions || []).map((s) => ({ s, p })));
    const day = (t) => { const d = new Date(t); d.setHours(0, 0, 0, 0); return +d; };
    const today = day(Date.now()), days = [];
    for (let i = 13; i >= 0; i--) days.push(today - i * 86400000);
    const per = days.map((d) => all.filter((x) => day(Date.parse(x.s.modified || x.s.created) || 0) === d).length);
    const max = Math.max(1, ...per);
    const msgs = all.reduce((n, x) => n + (x.s.messageCount || 0), 0);
    const recent = all.filter((x) => (Date.parse(x.s.modified || x.s.created) || 0) >= days[0]);
    const tops = new Map(); for (const x of recent) { const k = lastSeg(x.p.projectPath); tops.set(k, (tops.get(k) || 0) + (x.s.messageCount || 1)); }
    const top = [...tops].sort((a, b) => b[1] - a[1]).slice(0, 6), tmax = top.length ? top[0][1] : 1;
    const names = days.map((d, i) => i === 13 ? 'Today' : 'SMTWTFS'[new Date(d).getDay()]);
    sheet('Stats', 'Last 14 days', '<div class="sm-stats">'
      + '<div class="sm-tiles"><div class="sm-tile"><small>Sessions</small><b>' + all.length + '</b></div><div class="sm-tile"><small>Messages</small><b>' + msgs.toLocaleString() + '</b></div><div class="sm-tile"><small>Active last 14 days</small><b>' + recent.length + '</b></div><div class="sm-tile"><small>Today</small><b>' + per[13] + '</b></div></div>'
      + '<div class="sm-chart"><h3>Sessions active per day</h3><div class="sm-bars">' + per.map((v) => '<i style="height:' + Math.round(v / max * 100) + '%" data-v="' + v + '"></i>').join('') + '</div><div class="sm-days">' + names.map((n) => '<span>' + n + '</span>').join('') + '</div></div>'
      + '<div class="sm-tops"><h3>Busiest folders (messages)</h3>' + (top.length ? top.map(([n, v]) => '<div class="t"><span>' + esc(n) + '</span><span class="bar"><i style="width:' + Math.round(v / tmax * 100) + '%"></i></span><b>' + v.toLocaleString() + '</b></div>').join('') : '<div class="sm-empty">Nothing in the last 14 days.</div>') + '</div>'
      + '</div>');
  }

  // ------------------------------------------------------------------ wiring
  function wire() {
    const list = $('sm-list');
    list.addEventListener('click', (e) => {
      const fm = e.target.closest('[data-fmenu]'); if (fm) { e.stopPropagation(); folderMenu(fm, fm.dataset.fmenu); return; }
      const add = e.target.closest('[data-new]'); if (add) { e.stopPropagation(); newIn(add.dataset.new); return; }
      const more = e.target.closest('[data-more]'); if (more) { prefs.expanded[more.dataset.more] = 1; savePrefs(); renderList(true); return; }
      const less = e.target.closest('[data-less]'); if (less) { delete prefs.expanded[less.dataset.less]; savePrefs(); renderList(true); return; }
      const b = e.target.closest('.acts button'); if (b) { e.stopPropagation(); act(b.closest('.sm-row').dataset.id, b.dataset.act); return; }
      const h = e.target.closest('.sm-sec-h'); if (h) { const k = h.parentElement.dataset.key; prefs.closed[k] = !prefs.closed[k]; savePrefs(); renderList(true); return; }
      const r = e.target.closest('.sm-row'); if (r) openId(r.dataset.id);
    });
    list.addEventListener('contextmenu', (e) => {
      const row = e.target.closest('.sm-row');
      if (row && row.dataset.id) { e.preventDefault(); sessionMenu(row, row.dataset.id); return; }
      const h = e.target.closest('.sm-sec-h'); if (!h) return;
      const k = h.parentElement.dataset.key; if (!k || k[0] === '_') return;
      e.preventDefault(); folderMenu(h, k);
    });
    let dragId = null;
    // A session drag carries its id under Relay's own type only, so dropping it on the chat, the
    // message box or a terminal does nothing (plain text would be typed in there).
    const endDrag = () => {
      const had = !!dragId; dragId = null; sessionDrag = false;
      document.body.classList.remove('sm-dragging'); list.querySelectorAll('.dragging, .drop').forEach((n) => n.classList.remove('dragging', 'drop'));
      if (had) renderList(true);   // catch up on anything that changed while the list was held still
    };
    list.addEventListener('dragstart', (e) => {
      const r = e.target.closest('.sm-row'); if (!r || !r.dataset.id) { e.preventDefault(); return; }
      dragId = r.dataset.id; sessionDrag = true; e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('application/x-relay-session', dragId);
      r.classList.add('dragging'); document.body.classList.add('sm-dragging');
    });
    // The row can be redrawn or scrolled away mid-drag; the end event then never reaches the list,
    // so listen on the whole window, and drop anything left over on the next press.
    window.addEventListener('dragend', endDrag, true);
    window.addEventListener('drop', (e) => { if (dragId && !e.target.closest('#sm-list')) { e.preventDefault(); setTimeout(endDrag, 0); } }, true);
    window.addEventListener('dragover', (e) => { if (dragId && !e.target.closest('#sm-list')) e.dataTransfer.dropEffect = 'none'; }, true);
    window.addEventListener('pointerdown', () => { if (dragId) endDrag(); }, true);
    const target = (e) => { const sec = e.target.closest('.sm-sec'); return sec && sec.dataset.key && sec.dataset.key[0] !== '_' ? sec : null; };
    list.addEventListener('dragover', (e) => {
      if (!dragId) return; const sec = target(e);
      list.querySelectorAll('.sm-sec.drop').forEach((n) => { if (n !== sec) n.classList.remove('drop'); });
      if (!sec) return; e.preventDefault(); e.dataTransfer.dropEffect = 'move'; sec.classList.add('drop');
    });
    list.addEventListener('drop', (e) => {
      const sec = target(e); if (!dragId || !sec) return; e.preventDefault();
      const x = findSession(dragId); if (!x) { endDrag(); return; }
      const home = x.p.projectPath || x.s.projectPath, to = sec.dataset.key;
      const id = dragId; endDrag();
      if (to === home) delete prefs.moved[id]; else prefs.moved[id] = to;
      savePrefs(); renderList(true);
      toast(to === home ? 'Back in ' + lastSeg(home) : 'Moved to ' + lastSeg(to));
    });
    $('sm-q').addEventListener('input', (e) => { query = e.target.value; if (sideMode === 'projects') renderProjects(); else renderList(true); });
    $('sm-mode').addEventListener('click', (e) => { const b = e.target.closest('[data-m]'); if (b && b.dataset.m !== sideMode) { query = ''; $('sm-q').value = ''; setSideMode(b.dataset.m); } });
    $('sm-plist').addEventListener('click', (e) => {
      if (e.target.closest('.sm-pnew')) { newProject(); return; }
      const r = e.target.closest('[data-pid]'); if (!r) return;
      openProj(r.dataset.pid);
    });
    $('sm-plist').addEventListener('contextmenu', (e) => {
      const r = e.target.closest('[data-pid]'); if (!r) return; e.preventDefault();
      const p = projTree.find((x) => x.id === r.dataset.pid); if (p) projMenu(r, p);
    });
    setTimeout(() => setSideMode(sideMode, true), 0);
    $('sm-q').addEventListener('keydown', (e) => {
      if (e.key === 'Escape') { e.target.value = ''; query = ''; renderList(true); e.target.blur(); }
      if (e.key === 'Enter') { const r = list.querySelector('.sm-row'); if (r) openId(r.dataset.id); }
    });
    $('sm-new').addEventListener('click', (e) => { if (sideMode === 'projects') newProject(); else pickFolder(e.currentTarget); });
    setupFileDrop();
    $('sm-gear2').addEventListener('click', () => openSettings());
    $('sm-upd').addEventListener('click', (e) => installUpd(e.currentTarget)); paintUpd();
    wirePower();
    if ($('sm-gear')) $('sm-gear').addEventListener('click', () => openSettings());   // shown when there is no custom title bar (macOS)
    $('sm-bar').addEventListener('click', (e) => {
      const t = e.target.closest('.sm-tab'); if (t) setMode(t.dataset.v);
      if (e.target.closest('#sm-remote')) toggleRemote();
      if (e.target.closest('#sm-stop')) askStop(e.target.closest('#sm-stop'), g('activeSessionId'));
    });
    $('sm-s-close').addEventListener('click', closeSheet);
    $('sm-veil').addEventListener('mousedown', (e) => { if (e.target.id === 'sm-veil') closeSheet(); });
    document.addEventListener('keydown', (e) => {
      if (e.key === 'Escape' && $('sm-veil').classList.contains('on')) { e.stopPropagation(); e.preventDefault(); closeSheet(); return; }
      // Cmd on macOS, Ctrl elsewhere; inside the terminal Ctrl+N stays the terminal's (Claude Code uses it)
      const mod = /Mac/i.test(navigator.platform) ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
      const inTerm = !!(document.activeElement && document.activeElement.closest && document.activeElement.closest('.xterm'));
      if (mod && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'n' && !inTerm) { e.preventDefault(); e.stopPropagation(); pickFolder($('sm-new')); }
      if (mod && !e.altKey && e.key === ',') { e.preventDefault(); openSettings(); }
    }, true);
    // drag to resize the sidebar
    const grip = $('sm-grip');
    grip.addEventListener('pointerdown', (e) => {
      grip.setPointerCapture(e.pointerId); grip.classList.add('drag');
      const move = (ev) => { prefs.width = Math.max(220, Math.min(560, ev.clientX)); document.documentElement.style.setProperty('--sm-side-w', prefs.width + 'px'); };
      const up = () => { grip.classList.remove('drag'); grip.removeEventListener('pointermove', move); grip.removeEventListener('pointerup', up); savePrefs(); window.dispatchEvent(new Event('resize')); };
      grip.addEventListener('pointermove', move); grip.addEventListener('pointerup', up);
    });
    grip.addEventListener('dblclick', () => { prefs.width = 300; document.documentElement.style.setProperty('--sm-side-w', '300px'); savePrefs(); window.dispatchEvent(new Event('resize')); });
    // the default view (Chat or Terminal) is read by the chat each time a session opens, so a change applies at once
    applyUi();
    showSavedMeters(); renderMeters();
    window.addEventListener('focus', () => { if (Date.now() - ((JSON.parse(localStorage.smMeters || '{}') || {}).at || 0) > 20000) renderMeters(); });
    window.dispatchEvent(new Event('resize'));
  }

  let hiddenTicks = 0;
  function tick() {
    if (!build()) return;
    if (document.hidden && (++hiddenTicks % 10)) return; // hidden: refresh every 5 s instead of every 0.5 s
    renderList(false); renderProjects(); renderBar(); renderInfo(); kitWire();
  }
  const start = () => { tick(); setInterval(tick, 500); };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start); else start();
})();

// Videos in the chat: a full-screen button that's always visible (narrow videos hide Chromium's
// own one in the ⋮ menu), and double-click to go full screen.
(() => {
  const fs = (v) => { if (!v) return; if (document.fullscreenElement) document.exitFullscreen().catch(() => {}); else v.requestFullscreen().catch(() => {}); };
  document.addEventListener('click', (e) => { const b = e.target.closest && e.target.closest('.cc-fs'); if (!b) return; e.preventDefault(); e.stopPropagation(); fs(b.parentNode.querySelector('video')); }, true);
  document.addEventListener('dblclick', (e) => { const v = e.target.closest && e.target.closest('.cc-vid video'); if (!v) return; e.preventDefault(); fs(v); }, true);
})();

// Terminals re-measure whenever their box changes size (switching Chat/Terminal, the message
// box appearing, window or sidebar resizes), so they always fill down to the bottom.
(() => {
  const seen = new WeakSet();
  const ro = new ResizeObserver((items) => {
    const os = (() => { try { return eval('openSessions'); } catch { return null; } })();
    const fit = (() => { try { return eval('fitAndScroll'); } catch { return null; } })();
    if (!os || !fit) return;
    for (const it of items) {
      if (!it.contentRect.height || !it.contentRect.width) continue;
      os.forEach((e) => { if (e && e.element === it.target && e.fitAddon && !e.closed) fit(e); });
    }
  });
  const watch = () => document.querySelectorAll('#terminals > .terminal-container').forEach((c) => { if (!seen.has(c)) { seen.add(c); ro.observe(c); } });
  watch();
  new MutationObserver(watch).observe(document.getElementById('terminals') || document.body, { childList: true });
})();
