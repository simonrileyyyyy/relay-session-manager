// rl-files.js: the Files panel on the right of a session.
//
// Shows the session's project folder, marks the files Claude changed in this session,
// shows each change as a diff against the version from before Claude touched it, lets you
// edit and save (Ctrl+S), and put a file back. Originals come from Claude Code's own
// per-session file backups (the ones rewind uses), read in the main process.
(() => {
  'use strict';
  const api = window.api;
  if (!api || !api.rlSessionChanges) return;

  const KEY = 'rlFiles';
  const prefs = Object.assign({ open: false, width: 520, code: false, chatW: 520, treeW: 280 }, (() => { try { return JSON.parse(localStorage.getItem(KEY) || '{}'); } catch { return {}; } })());
  prefs.treeW = Math.max(prefs.treeW || 280, 260);
  const save = () => { try { localStorage.setItem(KEY, JSON.stringify(prefs)); } catch {} };
  const esc = (t) => String(t == null ? '' : t).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const toast = (t) => (window.smToast || (() => {}))(t);

  const I = {
    followOff: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M10.6 5.1A10.4 10.4 0 0 1 12 5c6.4 0 10 7 10 7a17.6 17.6 0 0 1-3.2 4.1M6.6 6.6C3.7 8.4 2 12 2 12s3.6 7 10 7a9.9 9.9 0 0 0 5.4-1.6"/><path d="M9.9 9.9a3 3 0 0 0 4.2 4.2"/><path d="M3 3l18 18"/></svg>',
    follow: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M2 12s3.6-7 10-7 10 7 10 7-3.6 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/></svg>',
    files: '<svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/><path d="M9 13h6M9 17h4"/></svg>',
    back: '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 18l-6-6 6-6"/></svg>',
    x: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>',
    chev: '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6l6 6-6 6"/></svg>',
    dir: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>',
    file: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/></svg>',
    undo: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 14L4 9l5-5"/><path d="M4 9h10a6 6 0 0 1 0 12h-3"/></svg>',
    ext: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6M20 4l-9 9"/><path d="M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>',
    newFile: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M12 11v6M9 14h6"/></svg>',
    newDir: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M12 10v6M9 13h6"/></svg>',
    collapse: '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"/><path d="M8 12h8"/></svg>',
    find: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="M20 20l-3.5-3.5"/></svg>',
    refresh: '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M20 11a8 8 0 1 0-2.3 5.7"/><path d="M20 4v7h-7"/></svg>',
  };

  // ---------------------------------------------------------------- state
  let panel = null, btn = null;
  let sid = null;                 // session shown
  let root = '';                  // its folder
  let changes = [];               // [{ path, rel, kind, canUndo, added, removed }]
  let changeSig = '';
  const tree = { expanded: new Set(['']), cache: new Map(), loading: new Set() };
  let open = null;                // { path, name, mode: 'diff'|'file', view, saved, dirty, kind }
  let pollT = null;
  let tabs = [];                  // open files in the Code view (paths)
  let codeBtn = null;
  let edit = null;                // inline name box: { mode: 'file'|'folder'|'rename', parent, rel, name }
  let query = '', found = null;   // Explorer search
  let git = { repo: false, map: new Map(), dirs: new Map(), branch: '' }, gitAt = 0;
  let lastDir = '';               // folder last clicked, where New file / New folder go
  const ide = () => document.body.classList.contains('rl-code-on');
  const shown = () => document.body.classList.contains('rf-on') || ide();

  const sep = () => (root.includes('\\') ? '\\' : '/');
  const absOf = (rel) => root.replace(/[\\/]+$/, '') + sep() + rel.split('/').join(sep());
  const norm = (p) => String(p || '').replace(/\\/g, '/').toLowerCase();
  const nameOf = (p) => String(p).split(/[\\/]/).pop();
  const activeId = () => { try { return typeof activeSessionId !== 'undefined' ? activeSessionId : null; } catch { return null; } };

  // ---------------------------------------------------------------- build
  function build() {
    const bar = document.getElementById('sm-bar'), area = document.getElementById('terminal-area');
    if (!bar || !area) return false;
    const acts = bar.querySelector('.sm-actions');
    btn = document.createElement('button');
    btn.className = 'sm-hbtn rf-btn'; btn.id = 'sm-files';
    btn.title = 'Files (Ctrl+Shift+E)'; btn.setAttribute('aria-label', 'Files');
    btn.innerHTML = I.files + '<b class="rf-count" hidden></b>';
    const modeTabs = acts && acts.querySelector('.sm-tabs');
    if (modeTabs && modeTabs.nextSibling) acts.insertBefore(btn, modeTabs.nextSibling); else if (acts) acts.appendChild(btn);
    btn.addEventListener('click', () => toggle());
    codeBtn = document.createElement('button');
    codeBtn.className = 'sm-hbtn rc-btn'; codeBtn.id = 'sm-code';
    codeBtn.title = 'Code: files and editor with this chat beside it (Ctrl+Shift+C)'; codeBtn.setAttribute('aria-label', 'Code view');
    codeBtn.innerHTML = '<svg width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"><path d="M8 7l-5 5 5 5M16 7l5 5-5 5M13.5 4l-3 16"/></svg><span>Code</span>';
    btn.parentNode.insertBefore(codeBtn, btn);
    codeBtn.addEventListener('click', () => code());

    panel = document.createElement('aside');
    panel.id = 'rl-files';
    panel.innerHTML = '<div class="rf-grip" title="Drag to resize"></div>'
      + '<div class="rf-head"><button class="rf-ib rf-expand" title="Expand files (Ctrl+Alt+B)" aria-label="Expand files"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M15 6l-6 6 6 6"/></svg></button><button class="rf-ib rf-sess" title="Show sessions (Ctrl+B)" aria-label="Show sessions"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/></svg></button><button class="rf-ib rf-back" hidden title="Back to files" aria-label="Back">' + I.back + '</button>'
      + '<div class="rf-title"><b>Files</b><span class="rf-sub"></span></div>'
      + '<div class="rf-acts"><button class="rf-ib rf-edshow" title="Show the editor" aria-label="Show the editor"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M14 4v16"/></svg></button><button class="rf-ib rf-collapse" title="Make files compact (Ctrl+Alt+B)" aria-label="Make files compact"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6l6 6-6 6"/></svg></button><button class="rf-ib" data-h="file" title="New file" aria-label="New file">' + I.newFile + '</button><button class="rf-ib" data-h="folder" title="New folder" aria-label="New folder">' + I.newDir + '</button>'
      + '<button class="rf-ib" data-h="refresh" title="Refresh" aria-label="Refresh">' + I.refresh + '</button><button class="rf-ib" data-h="collapse" title="Collapse folders" aria-label="Collapse folders">' + I.collapse + '</button><button class="rf-ib rf-follow' + (prefs.follow === false ? '' : ' on') + '" data-h="follow" title="Follow Claude: open each file as it\'s edited" aria-label="Follow Claude" aria-pressed="' + (prefs.follow !== false) + '">' + (prefs.follow === false ? I.followOff : I.follow) + '</button></div>'
      + '<button class="rf-ib rf-close" title="Close (Ctrl+Shift+E)" aria-label="Close">' + I.x + '</button></div>'
      + '<div class="rf-search"><label>' + I.find + '<input type="text" placeholder="Search files and code" spellcheck="false" aria-label="Search files and code"><kbd hidden>Esc</kbd></label>'
      + '</div>'
      + '<div class="rf-list" tabindex="-1"></div>'
      + '<div class="rf-view" hidden><div class="rf-tabs"><div class="rf-tscroll" role="tablist"></div><button class="rf-tmore" hidden title="All open files" aria-label="All open files"><svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg></button><button class="rf-edhide" title="Hide the editor (tabs stay open)" aria-label="Hide the editor"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M14 4v16"/></svg></button></div><div class="rf-tools"></div><div class="rf-ed"></div>'
      + '<div class="rf-blank"><b>Pick a file</b><p>Choose a file in the Explorer. Files Claude changed in this session are marked, and open on their changes.</p></div></div>'
      + '<div class="rf-tgrip" title="Drag to resize"></div><div class="rf-cgrip" title="Drag to resize"></div>';
    area.appendChild(panel);
    panel.querySelector('.rf-close').addEventListener('click', () => toggle(false));
    panel.querySelector('.rf-back').addEventListener('click', () => closeFile());
    panel.querySelector('.rf-sess').addEventListener('click', () => sessions());
    panel.querySelector('.rf-collapse').addEventListener('click', () => window.smPaneSet && window.smPaneSet('right', 'mini'));
    panel.querySelector('.rf-expand').addEventListener('click', () => window.smPaneSet && window.smPaneSet('right', 'full'));
    panel.querySelector('.rf-list').addEventListener('click', onListClick);
    panel.querySelector('.rf-list').addEventListener('contextmenu', onListMenu);
    panel.querySelector('.rf-list').addEventListener('keydown', onListKey);
    panel.querySelector('.rf-acts').addEventListener('click', (e) => {
      const b = e.target.closest('[data-h]'); if (!b) return;
      const h = b.dataset.h;
      if (h === 'file' || h === 'folder') startNew(h, targetDir());
      else if (h === 'refresh') { changeSig = ''; tree.cache.clear(); renderList(true); refresh(true); }
      else if (h === 'collapse') { tree.expanded = new Set(['']); renderList(true); }
      else if (h === 'follow') {
        prefs.follow = prefs.follow === false; save();
        const fb = panel.querySelector('.rf-follow'); fb.classList.toggle('on', prefs.follow); fb.setAttribute('aria-pressed', String(prefs.follow)); fb.innerHTML = prefs.follow ? I.follow : I.followOff; fb.title = prefs.follow ? 'Following Claude: files open as they\'re edited (click to stop)' : 'Follow Claude: open each file as it\'s edited';
        toast(prefs.follow ? 'Following Claude: files open as they\'re edited' : 'Stopped following Claude');
      }
    });
    const si = panel.querySelector('.rf-search input');
    let st = 0;
    si.addEventListener('input', () => { clearTimeout(st); st = setTimeout(() => search(si.value), 140); });
    si.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); si.value = ''; search(''); }
      else if (e.key === 'Enter' || e.key === 'ArrowDown') { const f = panel.querySelector('.rf-list .rf-found, .rf-list .rf-hit'); if (f) { e.preventDefault(); if (e.key === 'Enter') f.click(); else f.focus(); } }
    });
    grip(panel.querySelector('.rf-grip'));
    dragVar(panel.querySelector('.rf-cgrip'), 'chatW', '--rc-chat', 1, 340, () => (document.getElementById('terminal-area').offsetWidth || 1400) - 560);
    dragVar(panel.querySelector('.rf-tgrip'), 'treeW', '--rf-tree', -1, 180, () => Math.max(200, panel.offsetWidth - 360));
    panel.querySelector('.rf-tabs').addEventListener('click', onTabClick);
    const ts = panel.querySelector('.rf-tscroll');
    // the mouse wheel scrolls the tab row sideways
    ts.addEventListener('wheel', (e) => { if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) { ts.scrollLeft += e.deltaY; e.preventDefault(); } }, { passive: false });
    // middle-click closes a tab
    ts.addEventListener('auxclick', (e) => { if (e.button !== 1) return; const t = e.target.closest('[data-tab]'); if (t) { e.preventDefault(); closeTab(t.dataset.tab); } });
    ts.addEventListener('mousedown', (e) => { if (e.button === 1) e.preventDefault(); });
    ts.addEventListener('contextmenu', (e) => {
      const t = e.target.closest('[data-tab]'); if (!t || !window.smMenu) return;
      e.preventDefault(); const p = t.dataset.tab;
      window.smMenu(t, [
        { label: 'Close', icon: 'x', hint: 'Ctrl+W', run: () => closeTab(p) },
        tabs.length > 1 && { label: 'Close others', icon: '', run: () => closeTabs((x) => norm(x) !== norm(p)) },
        tabs.length > 1 && { label: 'Close all', icon: '', run: () => closeTabs(() => true) },
        '-',
        { label: 'Copy path', icon: 'copy', run: () => copy(p) },
        { label: 'Show in File Explorer', icon: 'open', run: () => { const r = relOf(p); if (r != null) api.manageProjectEntry(root, r, 'reveal'); } },
      ], true);
    });
    panel.querySelector('.rf-edhide').addEventListener('click', () => { edOff = true; layout(); });
    panel.querySelector('.rf-edshow').addEventListener('click', () => { edOff = false; layout(); });
    panel.querySelector('.rf-tmore').addEventListener('click', (e) => {
      if (!window.smMenu) return;
      window.smMenu(e.currentTarget, [
        { head: tabs.length + ' open file' + (tabs.length === 1 ? '' : 's') },
        ...tabs.map((p) => ({ label: nameOf(p), icon: open && norm(open.path) === norm(p) ? 'check' : 'file', hint: (relOf(p) || '').replace(/\/?[^/]*$/, ''), run: () => openFile(p) })),
        '-',
        { label: 'Close all', icon: 'x', run: () => closeTabs(() => true) },
      ], true);
    });
    document.documentElement.style.setProperty('--rf-w', prefs.width + 'px');
    document.documentElement.style.setProperty('--rc-chat', prefs.chatW + 'px');
    document.documentElement.style.setProperty('--rf-tree', prefs.treeW + 'px');
    if (prefs.code) code(true, true); else if (prefs.open) toggle(true, true);
    return true;
  }

  function grip(g) {
    g.addEventListener('mousedown', (e) => {
      e.preventDefault();
      const x0 = e.clientX, w0 = panel.offsetWidth;
      document.body.classList.add('rf-resizing');
      const mv = (ev) => {
        const max = Math.max(360, (document.getElementById('terminal-area').offsetWidth || 1200) - 420);
        prefs.width = Math.round(Math.min(max, Math.max(320, w0 + (x0 - ev.clientX))));
        document.documentElement.style.setProperty('--rf-w', prefs.width + 'px');
      };
      const up = () => { document.removeEventListener('mousemove', mv); document.removeEventListener('mouseup', up); document.body.classList.remove('rf-resizing'); save(); window.dispatchEvent(new Event('resize')); };
      document.addEventListener('mousemove', mv); document.addEventListener('mouseup', up);
    });
  }

  // generic drag handle that sets a width variable; dir -1 = dragging left makes it bigger
  function dragVar(g, key, cssVar, dir, min, max) {
    g.addEventListener('mousedown', (e) => {
      e.preventDefault();
      const x0 = e.clientX, w0 = prefs[key];
      document.body.classList.add('rf-resizing');
      const mv = (ev) => { prefs[key] = Math.round(Math.min(max(), Math.max(min, w0 + dir * (ev.clientX - x0)))); document.documentElement.style.setProperty(cssVar, prefs[key] + 'px'); };
      const up = () => { document.removeEventListener('mousemove', mv); document.removeEventListener('mouseup', up); document.body.classList.remove('rf-resizing'); save(); window.dispatchEvent(new Event('resize')); };
      document.addEventListener('mousemove', mv); document.addEventListener('mouseup', up);
    });
  }

  // Code view: Explorer + editor take the main area, the chat stays on the right
  function code(v, quiet) {
    if (!panel) return;
    v = v === undefined ? !ide() : !!v;
    document.body.classList.toggle('rl-code-on', v);
    if (!v) document.body.classList.remove('rc-side');
    codeBtn.classList.toggle('on', v);
    prefs.code = v; if (!quiet) save();
    layout();
    if (v) { tick.last = 0; renderList(); refresh(true); }
    setTimeout(() => window.dispatchEvent(new Event('resize')), 30);
  }

  // which parts show: the side panel switches between list and file; the Code view shows both
  let edOff = false;                                                  // editor folded away by its button, tabs kept
  function layout() {
    if (!panel) return;
    const list = panel.querySelector('.rf-list'), view = panel.querySelector('.rf-view');
    if (ide()) {
      list.hidden = false; view.hidden = false;
      panel.querySelector('.rf-back').hidden = true;
      panel.querySelector('.rf-title b').textContent = root ? nameOf(root.replace(/[\\/]+$/, '')) : 'Files';
      if (!git.repo) panel.querySelector('.rf-sub').textContent = '';
      panel.querySelector('.rf-blank').hidden = !!open;
      panel.querySelector('.rf-tools').hidden = !open;
      const was = document.body.classList.contains('rl-no-file');
      document.body.classList.toggle('rl-no-file', !open || edOff);
      document.body.classList.toggle('rl-ed-off', !!open && edOff);    // hidden on purpose: the Files header offers it back           // no file open: the editor area folds away
      if (was !== (!open || edOff)) setTimeout(() => window.dispatchEvent(new Event('resize')), 30);
    } else {
      list.hidden = !!open; view.hidden = !open;
      panel.querySelector('.rf-back').hidden = !open;
      panel.querySelector('.rf-blank').hidden = true;
      panel.querySelector('.rf-tools').hidden = false;
      panel.querySelector('.rf-title b').textContent = open ? open.name : 'Files';
    }
    renderTabs();
  }

  // the sessions list folds away in the Code view; this brings it back
  function sessions(v) {
    v = v === undefined ? !document.body.classList.contains('rc-side') : !!v;
    document.body.classList.toggle('rc-side', v);
    panel.querySelector('.rf-sess').classList.toggle('on', v);
    setTimeout(() => window.dispatchEvent(new Event('resize')), 30);
  }

  function renderTabs() {
    const t = panel.querySelector('.rf-tscroll');
    panel.querySelector('.rf-tmore').hidden = !ide() || tabs.length < 2;
    if (!ide()) { t.innerHTML = ''; return; }
    t.innerHTML = tabs.map((p) => {
      const c = changes.find((x) => norm(x.path) === norm(p));
      const on = open && norm(open.path) === norm(p);
      return '<div class="rf-tab' + (on ? ' on' : '') + (c ? ' k-' + c.kind : '') + '" data-tab="' + esc(p) + '" title="' + esc(p) + '">'
        + '<span class="rf-name">' + esc(nameOf(p)) + '</span>' + (on && open.dirty ? '<i class="rf-unsaved"></i>' : '')
        + '<button class="rf-tx" data-x="' + esc(p) + '" aria-label="Close">' + I.x + '</button></div>';
    }).join('');
    const on = t.querySelector('.rf-tab.on'); if (on) on.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  }

  function onTabClick(e) {
    const x = e.target.closest('[data-x]');
    if (x) { e.stopPropagation(); closeTab(x.dataset.x); return; }
    const t = e.target.closest('[data-tab]');
    if (t && !(open && norm(open.path) === norm(t.dataset.tab))) openFile(t.dataset.tab);
  }

  function closeTab(p) {
    const i = tabs.findIndex((x) => norm(x) === norm(p)); if (i < 0) return;
    if (open && norm(open.path) === norm(p)) {
      if (open.dirty && !confirmDiscard()) return;
      open.dirty = false;
      tabs.splice(i, 1);
      const next = tabs[Math.min(i, tabs.length - 1)];
      if (next) openFile(next); else { destroyView(); open = null; layout(); renderList(); }
    } else { tabs.splice(i, 1); renderTabs(); }
  }

  function closeTabs(pred) {
    const gone = tabs.filter(pred); if (!gone.length) return;
    if (open && open.dirty && gone.some((x) => norm(x) === norm(open.path)) && !confirmDiscard()) return;
    if (open) open.dirty = false;
    const keep = tabs.filter((x) => !pred(x));
    tabs = keep;
    if (open && gone.some((x) => norm(x) === norm(open.path))) { if (keep.length) openFile(keep[keep.length - 1]); else { destroyView(); open = null; layout(); renderList(); } }
    else renderTabs();
  }

  function toggle(on, quiet) {
    if (!panel) return;
    on = on === undefined ? !document.body.classList.contains('rf-on') : !!on;
    document.body.classList.toggle('rf-on', on);
    btn.classList.toggle('on', on);
    prefs.open = on; if (!quiet) save();
    if (on) { sid = null; tick(); }
    setTimeout(() => window.dispatchEvent(new Event('resize')), 30);   // terminals refit to the new width
  }

  // ---------------------------------------------------------------- data
  async function loadChanges() {
    if (!sid) return;
    const id = sid;
    let r; try { r = await api.rlSessionChanges(id); } catch { return; }
    if (id !== sid || !r) return;
    if (r.cwd && r.cwd !== root) { root = r.cwd; tree.cache.clear(); tree.expanded = new Set(['']); if (ide()) layout(); }
    const files = r.files || [];
    const sig = JSON.stringify(files);
    const count = btn.querySelector('.rf-count');
    count.hidden = !files.length; count.textContent = files.length > 99 ? '99+' : files.length;
    const last = r.last;
    if (!last && !seenEdit.has(id)) seenEdit.set(id, 0);                // no edits yet: Claude's first one counts as new
    if (last && seenEdit.get(id) !== last.n) {
      const first = !seenEdit.has(id); seenEdit.set(id, last.n);
      if (!first) setTimeout(() => follow(last), 0);   // a new edit since this session was opened
    }
    if (sig === changeSig) return false;
    changeSig = sig; changes = files;
    return true;
  }

  // Follow Claude: open the file it just edited, on its changes, scrolled to the edit
  const seenEdit = new Map();
  let typedAt = 0;
  document.addEventListener('keydown', (e) => { if (panel && panel.contains(e.target)) typedAt = Date.now(); }, true);
  async function follow(last) {
    if (prefs.follow === false || edOff || !ide() || !last || !last.path) return;   // editor hidden on purpose: don't pop it open
    if (open && open.dirty) return;                                       // your unsaved edits come first
    if (edit || Date.now() - typedAt < 4000) return;                      // you're typing in the editor, search or a name box
    try {
      const same = open && norm(open.path) === norm(last.path);
      const c = changes.find((x) => norm(x.path) === norm(last.path));
      const mode = c && c.canUndo ? 'diff' : 'file';
      if (!same || open.mode !== mode) await openFile(last.path, false, { mode });
      if (!open || norm(open.path) !== norm(last.path)) return;
      // tab into view
      const tb = panel.querySelector('.rf-tab.on'); if (tb) tb.scrollIntoView({ block: 'nearest', inline: 'nearest' });
      // scroll to the edit
      if (last.snip && open.view) {
        const at = (await waitDoc()).indexOf(last.snip.trim());
        if (at >= 0) { const ln = open.view.state.doc.lineAt(at); goTo(open.view, { line: ln.number, col: 0, len: 0 }); }
      }
    } catch {}
  }
  async function waitDoc() {
    for (let k = 0; k < 10 && open && open.view && !open.view.state.doc.length; k++) await new Promise((r) => setTimeout(r, 60));
    return open && open.view ? open.view.state.doc.toString() : '';
  }

  function loadDir(rel) {
    if (!root || tree.loading.has(rel)) return;
    tree.loading.add(rel);
    const r0 = root;
    api.listProjectDirectory(root, rel).then((res) => {
      if (r0 !== root) return;
      if (rel && res && !res.ok && /ENOENT|no such file|not found/i.test(res.error || '')) {   // the folder is gone: drop it and re-read its parent
        tree.expanded.delete(rel); tree.cache.delete(rel); tree.cache.delete(rel.includes('/') ? rel.replace(/\/[^/]*$/, '') : '');
        return;
      }
      tree.cache.set(rel, res && res.ok ? (res.entries || []) : { error: 'Can\'t open this folder' });
    }).catch(() => {}).finally(() => { tree.loading.delete(rel); if (r0 === root) renderList(); });
  }

  // ---------------------------------------------------------------- list
  function changedSets() {
    const files = new Map(), dirs = new Set();
    const r = norm(root).replace(/\/+$/, '') + '/';
    for (const c of changes) {
      const n = norm(c.path); files.set(n, c);
      if (n.startsWith(r)) { const parts = n.slice(r.length).split('/'); for (let i = 1; i < parts.length; i++) dirs.add(parts.slice(0, i).join('/')); }
    }
    return { files, dirs };
  }

  function delta(c) {
    if (c.kind === 'new') return '<span class="rf-tag new">new</span>' + (c.added ? '<span class="rf-add">+' + c.added + '</span>' : '');
    if (c.kind === 'deleted') return '<span class="rf-tag del">deleted</span>';
    return (c.added != null ? '<span class="rf-add">+' + c.added + '</span><span class="rf-rem">−' + c.removed + '</span>' : '<span class="rf-tag">edited</span>');
  }

  function renderList(force) {
    if (!panel) return;
    if (edit && !force && panel.querySelector('.rf-new input') === document.activeElement) return;   // don't wipe a name being typed
    const list = panel.querySelector('.rf-list');
    const st = list.scrollTop;
    const sub = panel.querySelector('.rf-sub');
    if (!open && !ide()) sub.textContent = root ? nameOf(root.replace(/[\\/]+$/, '')) : '';
    let h = '';
    if (!sid) h = '<p class="rf-empty">Open a session to see its files.</p>';
    else if (query && ide()) {
      if (!found) h = '<p class="rf-none">Searching…</p>';
      else if (!found.names.length && !found.files.length) h = '<p class="rf-none">Nothing matches “' + esc(query) + '”.</p>';
      else {
        if (found.names.length) {
          h += '<p class="rf-count2">Files</p><section class="rf-sec">' + found.names.slice(0, 30).map((r) => {
            const abs = absOf(r), dir = r.includes('/') ? r.replace(/\/[^/]*$/, '') : '';
            return '<button class="rf-row rf-ch rf-found' + (open && norm(open.path) === norm(abs) ? ' on' : '') + '" data-p="' + esc(abs) + '" title="' + esc(r) + '">' + I.file + '<span class="rf-name">' + esc(nameOf(r)) + '</span><span class="rf-dir">' + esc(dir) + '</span></button>';
          }).join('') + '</section>';
        }
        if (found.files.length) {
          const n = found.files.reduce((t, f) => t + f.matches.length, 0);
          h += '<p class="rf-count2">In files · ' + n + (found.more ? '+' : '') + '</p>';
          h += found.files.map((f) => {
            const dir = f.rel.includes('/') ? f.rel.replace(/\/[^/]*$/, '') : '';
            return '<div class="rf-hgrp"><div class="rf-row rf-hfile" title="' + esc(f.rel) + '">' + I.file + '<span class="rf-name">' + esc(nameOf(f.rel)) + '</span><span class="rf-dir">' + esc(dir) + '</span><em>' + f.matches.length + '</em></div>'
              + f.matches.map((m) => '<button class="rf-row rf-hit" data-p="' + esc(f.path) + '" data-l="' + m.line + '" data-c="' + m.col + '" data-n="' + m.len + '"><span class="rf-ln">' + m.line + '</span><span class="rf-snip">' + esc(m.pre.replace(/^\s+/, '')) + '<mark>' + esc(m.hit) + '</mark>' + esc(m.post) + '</span></button>').join('')
              + '</div>';
          }).join('');
        }
      }
    } else {
      const simple = ide();
      const only = simple && changes.length && prefs.view === 'changed';
      if (simple && changes.length) h += '<div class="rf-vsw" role="tablist"><button data-v="all" class="' + (only ? '' : 'on') + '">All files</button><button data-v="changed" title="Files Claude changed in this session" class="' + (only ? 'on' : '') + '">By Claude <em>' + changes.length + '</em></button></div>';
      if (!simple) {
        h += '<section class="rf-sec rf-chsec"><header><span>' + (simple ? 'Claude changed' : 'Changed in this session') + '</span><em>' + changes.length + '</em>'
          + (simple ? '' : '<button class="rf-ib sm" data-a="refresh" title="Refresh">' + I.refresh + '</button>') + '</header>';
      }
      if (!changes.length) h += simple ? '' : '<p class="rf-none">Nothing yet. Files Claude edits will show up here.</p>';
      else if (!simple || only) h += (only ? '<section class="rf-sec rf-chsec">' : '') + changes.map((c) => {
        const dir = c.rel.includes('\\') || c.rel.includes('/') ? c.rel.replace(/[\\/][^\\/]*$/, '') : '';
        return '<button class="rf-row rf-ch k-' + c.kind + (open && norm(open.path) === norm(c.path) ? ' on' : '') + '" data-p="' + esc(c.path) + '" title="' + esc(c.path) + '">'
          + '<i class="rf-dot"></i><span class="rf-name">' + esc(nameOf(c.path)) + '</span><span class="rf-dir">' + esc(dir) + '</span><span class="rf-delta">' + delta(c) + '</span></button>';
      }).join('') + (only ? '</section>' : '');
      if (!simple) h += '</section>';
      if (root && simple && !only) {
        const { files, dirs } = changedSets();
        h += '<section class="rf-sec rf-treesec"><div class="rf-tree">' + treeHtml('', 0, files, dirs) + '</div></section>';
      } else if (root && !simple) {
        const { files, dirs } = changedSets();
        h += '<section class="rf-sec rf-treesec"><header><span>' + esc(nameOf(root.replace(/[\\/]+$/, '')) || 'Folder') + '</span>'
          + '<button class="rf-ib sm" data-a="ext-root" title="Open this folder in Cursor or VS Code">' + I.ext + '</button></header><div class="rf-tree">' + treeHtml('', 0, files, dirs) + '</div></section>';
      }
    }
    list.innerHTML = h;
    list.scrollTop = st;
    const cb = panel.querySelector('[data-h=collapse]');
    if (cb) { const any = [...tree.expanded].some((x) => x !== ''); cb.disabled = !any; cb.title = any ? 'Close all folders' : 'No folders are open'; }
    const ni = list.querySelector('.rf-new input');
    if (ni) {
      ni.focus();
      const dot = edit.mode === 'rename' ? ni.value.lastIndexOf('.') : -1;
      ni.setSelectionRange(0, dot > 0 ? dot : ni.value.length);
      ni.addEventListener('keydown', (e) => {
        e.stopPropagation();
        if (e.key === 'Enter') { e.preventDefault(); commitEdit(ni.value); }
        else if (e.key === 'Escape') { e.preventDefault(); edit = null; renderList(true); list.focus(); }
      });
      ni.addEventListener('blur', () => setTimeout(() => { if (edit && ni.isConnected) { if (ni.value.trim() && ni.value.trim() !== (edit.name || '')) commitEdit(ni.value); else { edit = null; renderList(true); } } }, 80));
    }
  }

  // re-read the folders on screen now and then, so files made or removed elsewhere show up
  let syncAt = 0, syncing = false;
  async function syncTree() {
    if (!root || !ide() || syncing || edit || query || prefs.view === 'changed' && changes.length) return;
    if (Date.now() - syncAt < 3000) return;
    syncAt = Date.now(); syncing = true;
    const r0 = root; let changed = false;
    try {
      for (const rel of ['', ...[...tree.expanded].filter((x) => x)]) {
        if (!tree.cache.has(rel)) continue;
        let res; try { res = await api.listProjectDirectory(root, rel); } catch { continue; }
        if (r0 !== root) return;
        if (!res || !res.ok) { if (rel) { tree.expanded.delete(rel); tree.cache.delete(rel); changed = true; } continue; }
        const sig = (x) => JSON.stringify((Array.isArray(x) ? x : []).map((e) => e.name + ':' + e.type));
        if (sig(res.entries) !== sig(tree.cache.get(rel))) { tree.cache.set(rel, res.entries || []); changed = true; }
      }
    } finally { syncing = false; }
    if (changed) renderList();
  }

  // ---------------------------------------------------------------- git
  const GIT_TIP = { M: 'Modified since your last commit', A: 'Added (staged)', U: 'New, not in git yet', D: 'Deleted', R: 'Renamed', C: 'Conflict' };
  async function loadGit(force) {
    if (!root || !ide()) return false;
    if (!force && Date.now() - gitAt < 3000) return false;
    gitAt = Date.now();
    const r0 = root;
    let r; try { r = await api.rlGitStatus(root); } catch { return false; }
    if (r0 !== root || !r) return false;
    const map = new Map(), dirs = new Map();
    for (const f of r.files || []) {
      const n = norm(f.path); map.set(n, f.code);
      let d = n.replace(/\/[^/]*$/, ''); const top = norm(root).replace(/\/+$/, '');
      while (d.length > top.length && d.startsWith(top)) { if (!dirs.has(d)) dirs.set(d, f.code); d = d.replace(/\/[^/]*$/, ''); }
    }
    const sig = (r.branch || '') + JSON.stringify(r.files || []);
    const changed = sig !== git.sig;
    git = { repo: !!r.repo, map, dirs, branch: r.branch || '', sig };
    const sub = panel.querySelector('.rf-sub');
    if (ide() && sub) sub.innerHTML = git.repo ? '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><circle cx="6" cy="6" r="2.5"/><circle cx="6" cy="18" r="2.5"/><circle cx="18" cy="8" r="2.5"/><path d="M6 8.5v7M18 10.5c0 4-6 3-11.5 5.5"/></svg><span class="rf-br">' + esc(git.branch) + (map.size ? ' · ' : '') + '</span>' + (map.size ? map.size + ' uncommitted' : '') : '';
    if (ide() && sub) sub.title = git.repo ? 'Branch ' + git.branch + (map.size ? ' · ' + map.size + ' file' + (map.size === 1 ? '' : 's') + ' changed since the last commit (by anyone)' : '') : '';
    return changed;
  }

  // ---------------------------------------------------------------- kept changes
  // What you Keep is remembered per session and file: the diff then starts from the kept text,
  // so only newer changes show. Big files are not remembered.
  const KEPT = 'rlKept';
  const keptKey = (p) => sid + '|' + norm(p);
  function keptAll() { try { return JSON.parse(localStorage.getItem(KEPT) || '{}'); } catch { return {}; } }
  function keptGet(p) { const v = keptAll()[keptKey(p)]; return v && typeof v.base === 'string' ? v.base : null; }
  function keptSet(p, base) {
    const all = keptAll(), k = keptKey(p);
    if (base == null) delete all[k];
    else { if (base.length > 400000) return; all[k] = { base, at: Date.now() }; }
    const keys = Object.keys(all).sort((x, y) => all[y].at - all[x].at);
    for (const x of keys.slice(60)) delete all[x];          // keep the 60 most recent
    try { localStorage.setItem(KEPT, JSON.stringify(all)); } catch { try { localStorage.removeItem(KEPT); } catch {} }
  }

  // ---------------------------------------------------------------- explorer actions
  const parentOf = (rel) => (rel.includes('/') ? rel.replace(/\/[^/]*$/, '') : '');
  const relOf = (abs) => { const r = norm(root).replace(/\/+$/, '') + '/', n = norm(abs); return n.startsWith(r) ? abs.replace(/\\/g, '/').slice(r.length) : null; };
  function targetDir() {
    if (lastDir && tree.cache.has(lastDir)) return lastDir;
    if (open) { const r = relOf(open.path); if (r != null) return parentOf(r); }
    return '';
  }
  const newRow = (depth, icon, value) => '<div class="rf-row rf-new" style="--d:' + depth + '">' + icon + '<input type="text" spellcheck="false" value="' + esc(value || '') + '" aria-label="Name"></div>';

  function startNew(kind, parent) {
    if (!root) return;
    if (query) { query = ''; found = null; panel.querySelector('.rf-search input').value = ''; }
    parent = parent || '';
    let p = parent; while (p) { tree.expanded.add(p); p = parentOf(p); }
    tree.expanded.add(parent);
    edit = { mode: kind, parent, name: '' };
    renderList(true);
  }
  function startRename(rel) { if (query) { query = ''; found = null; panel.querySelector('.rf-search input').value = ''; } edit = { mode: 'rename', parent: parentOf(rel), rel, name: nameOf(rel) }; renderList(true); }

  async function commitEdit(value) {
    const e = edit; if (!e) return;
    const name = String(value || '').trim();
    if (!name) { edit = null; renderList(true); return; }
    if (e.mode === 'rename') {
      if (name === e.name) { edit = null; renderList(true); return; }
      const oldAbs = absOf(e.rel);
      const r = await api.manageProjectEntry(root, e.rel, 'rename', name);
      if (!r || !r.ok) { toast((r && r.error) || 'Could not rename it'); return; }
      edit = null; tree.cache.delete(e.parent);
      const newAbs = absOf((e.parent ? e.parent + '/' : '') + name);
      const on = norm(oldAbs);
      tabs = tabs.map((t) => (norm(t) === on ? newAbs : norm(t).startsWith(on + '/') ? newAbs + t.slice(oldAbs.length) : t));
      if (open && (norm(open.path) === on || norm(open.path).startsWith(on + '/'))) { const np = newAbs + open.path.slice(oldAbs.length); open.dirty = false; openFile(np); }
      renderList(true); toast('Renamed to ' + name);
      return;
    }
    const r = await api.rlNewEntry(root, e.parent, name, e.mode);
    if (!r || !r.ok) { toast((r && r.error) || 'Could not create it'); return; }
    edit = null; tree.cache.delete(e.parent);
    if (e.mode === 'folder') { tree.expanded.add(r.rel); lastDir = r.rel; }
    renderList(true);
    if (e.mode === 'file') openFile(r.path);
  }

  function askDelete(row, rel, isDir) {
    const name = nameOf(rel);
    window.smMenu(row, [
      { head: 'Move “' + name + '” to the Recycle Bin?' },
      { label: 'Move to Recycle Bin', icon: 'trash', danger: true, run: async () => {
        const abs = absOf(rel);
        const r = await api.rlTrashEntry(root, rel);
        if (!r || !r.ok) { toast((r && r.error) || 'Could not delete it'); return; }
        tree.cache.delete(parentOf(rel));
        const on = norm(abs);
        for (const t of tabs.slice()) if (norm(t) === on || norm(t).startsWith(on + '/')) { if (open && norm(open.path) === norm(t)) open.dirty = false; closeTab(t); }
        if (query) search(query, true);
        renderList(true); toast(name + ' moved to the Recycle Bin' + (isDir ? ' with everything in it' : ''));
      } },
      { label: 'Cancel', icon: 'x', run: () => {} },
    ], true);
  }

  function copy(t) { try { navigator.clipboard.writeText(t); toast('Copied'); } catch { toast('Could not copy'); } }

  async function search(q, again) {
    q = String(q || '').trim();
    const k = panel.querySelector('.rf-search kbd'); if (k) k.hidden = !q;
    if (q === query && !again) return;
    query = q; found = null;
    if (!q) { renderList(true); return; }
    renderList(true);
    const [nr, tr] = await Promise.all([api.rlFindFiles(root, q).catch(() => null), api.rlGrep(root, q, {}).catch(() => null)]);
    if (q !== query) return;
    found = { names: (nr && nr.files) || [], files: (tr && tr.files) || [], more: !!(tr && tr.more) };
    renderList(true);
  }
  function focusSearch() { const si = panel.querySelector('.rf-search input'); search(si.value, true); si.focus(); }

  function onListKey(e) {
    if (e.target.closest('input')) return;
    const row = e.target.closest('.rf-row[data-p], .rf-row[data-dir]'); if (!row) return;
    const rel = row.dataset.dir || relOf(row.dataset.p);
    if (rel == null) return;
    if (e.key === 'F2') { e.preventDefault(); startRename(rel); }
    else if (e.key === 'Delete') { e.preventDefault(); askDelete(row, rel, !!row.dataset.dir); }
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const rows = [...panel.querySelectorAll('.rf-list .rf-row[data-p], .rf-list .rf-row[data-dir]')], i = rows.indexOf(row);
      const n = rows[i + (e.key === 'ArrowDown' ? 1 : -1)]; if (n) n.focus();
    }
  }

  function treeHtml(rel, depth, files, dirs) {
    const ent = tree.cache.get(rel);
    if (ent === undefined) { loadDir(rel); return '<div class="rf-row rf-load" style="--d:' + depth + '">Loading…</div>'; }
    if (ent.error) return '<div class="rf-row rf-load" style="--d:' + depth + '">' + esc(ent.error) + '</div>';
    let h = '';
    if (edit && edit.mode !== 'rename' && edit.parent === rel) h += newRow(depth, edit.mode === 'folder' ? I.dir : I.file, '');
    if (!ent.length) return h || (depth ? '<div class="rf-row rf-load" style="--d:' + depth + '">Empty</div>' : '<p class="rf-none">This folder is empty.</p>');
    for (const e of ent) {
      if (e.name === '.git') continue;
      const r = e.relativePath || (rel ? rel + '/' + e.name : e.name);
      const key = r.replace(/\\/g, '/').toLowerCase();
      if (edit && edit.mode === 'rename' && edit.rel === r) { h += newRow(depth, e.type === 'directory' ? I.dir : I.file, e.name); if (e.type === 'directory' && tree.expanded.has(r)) h += treeHtml(r, depth + 1, files, dirs); continue; }
      if (e.type === 'directory') {
        const ex = tree.expanded.has(r);
        const gd = git.dirs.get(norm(absOf(r)));
        h += '<button class="rf-row rf-d' + (ex ? ' ex' : '') + (dirs.has(key) ? ' has' : '') + (gd ? ' g-' + gd : '') + '" style="--d:' + depth + '" data-dir="' + esc(r) + '"><span class="rf-chev">' + I.chev + '</span>' + I.dir + '<span class="rf-name">' + esc(e.name) + '</span>' + (dirs.has(key) ? '<i class="rf-dot"></i>' : '') + (gd ? '<i class="rf-gdot" title="Has changes since your last commit"></i>' : '') + '</button>';
        if (ex) h += treeHtml(r, depth + 1, files, dirs);
      } else {
        const abs = absOf(r), c = files.get(norm(abs));
        const g = git.map.get(norm(abs));
        h += '<button class="rf-row rf-f' + (!depth && !ent.some((x) => x.type === 'directory' && x.name !== '.git') ? ' flat' : '') + (c ? ' k-' + c.kind : '') + (g ? ' g-' + g : '') + (open && norm(open.path) === norm(abs) ? ' on' : '') + '" style="--d:' + depth + '" data-p="' + esc(abs) + '">' + I.file + '<span class="rf-name">' + esc(e.name) + '</span>' + (c ? '<i class="rf-dot"></i>' : '') + (g ? '<span class="rf-git" title="' + GIT_TIP[g] + '">' + g + '</span>' : '') + '</button>';
      }
    }
    return h;
  }

  function onListClick(e) {
    const vb = e.target.closest('.rf-vsw [data-v]');
    if (vb) { prefs.view = vb.dataset.v; save(); renderList(true); return; }
    const a = e.target.closest('[data-a]');
    if (a) {
      if (a.dataset.a === 'refresh') { changeSig = ''; tree.cache.clear(); refresh(true); }
      else if (a.dataset.a === 'ext-root' && root) openInEditor(root);
      return;
    }
    const d = e.target.closest('[data-dir]');
    if (d) { const r = d.dataset.dir; lastDir = r; if (tree.expanded.has(r)) tree.expanded.delete(r); else tree.expanded.add(r); renderList(true); return; }
    const hit = e.target.closest('.rf-hit');
    if (hit) { openFile(hit.dataset.p, false, { mode: 'file', at: { line: +hit.dataset.l, col: +hit.dataset.c, len: +hit.dataset.n } }); return; }
    const f = e.target.closest('[data-p]');
    if (f) openFile(f.dataset.p);
  }

  function onListMenu(e) {
    if (e.target.closest('input')) return;
    const f = e.target.closest('[data-p], [data-dir]');
    e.preventDefault(); e.stopPropagation();
    if (!root) return;
    if (!f) {   // empty space: make something in the folder itself
      if (!ide() || !window.smMenu) return;
      const anchor = panel.querySelector('.rf-acts') || panel.querySelector('.rf-list');
      window.smMenu(anchor, [{ label: 'New file', icon: 'file', run: () => startNew('file', '') }, { label: 'New folder', icon: 'folder', run: () => startNew('folder', '') }], true);
      return;
    }
    const isDir = !!f.dataset.dir;
    const abs = f.dataset.p || absOf(f.dataset.dir);
    const rel = isDir ? f.dataset.dir : relOf(abs);
    if (!window.smMenu || rel == null) { window.dispatchEvent(new CustomEvent('cl-path-menu', { detail: { path: abs, x: e.clientX, y: e.clientY } })); return; }
    const here = isDir ? rel : parentOf(rel);
    window.smMenu(f, [
      !isDir && { label: 'Open', icon: 'file', run: () => openFile(abs) },
      { label: 'New file', icon: 'plus', hint: isDir ? '' : 'next to it', run: () => startNew('file', here) },
      { label: 'New folder', icon: 'folder', run: () => startNew('folder', here) },
      '-',
      { label: 'Rename', icon: 'edit', hint: 'F2', run: () => startRename(rel) },
      { label: 'Delete', icon: 'trash', hint: 'Del', danger: true, run: () => askDelete(f, rel, isDir) },
      '-',
      { label: 'Copy path', icon: 'copy', run: () => copy(abs) },
      { label: 'Copy relative path', icon: 'copy', run: () => copy(rel) },
      isDir ? { label: 'Open in File Explorer', icon: 'open', run: () => api.manageProjectEntry(root, rel, 'open-folder') } : { label: 'Show in File Explorer', icon: 'open', run: () => api.manageProjectEntry(root, rel, 'reveal') },
      !isDir && { label: 'Open with default app', icon: 'link', run: () => (api.rlOpenFile ? api.rlOpenFile(abs) : api.openPath(abs)) },
      { label: 'Open in Cursor or VS Code', icon: 'link', run: () => openInEditor(abs) },
    ], true);
  }

  async function openInEditor(p) {
    try { const r = await api.rlOpenInEditor(p); toast(r && r.ok ? 'Opened in ' + r.app : 'Could not open: ' + ((r && r.error) || 'unknown error')); } catch { toast('Could not open it'); }
  }

  // ---------------------------------------------------------------- file view
  function destroyView() {
    if (open && open.view) { try { open.view.destroy(); } catch {} }
    if (open) open.view = null;
    const ed = panel.querySelector('.rf-ed'); ed.innerHTML = '';
  }

  function closeFile() {
    if (ide()) { if (open) closeTab(open.path); return; }
    if (open && open.dirty && !confirmDiscard()) return;
    destroyView(); open = null;
    layout();
    renderList();
  }

  let discardAsk = 0;
  function confirmDiscard() {   // second press within 3 s discards; no pop-up dialogs
    if (Date.now() - discardAsk < 3000) { discardAsk = 0; return true; }
    discardAsk = Date.now(); toast('Unsaved edits. Press again to discard them, or Ctrl+S to save.');
    return false;
  }

  async function openFile(p, keepMode, opt) {
    opt = opt || {};
    if (edOff) { edOff = false; layout(); }                           // opening a file brings the editor back
    if (open && norm(open.path) === norm(p) && opt.at && open.view) {   // already open: just jump
      if (open.mode === 'file' || !opt.mode) { goTo(open.view, opt.at); return; }
    }
    if (open && norm(open.path) !== norm(p) && open.dirty && !confirmDiscard()) return;
    const c = changes.find((x) => norm(x.path) === norm(p));
    const mode = opt.mode || (keepMode && open && norm(open.path) === norm(p) ? open.mode : (c && c.canUndo ? 'diff' : 'file'));
    destroyView();
    open = { path: p, name: nameOf(p), mode, kind: c ? c.kind : null, change: c || null, view: null, saved: null, dirty: false };
    if (!tabs.some((x) => norm(x) === norm(p))) tabs.push(p);
    layout();
    if (!ide()) {
      const dir = c ? c.rel.replace(/[\\/]?[^\\/]*$/, '') : p.replace(/[\\/][^\\/]*$/, '').replace(norm(root) ? root : '', '');
      panel.querySelector('.rf-sub').textContent = dir.replace(/^[\\/]+/, '');
    } else renderList();
    await renderFile();
    if (opt.at && open && open.view && norm(open.path) === norm(p)) goTo(open.view, opt.at);
  }
  function goTo(view, at) {
    try {
      const doc = view.state.doc, ln = doc.line(Math.max(1, Math.min(at.line || 1, doc.lines)));
      const from = Math.min(ln.to, ln.from + (at.col || 0)), to = Math.min(ln.to, from + (at.len || 0));
      view.dispatch({ selection: { anchor: from, head: to }, scrollIntoView: true });
      requestAnimationFrame(() => { try { const b = view.coordsAtPos(from); if (b) view.scrollDOM.scrollTop += b.top - view.scrollDOM.getBoundingClientRect().top - view.scrollDOM.clientHeight / 3; } catch {} view.focus(); });
    } catch {}
  }

  function tools() {
    const t = panel.querySelector('.rf-tools'), c = open.change;
    let h = '';
    if (c && c.canUndo && c.kind !== 'deleted') h += '<div class="rf-seg"><button data-m="diff" class="' + (open.mode === 'diff' ? 'on' : '') + '" title="Only the changed parts, with Keep / Undo on each. You can type here too.">Changes</button><button data-m="file" class="' + (open.mode === 'file' ? 'on' : '') + '" title="The whole file">Whole file</button></div>';
    if (c) h += '<span class="rf-delta">' + delta(c) + '</span>';
    h += '<span class="rf-state">' + (open.dirty ? '<i></i>Unsaved · Ctrl+S' : '') + '</span><span class="rf-sp"></span>';
    if (open.mode === 'diff' && c && c.canUndo && c.kind !== 'deleted' && open.view && open.view.dom.querySelector('.cm-chunkButtons')) h += '<button class="rf-tb rf-keepall" title="Mark all of Claude\'s changes in this file as checked. The file stays as it is.">' + '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg><span>Keep all</span></button>';
    if (c && c.canUndo) h += '<button class="rf-tb rf-undo" title="' + (c.kind === 'new' ? 'Claude created this file: move it to the Recycle Bin' : 'Put this file back to how it was before Claude changed it') + '">' + I.undo + '<span>' + (c.kind === 'new' ? 'Remove file' : 'Undo all') + '</span></button>';
    h += '<button class="rf-tb rf-ext" title="Open in Cursor or VS Code">' + I.ext + '<span>Open</span></button>';
    t.innerHTML = h;
    t.querySelectorAll('.rf-seg button').forEach((b) => b.addEventListener('click', () => {
      if (b.dataset.m === open.mode) return;
      if (open.dirty && !confirmDiscard()) return;
      open.mode = b.dataset.m; open.dirty = false; renderFile();
    }));
    const u = t.querySelector('.rf-undo'); if (u) u.addEventListener('click', () => undo(u));
    const ka = t.querySelector('.rf-keepall'); if (ka) ka.addEventListener('click', () => keepAll());
    t.querySelector('.rf-ext').addEventListener('click', () => openInEditor(open.path));
  }

  async function renderFile() {
    if (!open) return;
    const me = open;
    tools();
    const ed = panel.querySelector('.rf-ed');
    const show = (html) => { destroyView(); ed.innerHTML = html; };
    if (me.change && me.change.kind === 'deleted') {
      const o = await api.rlChangeOriginal(sid, me.path); if (open !== me) return;
      show('<p class="rf-msg">Claude deleted this file.' + (o && o.text != null ? ' This is how it looked before.' : '') + '</p>');
      if (o && o.text != null) { const box = document.createElement('div'); box.className = 'rf-cm'; ed.appendChild(box); me.view = window.createUnifiedMergeViewer(box, o.text, '', me.name, { readOnly: true }); }
      return;
    }
    let cur; try { cur = await api.readFileForPanel(me.path); } catch (e) { cur = { ok: false, error: e.message }; }
    if (open !== me) return;
    if (!cur || !cur.ok) { show('<p class="rf-msg">' + esc((cur && cur.error) || 'Could not open this file') + '</p><button class="rf-tb rf-ext2">' + I.ext + '<span>Open with default app</span></button>'); ed.querySelector('.rf-ext2').addEventListener('click', () => api.rlOpenFile ? api.rlOpenFile(me.path) : api.openPath(me.path)); return; }
    if (cur.base64 && /^image\//.test(cur.mimeType || '')) { show('<div class="rf-img"><img src="data:' + cur.mimeType + ';base64,' + cur.base64 + '" alt=""></div>'); return; }
    if (typeof cur.content !== 'string') { show('<p class="rf-msg">This file can\'t be shown here.</p>'); return; }
    destroyView();
    const box = document.createElement('div'); box.className = 'rf-cm'; ed.appendChild(box);
    me.saved = cur.content;
    if (me.mode === 'diff') {
      const o = await api.rlChangeOriginal(sid, me.path); if (open !== me) return;
      const kept = keptGet(me.path);
      if (o && o.text != null) { me.view = window.createUnifiedMergeViewer(box, kept != null ? kept : o.text, cur.content, me.name, { readOnly: false }); me.allKept = kept != null && kept === cur.content; }
      else { me.mode = 'file'; tools(); }
    }
    if (!me.view) me.view = window.createEditableViewer(box, cur.content, me.name, { wrap: true });
    if (me.mode === 'diff') requestAnimationFrame(() => { if (open === me) tools(); });
    const dirty = () => { const d = me.view.state.doc.toString() !== me.saved; if (d !== me.dirty) { me.dirty = d; const s = panel.querySelector('.rf-state'); if (s && open === me) s.innerHTML = d ? '<i></i>Unsaved · Ctrl+S' : ''; renderTabs(); } };
    let dt = 0; const later = () => { clearTimeout(dt); dt = setTimeout(dirty, 120); };
    me.view.dom.addEventListener('mousedown', (ev) => {
      const b = ev.target.closest('.cm-chunkButtons button'); if (!b) return;
      setTimeout(() => {
        dirty();
        if (b.name === 'accept' && me.mode === 'diff' && window.cmGetOriginalDoc) { const base = window.cmGetOriginalDoc(me.view); if (base != null) keptSet(me.path, base); }
        if (open === me) tools();
      }, 40);
    });
    // Keep / Undo show only on the change under the mouse
    me.view.dom.addEventListener('mousemove', (ev) => {
      const line = ev.target.closest && ev.target.closest('.cm-changedLine, .cm-deletedChunk');
      let chunk = null;
      if (line) { chunk = line.classList.contains('cm-deletedChunk') ? line : null; let n = line; while (!chunk && (n = n.previousElementSibling)) { if (n.classList.contains('cm-deletedChunk')) chunk = n; else if (!n.classList.contains('cm-changedLine')) break; } }
      if (me.hot !== chunk) { if (me.hot) me.hot.classList.remove('rf-hot'); me.hot = chunk; if (chunk) chunk.classList.add('rf-hot'); }
    });
    me.view.dom.addEventListener('mouseleave', () => { if (me.hot) { me.hot.classList.remove('rf-hot'); me.hot = null; } });
    const sel = () => setTimeout(() => askButton(me), 10);
    me.view.dom.addEventListener('mouseup', sel); me.view.dom.addEventListener('keyup', sel);
    me.view.scrollDOM.addEventListener('scroll', () => { const b = panel.querySelector('.rf-ask'); if (b) b.remove(); }, { passive: true });
    me.view.dom.addEventListener('input', later); me.view.dom.addEventListener('keyup', later); me.view.dom.addEventListener('paste', later); me.view.dom.addEventListener('cut', later);
    me.view.dom.addEventListener('cm-save', async () => {
      const text = me.view.state.doc.toString();
      const r = await api.saveFileForPanel(me.path, text);
      if (r && r.ok) { me.saved = text; me.dirty = false; dirty(); toast('Saved ' + me.name); changeSig = ''; loadChanges().then((ch) => { if (ch) { const c = changes.find((x) => norm(x.path) === norm(me.path)); me.change = c || me.change; if (open === me) tools(); } }); }
      else toast('Could not save: ' + ((r && r.error) || 'unknown error'));
    });
  }

  // ---------------------------------------------------------------- ask the session's agent about a selection
  const agentName = () => { const t = document.querySelector('.cl-composer-box textarea'); const m = t && /^Message (.+?)(\b…|\.\.\.)?$/.exec(t.placeholder || ''); return (m && m[1]) || 'Claude'; };
  function selectionOf(me) {
    const v = me && me.view; if (!v) return null;
    const r = v.state.selection.main; if (r.empty) return null;
    const doc = v.state.doc, text = doc.sliceString(r.from, r.to);
    if (!text.trim()) return null;
    return { text, a: doc.lineAt(r.from).number, b: doc.lineAt(r.to).number, from: r.from, to: r.to };
  }
  function askButton(me) {
    const old = panel.querySelector('.rf-ask'); if (old) old.remove();
    if (!ide() || open !== me) return;
    const s = selectionOf(me); if (!s) return;
    const at = me.view.coordsAtPos(s.to) || me.view.coordsAtPos(s.from); if (!at) return;
    const ed = panel.querySelector('.rf-ed').getBoundingClientRect();
    const b = document.createElement('button');
    b.className = 'rf-ask'; b.innerHTML = '<svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a8 8 0 0 1-11.6 7.1L4 20l1-4.6A8 8 0 1 1 21 12z"/></svg><span>Ask ' + esc(agentName()) + '</span><kbd>Ctrl L</kbd>';
    b.style.left = Math.round(Math.min(Math.max(at.left - ed.left, 8), ed.width - 190)) + 'px';
    b.style.top = Math.round(Math.min(at.bottom - ed.top + 6, ed.height - 40)) + 'px';
    b.addEventListener('mousedown', (e) => e.preventDefault());
    b.addEventListener('click', () => askAbout(me));
    panel.querySelector('.rf-ed').appendChild(b);
  }
  function askAbout(me) {
    const s = selectionOf(me); if (!s) return;
    const rel = (relOf(me.path) || me.path);
    const ext = (me.name.match(/\.([A-Za-z0-9]+)$/) || [])[1] || '';
    const where = s.a === s.b ? 'line ' + s.a : 'lines ' + s.a + '–' + s.b;
    const block = 'In `' + rel + '` (' + where + '):\n```' + ext + '\n' + s.text.replace(/\n+$/, '') + '\n```\n';
    const t = document.querySelector('.cl-composer-box textarea');
    if (!t) { toast('Open the chat to ask about it'); return; }
    const cur = t.value.replace(/\s+$/, '');
    t.value = (cur ? cur + '\n\n' : '') + block;
    t.dispatchEvent(new Event('input', { bubbles: true }));
    t.focus(); t.setSelectionRange(t.value.length, t.value.length); t.scrollTop = t.scrollHeight;
    const b = panel.querySelector('.rf-ask'); if (b) b.remove();
  }

  // open any file in the editor (used by file links in the chat)
  window.rlOpenInEditor = (p, at) => {
    if (!panel) return false;
    if (!ide()) code(true);
    openFile(p, false, at ? { mode: 'file', at } : {});
    return true;
  };
  window.rlRoot = () => root;

  function keepAll() {
    const me = open; if (!me || !me.view) return;
    if (me.dirty) { toast('Save your edits first (Ctrl+S), then Keep all'); return; }
    keptSet(me.path, me.view.state.doc.toString());
    renderFile();
    toast('Kept all changes in ' + me.name);
  }

  async function undo(b) {
    if (!b.classList.contains('arm')) {
      b.classList.add('arm'); b.querySelector('span').textContent = open.change.kind === 'new' ? 'Remove file?' : 'Undo all changes?';
      setTimeout(() => { if (b.isConnected) { b.classList.remove('arm'); b.querySelector('span').textContent = open && open.change && open.change.kind === 'new' ? 'Remove file' : 'Undo all'; } }, 3000);
      return;
    }
    const p = open.path, name = open.name;
    const r = await api.rlChangeUndo(sid, p);
    if (r && r.ok) {
      keptSet(p, null);
      toast(r.trashed ? name + ' moved to the Recycle Bin' : name + ' is back to how it was');
      open.dirty = false;
      changeSig = ''; tree.cache.clear();
      await loadChanges();
      if (r.trashed) closeFile(); else openFile(p);
    } else toast('Could not undo: ' + ((r && r.error) || 'unknown error'));
  }

  // ---------------------------------------------------------------- keep it live
  let refreshing = false;
  async function refresh(force) {
    if (refreshing) return; refreshing = true;
    try {
      let changed = await loadChanges();
      if (!shown()) return;
      syncTree();
      if (await loadGit(force)) { if (!open) changed = changed || 'git'; else if (ide()) renderList(); }
      if (!open) { if (changed || force) { if (changed === true) tree.cache.clear(); renderList(); } return; }
      if (changed) {
        const c = changes.find((x) => norm(x.path) === norm(open.path));
        const fresh = c && !open.change;   // Claude just started changing the file you're looking at: show what it did
        open.change = c || null; open.kind = c ? c.kind : null;
        if (fresh && !open.dirty && c.canUndo && open.mode !== 'diff') { open.mode = 'diff'; open.saved = null; }
      }
      if (changed && ide()) { if (changed) tree.cache.clear(); renderList(); renderTabs(); }
      // the open file changed on disk (Claude is editing it): reload it unless you have unsaved edits
      if (!open.dirty && open.view) {
        let cur; try { cur = await api.readFileForPanel(open.path); } catch {}
        if (cur && cur.ok && typeof cur.content === 'string' && cur.content !== open.saved) {
          const sc = open.view.scrollDOM ? open.view.scrollDOM.scrollTop : 0;
          await renderFile();
          if (open && open.view && open.view.scrollDOM) open.view.scrollDOM.scrollTop = sc;
        } else if (changed) tools();
      }
    } finally { refreshing = false; }
  }

  function tick() {
    const id = activeId();
    if (id !== sid) {
      if (open) { destroyView(); open = null; }
      tabs = [];
      sid = id; root = ''; changes = []; changeSig = ''; tree.cache.clear(); tree.expanded = new Set(['']);
      git = { repo: false, map: new Map(), dirs: new Map(), branch: '' }; gitAt = 0; query = ''; found = null; const si0 = panel.querySelector('.rf-search input'); if (si0) si0.value = '';
      btn.querySelector('.rf-count').hidden = true;
      layout(); renderList();
      if (sid) refresh(true);
      return;
    }
    if (!sid || document.hidden) return;
    const on = shown();
    const now = Date.now();
    if (now - (tick.last || 0) >= (on ? 1500 : 4000)) { tick.last = now; refresh(false); }
  }

  document.addEventListener('keydown', (e) => {
    if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === 'E' || e.key === 'e')) { e.preventDefault(); if (ide()) code(false); else toggle(); }
    else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && (e.key === 'b' || e.key === 'B') && ide()) { e.preventDefault(); sessions(); }
    else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && (e.key === 'w' || e.key === 'W') && ide() && open && panel.contains(document.activeElement)) { e.preventDefault(); closeTab(open.path); }
    else if (e.ctrlKey && (e.key === 'PageDown' || e.key === 'PageUp') && ide() && tabs.length > 1) {
      e.preventDefault();
      const i = open ? tabs.findIndex((x) => norm(x) === norm(open.path)) : -1;
      openFile(tabs[(i + (e.key === 'PageDown' ? 1 : -1) + tabs.length) % tabs.length]);
    }
    else if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === 'F' || e.key === 'f') && ide()) { e.preventDefault(); const si = panel.querySelector('.rf-search input'); const s = selectionOf(open); if (s && !s.text.includes('\n')) si.value = s.text; focusSearch(); si.select(); }
    else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && (e.key === 'l' || e.key === 'L') && ide() && open && selectionOf(open)) { e.preventDefault(); askAbout(open); }
    else if ((e.ctrlKey || e.metaKey) && e.shiftKey && (e.key === 'C' || e.key === 'c') && !window.getSelection().toString()) { e.preventDefault(); code(); }
    else if (e.key === 'Escape' && open && !ide() && document.body.classList.contains('rf-on') && panel.contains(document.activeElement) && !document.querySelector('.cm-search, .sm-menu')) { closeFile(); }
  }, true);

  const start = () => {
    let tries = 0;
    const t = setInterval(() => { if (build() || ++tries > 100) { clearInterval(t); if (panel) { pollT = setInterval(tick, 500); tick(); } } }, 100);
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start); else start();
})();
