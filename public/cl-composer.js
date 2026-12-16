// A real text box under the terminal, like the Claude desktop app's message box.
// Normal editing works in it (select, Backspace, Ctrl+A/C/V/X/Z, mouse); Enter
// sends the text to the session. Photos and files can be attached by the button,
// by pasting or by dropping them. The terminal's own prompt keeps working too.
(() => {
  'use strict';
  if (window.__clComposer) return;
  window.__clComposer = true;

  const OFF_KEY = 'clComposerOff';
  const IMAGE_EXT = /\.(png|jpe?g|gif|webp|bmp)$/i;
  const drafts = new Map();   // sessionId -> unsent text
  const attached = new Map(); // sessionId -> [{ path, name, url }]
  let bar = null, box = null, sendBtn = null, filesEl = null, picker = null;
  let shownFor = null;        // session the bar is showing for
  let terminalChosen = false; // the person clicked into the terminal to type there

  const globals = () => {
    try {
      // Top-level let/const of the app's own scripts.
      // eslint-disable-next-line no-undef
      return { sessions: openSessions, active: activeSessionId, grid: typeof gridViewActive !== 'undefined' && gridViewActive };
    } catch { return null; }
  };
  const activeEntry = () => {
    const g = globals();
    if (!g || g.grid || !g.active) return null;
    const entry = g.sessions.get(g.active);
    if (!entry || entry.closed || !entry.terminal || !entry.element) return null;
    if (!entry.element.classList.contains('visible')) return null;
    return { id: g.active, entry };
  };
  const send = (id, data) => { try { window.api.sendInput(id, data); } catch (err) { console.warn('[cl-composer] send failed', err); } };
  const listFor = (id) => { if (!attached.has(id)) attached.set(id, []); return attached.get(id); };

  function build() {
    const terminals = document.getElementById('terminals');
    if (!terminals) return false;
    bar = document.createElement('div');
    bar.id = 'cl-composer';
    bar.innerHTML = '<div class="cl-composer-box"><div class="cl-composer-files"></div>'
      + '<button type="button" class="cl-composer-attach" title="Attach photos or files" aria-label="Attach">'
      + '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M21.4 11.05l-9.19 9.19a6 6 0 0 1-8.49-8.49l9.19-9.19a4 4 0 0 1 5.66 5.66l-9.2 9.19a2 2 0 0 1-2.83-2.83l8.49-8.48"/></svg></button>'
      + '<textarea rows="1" spellcheck="true" placeholder="Message Claude"></textarea>'
      + '<div class="cl-composer-hint">Enter send · Shift+Enter new line · Esc stop · paste or drop to attach</div>'
      + '<button type="button" class="cl-composer-send" title="Send (Enter)" aria-label="Send">'
      + '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M12 19V5"/><path d="M5 12l7-7 7 7"/></svg></button></div>';
    bar.style.display = 'none';
    terminals.appendChild(bar); // sits in space the terminal always leaves free at the bottom
    box = bar.querySelector('textarea');
    sendBtn = bar.querySelector('.cl-composer-send');
    filesEl = bar.querySelector('.cl-composer-files');
    picker = document.createElement('input');
    picker.type = 'file';
    picker.multiple = true;
    picker.style.display = 'none';
    bar.appendChild(picker);

    box.addEventListener('input', grow);
    box.addEventListener('keydown', onKey);
    box.addEventListener('paste', onPaste);
    sendBtn.addEventListener('click', () => { submit(); box.focus(); });
    bar.querySelector('.cl-composer-attach').addEventListener('click', async () => {
      if (typeof window.api.clPickFiles !== 'function') { picker.click(); return; }
      const id = shownFor; const paths = await window.api.clPickFiles();
      if (id) for (const p of paths || []) addPath(id, p);
      box.focus();
    });
    picker.addEventListener('change', () => { addFiles(picker.files); picker.value = ''; box.focus(); });
    bar.addEventListener('dragover', (e) => { e.preventDefault(); e.stopPropagation(); });
    bar.addEventListener('drop', (e) => {
      const files = e.dataTransfer && e.dataTransfer.files;
      if (!files || !files.length) return;
      e.preventDefault();
      e.stopPropagation(); // not also typed into the terminal as a path
      addFiles(files);
    });

    // The app hands keyboard focus to the terminal whenever a session is shown.
    // Unless the person clicked inside the terminal, typing belongs in the box.
    terminals.addEventListener('pointerdown', (e) => { terminalChosen = !bar.contains(e.target); }, true);
    terminals.addEventListener('focusin', (e) => {
      if (!shownFor || terminalChosen || document.body.classList.contains('sm-term')) return;
      const t = e.target;
      if (t && t.classList && t.classList.contains('xterm-helper-textarea')) setTimeout(() => { if (shownFor) box.focus(); }, 0);
    });
    return true;
  }

  function grow() {
    box.style.height = 'auto';
    box.style.height = Math.min(box.scrollHeight, 220) + 'px';
    const ready = box.value.trim().length > 0 || (!!shownFor && listFor(shownFor).length > 0);
    sendBtn.classList.toggle('ready', ready);
  }
  function insert(text) {
    if (!text) return;
    box.setRangeText(text, box.selectionStart, box.selectionEnd, 'end');
    grow();
  }

  // ---- attachments
  const fileUrl = (p) => window.rlFileUrl ? window.rlFileUrl(p) : 'file:///' + p.replace(/\\/g, '/').split('/').map((part, i) => (i === 0 ? part : encodeURIComponent(part))).join('/');
  function renderFiles() {
    const list = shownFor ? listFor(shownFor) : [];
    filesEl.replaceChildren(...list.map((item, i) => {
      const chip = document.createElement('div');
      chip.className = 'cl-composer-file';
      chip.title = item.path;
      if (item.url) { const img = document.createElement('img'); img.src = item.url; img.alt = ''; chip.appendChild(img); }
      else { const label = document.createElement('span'); label.textContent = item.name; chip.appendChild(label); }
      const remove = document.createElement('button');
      remove.type = 'button';
      remove.textContent = '×';
      remove.title = 'Remove';
      remove.addEventListener('click', () => { list.splice(i, 1); renderFiles(); box.focus(); });
      chip.appendChild(remove);
      return chip;
    }));
    grow();
  }
  function addPath(id, p) {
    if (!p) return;
    const list = listFor(id);
    if (list.length >= 12 || list.some((item) => item.path === p)) return;
    list.push({ path: p, name: p.split(/[\\/]/).pop(), url: IMAGE_EXT.test(p) ? fileUrl(p) : '' });
    if (id === shownFor) renderFiles();
  }
  // Files picked, dropped or pasted. A file that exists on disk is attached by its
  // path; a picture that only lives in the clipboard is saved to a file first.
  window.clAddFiles = (files) => addFiles(files);
  window.clAddPath = (p) => { if (shownFor) addPath(shownFor, p); };
  async function addFiles(files) {
    const id = shownFor;
    if (!id || !files) return;
    for (const file of Array.from(files)) {
      if (!file) continue;
      let p = '';
      try { p = window.api.getPathForFile(file) || ''; } catch {}
      if (!p && /^image\//.test(file.type) && typeof window.api.clSaveImage === 'function') {
        try {
          const ext = (file.type.split('/')[1] || 'png').replace('jpeg', 'jpg');
          p = await window.api.clSaveImage(new Uint8Array(await file.arrayBuffer()), ext);
        } catch (err) { console.warn('[cl-composer] could not save the pasted picture', err); }
      }
      addPath(id, p);
    }
  }

  // ---- sending
  const sendQueue = new Map();
  // Is Claude Code ready to take typing? Not while it's starting up, showing a question/menu, or has quit.
  function screenState(entry) {
    try {
      const t = entry.terminal, b = t.buffer.active, lines = [];
      for (let r = b.baseY; r < b.baseY + t.rows && r < b.length; r++) lines.push(b.getLine(r).translateToString(true));
      const tail = lines.filter((x) => x.trim()).slice(-10).join('\n');
      if (/session exited|didn't start because/i.test(tail)) return 'gone';
      if (/enter to (confirm|select)|to navigate|navigate\s*·\s*enter|space to (select|toggle)|enter\s+toggle|\b1[.)]\s+(yes|no|allow)/i.test(tail)) return 'asking';
      if (!lines.some((x) => /─{8,}/.test(x))) return 'starting';
      return 'ready';
    } catch { return 'ready'; }
  }
  // What's typed in the agent's own input box: the lines between the last two rules (────).
  function inputText(entry) {
    try {
      const t = entry.terminal, b = t.buffer.active, lines = [];
      for (let r = b.baseY; r < b.baseY + t.rows && r < b.length; r++) lines.push(b.getLine(r).translateToString(true));
      // a rule may carry the session's name ("──── My session ─"): it starts with a run of
      // line characters, and those make up most of the line
      const isRule = (x) => { const v = x.trim(); return /^[─━]{3,}/.test(v) && (v.match(/[─━]/g) || []).length >= Math.max(8, v.length * 0.6); };
      const rules = []; lines.forEach((x, i) => { if (isRule(x)) rules.push(i); });
      if (rules.length < 2) return '';
      const a = rules[rules.length - 2], z = rules[rules.length - 1];
      return lines.slice(a + 1, z).map((x) => x.replace(/^\s*[❯>›]\s?/, '').trim()).join(' ').replace(/\s+/g, ' ').trim();
    } catch { return ''; }
  }
  // Sometimes Enter lands while the agent is still taking in the text (a long paste, a picture
  // being attached) and is swallowed: the message then sits unsent in its input box. Look, and
  // press Enter again, but only when nothing is being asked (Enter would pick an answer).
  // Compared without spaces: a long message wraps inside the box and the wrap can fall mid-word.
  const squash = (x) => String(x || '').replace(/\s+/g, '');
  function confirmSent(id, probe, tries = 6) {
    setTimeout(() => {
      const g = globals(); const entry = g && g.sessions ? g.sessions.get(id) : null;
      if (!entry) return;
      const state = screenState(entry);
      if (state === 'gone') return;
      // a question on screen: Enter would answer it, so wait it out (it may be the paste settling)
      if (state !== 'ready') { if (tries > 1) confirmSent(id, probe, tries - 1); return; }
      const now = inputText(entry);
      if (!now || !(squash(now).includes(squash(probe)) || /\[(Pasted text|Image)/.test(now))) return;   // sent
      send(id, '\r');
      if (tries > 1) confirmSent(id, probe, tries - 1);
    }, 1300);
  }
  window.clConfirmSent = (id, probe) => confirmSent(id, probe);   // used by tests
  function whenReady(id, max = 120000) {
    return new Promise((done) => {
      const t0 = Date.now(); let seen = 0;
      const check = () => {
        const g = globals();
        const entry = g && g.sessions ? g.sessions.get(id) : null;
        const st = entry ? screenState(entry) : 'starting';
        if (st === 'gone') return done('gone');
        if (st === 'ready') { if (++seen >= 2) return done('ready'); } else seen = 0;   // ready twice in a row: the screen has settled
        if (Date.now() - t0 > max) return done('timeout');
        setTimeout(check, 250);
      };
      check();
    });
  }

  function submit() {
    const here = activeEntry();
    if (!here) return;
    const text = box.value.replace(/\r\n?/g, '\n');
    const files = listFor(here.id).splice(0);
    if (!text.trim() && !files.length) { send(here.id, '\r'); return; }
    try { window.dispatchEvent(new CustomEvent('cl-sent', { detail: { id: here.id, text: text.trim(), files: files.length, paths: files.map((f) => f.path) } })); } catch {}
    box.value = '';
    drafts.delete(here.id);
    renderFiles();
    const body = text.replace(/\n+$/, '');
    // A paste keeps line breaks from being taken as "send". Each attachment goes in
    // as its own paste of the file's path: Claude Code turns a pasted picture path
    // into an attached image, and reads other files from their path.
    const paste = (value) => send(here.id, '\x1b[200~' + value.replace(/\n/g, '\r') + '\x1b[201~');
    const steps = [];
    for (const item of files) { steps.push(() => paste(item.path)); steps.push(() => send(here.id, ' ')); }
    if (body) steps.push(() => (body.includes('\n') ? paste(body) : send(here.id, body)));
    steps.push(() => send(here.id, '\r'));
    const gap = files.length ? 350 : 150;
    // one queue per session: a second quick send waits for the first to finish typing instead of interleaving
    const prev = sendQueue.get(here.id) || Promise.resolve();
    const id = here.id;
    const run = prev.then(() => whenReady(id)).then((how) => {
      if (how !== 'ready') {                     // Claude quit or never got ready: give the message back
        if (!box.value.trim() && activeEntry() && activeEntry().id === id) { box.value = text; box.dispatchEvent(new Event('input')); }
        try { window.dispatchEvent(new CustomEvent('cl-unsent', { detail: { id } })); } catch {}
        return;
      }
      const probe = (body.split('\n')[0] || '').replace(/\s+/g, ' ').trim().slice(0, 24) || (files[0] ? files[0].name : '');
      return new Promise((done) => { steps.forEach((step, i) => setTimeout(step, i * gap)); setTimeout(() => { if (probe) confirmSent(id, probe); done(); }, steps.length * gap + 60); });
    });
    sendQueue.set(here.id, run);
    run.then(() => { if (sendQueue.get(here.id) === run) sendQueue.delete(here.id); });
    try { here.entry.terminal.scrollToBottom(); } catch {}
  }

  const ARROWS = { ArrowUp: '\x1b[A', ArrowDown: '\x1b[B', ArrowRight: '\x1b[C', ArrowLeft: '\x1b[D' };
  const EDIT_KEYS = new Set(['a', 'c', 'v', 'x', 'z', 'y', 'f']);

  function onKey(e) {
    if (e.isComposing) return;
    const here = activeEntry();
    if (!here) return;
    const empty = box.value.length === 0;
    const plain = !e.ctrlKey && !e.altKey && !e.metaKey;

    if (e.key === 'Enter') {
      if (e.shiftKey && plain) return;                       // new line
      if (e.ctrlKey && !e.altKey) { e.preventDefault(); insert('\n'); return; }
      if (plain) { e.preventDefault(); submit(); }
      return;
    }
    if (e.key === 'Escape' && plain) { e.preventDefault(); send(here.id, '\x1b'); return; } // stop / close a menu
    if (e.key === 'Tab' && e.shiftKey && plain) { e.preventDefault(); send(here.id, '\x1b[Z'); return; } // cycle mode
    if (empty && plain && !e.shiftKey) {
      if (ARROWS[e.key]) { e.preventDefault(); send(here.id, ARROWS[e.key]); return; }
      if (e.key === 'Tab') { e.preventDefault(); send(here.id, '\t'); return; }
      if (e.key === 'PageUp' || e.key === 'PageDown') { e.preventDefault(); try { here.entry.terminal.scrollPages(e.key === 'PageUp' ? -1 : 1); } catch {} return; }
    }
    if (e.ctrlKey && !e.altKey && !e.metaKey && !e.shiftKey && /^[a-z]$/i.test(e.key)) {
      const k = e.key.toLowerCase();
      if (k === 'c') {
        // Copy when something is selected (here or in the terminal); otherwise, with
        // the box empty, it is the session's Ctrl+C.
        if (box.selectionStart !== box.selectionEnd) return;
        let picked = '';
        try { picked = here.entry.terminal.hasSelection() ? here.entry.terminal.getSelection() : ''; } catch {}
        if (picked) { e.preventDefault(); try { window.api.writeClipboard(picked); } catch {} return; }
        if (empty) { e.preventDefault(); send(here.id, '\x03'); }
        return;
      }
      if (EDIT_KEYS.has(k)) return;                           // normal editing shortcuts
      e.preventDefault();                                     // the session's own shortcuts (Ctrl+O, Ctrl+R, ...)
      send(here.id, String.fromCharCode(k.charCodeAt(0) - 96));
    }
  }

  function onPaste(e) {
    const data = e.clipboardData;
    if (!data) return;
    const text = data.getData('text/plain');
    const files = Array.from(data.files || []);
    const pictures = files.filter((file) => /^image\//.test(file.type));
    // A copied picture (a screenshot, "Copy image") or copied files: attach them.
    if (pictures.length || (files.length && !text)) {
      e.preventDefault();
      addFiles(pictures.length ? pictures : files);
    }
  }

  function tick() {
    if (document.hidden) return;
    if (!bar && !build()) return;
    const off = localStorage.getItem(OFF_KEY) === '1';
    const here = off ? null : activeEntry();
    const id = here ? here.id : null;
    if (id === shownFor) {
      // The app focuses the terminal when it shows a session; typing belongs in the box.
      const a = document.activeElement;
      if (id && !terminalChosen && !document.body.classList.contains('sm-term') && a && a !== box && a.classList && a.classList.contains('xterm-helper-textarea')) box.focus();
      return;
    }
    terminalChosen = false;
    if (shownFor) drafts.set(shownFor, box.value);
    shownFor = id;
    const terminals = document.getElementById('terminals');
    if (terminals && bar.parentNode !== terminals) terminals.appendChild(bar);
    if (!id) { bar.style.display = 'none'; return; }
    bar.style.display = '';
    box.value = drafts.get(id) || '';
    renderFiles();
    box.focus();
  }

  const start = () => { setInterval(tick, 250); tick(); };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start); else start();
})();
