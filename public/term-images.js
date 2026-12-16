// Pictures attached in the terminal.
//
// Claude Code shows a pasted or dropped picture only as "[Image #N]". Relay keeps the picture
// itself:
//  - while you write the message, thumbnails of what you attached sit in the terminal's
//    bottom-right corner, labelled with Claude's number for each;
//  - "[Image #N]" anywhere in the terminal shows the picture on hover and opens it on click.
//    Pictures from before (older messages, other runs of the app) are read from the session's
//    transcript, where Claude stores them next to the "[Image #N]" text.
(function () {
  'use strict';
  const IMAGE_EXT = /\.(png|jpe?g|gif|webp|bmp)$/i;
  const TOKEN = /\[Image.#(\d+)\]/g;   // "." : a redraw can leave another character where the space was
  const NUMBER_WAIT = 8000;   // after this, a picture that never got a number stays unnumbered

  const fileUrl = (p) => (window.rlFileUrl ? window.rlFileUrl(p)
    : 'file:///' + p.replace(/\\/g, '/').split('/').map((part, i) => (i === 0 ? part : encodeURIComponent(part))).join('/'));
  const entryOf = (id) => (typeof openSessions !== 'undefined' && openSessions.get ? openSessions.get(id) : null);

  function lineText(buffer, y) {
    const line = buffer.getLine(y);
    return line ? line.translateToString(true) : '';
  }
  function tokensIn(text) {
    const out = [];
    for (const m of text.matchAll(TOKEN)) out.push(Number(m[1]));
    return out;
  }
  // Numbers on the live screen (the bottom page: Claude's input box is there even when you
  // have scrolled up), counted, since an old message can show the same number.
  function screenCounts(terminal) {
    const b = terminal.buffer.active, counts = new Map();
    for (let y = b.baseY; y < b.baseY + terminal.rows; y++) for (const n of tokensIn(lineText(b, y))) counts.set(n, (counts.get(n) || 0) + 1);
    return counts;
  }

  // ---- per terminal state
  function state(entry) {
    if (!entry.pics) entry.pics = { nums: new Map(), items: [], base: new Map(), tray: null, timer: 0, looked: 0 };
    return entry.pics;
  }

  // A picture is about to go in: note the numbers already on screen first, so that only one
  // that appears after this is matched to it. (Claude starts again from #1 when it restarts.)
  function expect(sessionId) {
    const entry = entryOf(sessionId);
    if (!entry || !entry.terminal) return null;
    const st = state(entry);
    if (!st.items.some((x) => !x.num)) st.base = screenCounts(entry.terminal);
    const item = { path: null, num: 0, at: Date.now(), missing: 0 };
    st.items.push(item);
    render(entry);
    setTimeout(() => scan(entry), NUMBER_WAIT + 50);
    return item;
  }
  function fill(sessionId, item, path) {
    const entry = entryOf(sessionId);
    if (!entry || !item) return;
    const st = state(entry);
    if (!path) { st.items = st.items.filter((x) => x !== item); render(entry); return; }
    item.path = path;
    if (item.num) st.nums.set(item.num, { path });
    render(entry);
  }

  // Ctrl+V with a picture on the clipboard: the terminal hands Claude its paste key; we save the
  // same picture to show it.
  function pasted(sessionId) {
    const item = expect(sessionId);
    if (!item) return;
    Promise.resolve(window.api.rlClipboardImage ? window.api.rlClipboardImage() : null)
      .then((p) => fill(sessionId, item, p), () => fill(sessionId, item, null));
  }
  // Files dropped on an agent's terminal go in as a paste, as a terminal app would do it: Claude
  // Code turns a pasted picture path into "[Image #N]" (typed in, it stays plain text). Plain
  // shells return false and keep their quoted paths.
  function drop(sessionId, paths) {
    const entry = entryOf(sessionId);
    if (!entry || !entry.terminal || !paths || !paths.length || (entry.session && entry.session.type === 'terminal')) return false;
    for (const p of paths) if (IMAGE_EXT.test(p)) fill(sessionId, expect(sessionId), p);
    entry.terminal.paste(paths.map((p) => (/\s/.test(p) ? '"' + p + '"' : p)).join(' ') + ' ');
    entry.terminal.focus();
    return true;
  }

  // Match new "[Image #N]" numbers to the pictures waiting for one, in order; drop pictures
  // whose number was deleted from the message.
  function scan(entry) {
    const st = entry.pics;
    if (!st || !st.items.length || entry.closed) return;
    const counts = screenCounts(entry.terminal);
    const taken = new Set(st.items.map((x) => x.num).filter(Boolean));
    const fresh = [...counts.keys()].filter((n) => counts.get(n) > (st.base.get(n) || 0) && !taken.has(n)).sort((a, b) => a - b);
    const now = Date.now();
    for (const item of st.items) {
      // one that never got a number (another agent, or Claude didn't take it) stays shown but
      // isn't matched to later pictures' numbers
      if (item.num || !fresh.length || now - item.at > NUMBER_WAIT) continue;
      item.num = fresh.shift();
      if (item.path) st.nums.set(item.num, { path: item.path });
    }
    let changed = false;
    st.items = st.items.filter((item) => {
      if (!item.num) {
        if (!item.path && now - item.at > NUMBER_WAIT) { changed = true; return false; }
        return true;
      }
      if (counts.has(item.num)) { item.missing = 0; return true; }
      // redraws can briefly leave the input box empty: only a lasting absence counts
      if (!item.missing) { item.missing = now; clearTimeout(st.timer); st.timer = setTimeout(() => scan(entry), 1600); return true; }
      if (now - item.missing > 1500) { changed = true; return false; }
      return true;
    });
    render(entry);
    return changed;
  }

  // ---- the tray of thumbnails
  function render(entry) {
    const st = entry.pics;
    if (!st) return;
    const shown = st.items.filter((x) => x.path);
    if (!shown.length) { if (st.tray) { st.tray.remove(); st.tray = null; } return; }
    if (!st.tray) {
      st.tray = document.createElement('div');
      st.tray.className = 'rl-tpics';
      st.tray.addEventListener('mousedown', (e) => e.preventDefault());   // keep the terminal focused
      st.tray.addEventListener('click', (e) => {
        const b = e.target.closest('.rl-tpic');
        if (!b) return;
        if (e.target.closest('.rl-tpic-x')) { st.items = st.items.filter((x) => x.path !== b.dataset.path); render(entry); }
        else openPath(b.dataset.path);
        entry.terminal.focus();
      });
      entry.element.appendChild(st.tray);
    }
    const key = shown.map((x) => x.path + '#' + x.num).join('|');
    if (st.tray.dataset.key === key) return;
    st.tray.dataset.key = key;
    st.tray.innerHTML = '';
    for (const item of shown) {
      const b = document.createElement('div');
      b.className = 'rl-tpic';
      b.dataset.path = item.path;
      b.title = (item.num ? 'Image #' + item.num + ' · ' : '') + item.path.split(/[\\/]/).pop() + '\nClick to view';
      const img = document.createElement('img');
      img.alt = '';
      img.src = fileUrl(item.path);
      const n = document.createElement('span');
      n.className = 'rl-tpic-n';
      n.textContent = item.num ? '#' + item.num : '';
      const x = document.createElement('span');
      x.className = 'rl-tpic-x';
      x.title = 'Hide (the picture stays attached)';
      x.textContent = '×';
      b.append(img, n, x);
      st.tray.appendChild(b);
    }
  }
  // The message was sent: its pictures leave the tray (and stay viewable through "[Image #N]").
  function sent(entry) {
    const st = entry.pics;
    if (!st || !st.items.length) return;
    st.items = st.items.filter((x) => !x.num && !x.path);
    render(entry);
  }

  // ---- viewing
  function openPath(p) {
    if (p && window.rlPlayVideo) window.rlPlayVideo(p);
  }
  async function openPic(pic) {
    if (!pic) return;
    if (pic.path) return openPath(pic.path);
    if (!pic.src || !window.api.clSaveImage) return;
    // a picture from the transcript (a data: URL): save it once, then show it like any other
    const m = /^data:image\/(\w+);base64,(.*)$/.exec(pic.src);
    if (!m) return;
    const bin = atob(m[2]), bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    const p = await window.api.clSaveImage(bytes, m[1] === 'jpeg' ? 'jpg' : m[1]);
    if (p) { pic.path = p; openPath(p); }
  }

  // Older pictures: the session's transcript has each message's "[Image #N]" text with its
  // pictures, in the same order.
  async function lookUp(entry, num) {
    const st = state(entry);
    if (st.nums.has(num)) return st.nums.get(num);
    if (Date.now() - st.looked < 3000 || !window.api.clTranscript) return null;
    st.looked = Date.now();
    const id = entry.session && entry.session.sessionId;
    const learn = (records) => {
      for (const r of records || []) {
        if (r.k !== 'user' || !r.parts) continue;
        const imgs = r.parts.filter((p) => p.t === 'img').map((p) => p.src);
        const nums = tokensIn(r.parts.filter((p) => p.t === 'text').map((p) => p.v).join('\n'));
        nums.forEach((n, i) => { if (imgs[i] && !st.nums.has(n)) st.nums.set(n, { src: imgs[i] }); });
      }
    };
    try {
      let res = await window.api.clTranscript(id, 0);
      learn(res && res.records);
      for (let i = 0; i < 6 && !st.nums.has(num) && res && res.start > 0 && window.api.clTranscriptBefore; i++) {
        res = await window.api.clTranscriptBefore(id, res.start);
        learn(res && res.records);
      }
    } catch {}
    return st.nums.get(num) || null;
  }

  let pop = null;
  function showPop(e, pic) {
    hidePop();
    const src = pic.path ? fileUrl(pic.path) : pic.src;
    if (!src) return;
    pop = document.createElement('div');
    pop.className = 'rl-tpic-pop';
    const img = document.createElement('img');
    img.alt = '';
    img.src = src;
    pop.appendChild(img);
    document.body.appendChild(pop);
    const w = 260, h = 200, x = Math.min(e.clientX + 12, innerWidth - w - 8), y = e.clientY - h - 14 > 8 ? e.clientY - h - 14 : e.clientY + 18;
    pop.style.left = Math.max(8, x) + 'px';
    pop.style.top = y + 'px';
  }
  function hidePop() { if (pop) { pop.remove(); pop = null; } }

  // "[Image #N]" as a link: cells, not string positions, so wide characters earlier in the line
  // don't shift it
  function linkProvider(entry) {
    return {
      provideLinks(y, done) {
        const line = entry.terminal.buffer.active.getLine(y - 1);
        if (!line) return done(undefined);
        let text = '';
        const cellAt = [];
        for (let i = 0; i < line.length; i++) {
          const cell = line.getCell(i);
          if (!cell || cell.getWidth() === 0) continue;
          const ch = cell.getChars() || ' ';
          for (let k = 0; k < ch.length; k++) cellAt.push(i);
          text += ch;
        }
        const links = [];
        for (const m of text.matchAll(TOKEN)) {
          const num = Number(m[1]);
          const start = cellAt[m.index], end = cellAt[m.index + m[0].length - 1];
          if (start == null || end == null) continue;
          links.push({
            range: { start: { x: start + 1, y }, end: { x: end + 1, y } },
            text: m[0],
            decorations: { underline: true, pointerCursor: true },
            hover: (e) => { lookUp(entry, num).then((pic) => { if (pic) showPop(e, pic); }); },
            leave: hidePop,
            activate: () => { hidePop(); lookUp(entry, num).then((pic) => { if (pic) openPic(pic); else if (window.smToast) window.smToast('Image #' + num + ' isn’t in this session’s saved history.'); }); },
          });
        }
        done(links.length ? links : undefined);
      },
    };
  }

  // Called for every terminal when it is created.
  function attach(entry) {
    const t = entry.terminal;
    let pending = 0;
    const parsed = t.onWriteParsed(() => {
      if (!entry.pics || !entry.pics.items.length) return;
      // at most every 150 ms: Claude redraws often, so waiting for quiet could wait forever
      if (!pending) pending = setTimeout(() => { pending = 0; scan(entry); }, 150);
    });
    const data = t.onData((d) => { if (d === '\r') setTimeout(() => sent(entry), 50); });
    const links = t.registerLinkProvider(linkProvider(entry));
    return {
      dispose() {
        parsed.dispose(); data.dispose(); links.dispose(); hidePop();
        clearTimeout(pending);
        if (entry.pics) { clearTimeout(entry.pics.timer); if (entry.pics.tray) entry.pics.tray.remove(); }
      },
    };
  }

  window.rlTermImages = { attach, pasted, drop };
  if (typeof module !== 'undefined') module.exports = { tokensIn };
})();
