// Relay Session Manager chat view: shows a Claude Code session as a conversation instead of a
// terminal. The conversation is read from the session's own transcript (~/.claude/projects/
// <folder>/<id>.jsonl); Claude Code keeps running in the terminal underneath, the message box
// (cl-composer.js) types into it, and the prompts Claude Code draws in the terminal (permission
// questions, menus) are mirrored as cards with buttons. A Chat / Terminal switch shows the raw
// terminal whenever it is needed.
(() => {
  'use strict';
  if (window.__clChat) return;
  window.__clChat = true;

  const MODE_KEY = 'clChatMode:'; // + sessionId -> 'chat' | 'terminal' | 'split'
  // Split (terminal on the left, chat beside it on the right) exists in the Rust build, where it is the default.
  const SPLIT_OK = !!window.__rlShim;
  const MODES = SPLIT_OK ? ['chat', 'terminal', 'split'] : ['chat', 'terminal'];
  // A session's view: its own choice, else Settings → Open sessions in, else the build's default.
  function modeOf(id) {
    const saved = id ? localStorage.getItem(MODE_KEY + id) : null;
    if (MODES.includes(saved)) return saved;
    let open = null; try { open = JSON.parse(localStorage.smUi || '{}').openIn; } catch {}
    if (MODES.includes(open)) return open;
    return SPLIT_OK ? 'split' : 'chat';
  }
  window.clModeOf = modeOf;
  const IMAGE = /\.(png|jpe?g|gif|webp|bmp|svg)$/i;
  const VIDEO = /\.(mp4|m4v|webm|mov|mkv|ogv)$/i;
  const AUDIO = /\.(mp3|wav|m4a|aac|flac|ogg|oga|opus|weba)$/i;
  const MEDIA = (p) => VIDEO.test(p) || AUDIO.test(p);
  const store = new Map(); // sessionId -> state
  let root = null, tabs = null, shownFor = null, polling = false, lastPoll = 0;

  const globals = () => {
    try {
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
  // Like activeEntry, but a stopped session still counts: its conversation stays readable.
  const viewEntry = () => {
    const g = globals();
    if (!g || g.grid || !g.active) return null;
    const entry = g.sessions.get(g.active);
    if (!entry || !entry.terminal || !entry.element || !entry.element.classList.contains('visible')) return null;
    return { id: g.active, entry };
  };
  const send = (id, data) => { try { window.api.sendInput(id, data); } catch {} };
  const esc = (s) => String(s == null ? '' : s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
  const el = (tag, cls, html) => { const e = document.createElement(tag); if (cls) e.className = cls; if (html != null) e.innerHTML = html; return e; };
  // window.rlFileUrl: set by the Rust app, whose webview can't load file:/// URLs
  const fileUrl = (p) => {
    if (window.rlFileUrl) return window.rlFileUrl(p);
    const parts = String(p).replace(/\\/g, '/').split('/');
    return 'file:///' + parts.map((x, i) => (i === 0 && /^[a-z]:$/i.test(x) ? x : encodeURIComponent(x))).join('/');
  };
  const svg = (d, w = 14, sw = 2.2) => '<svg width="' + w + '" height="' + w + '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="' + sw + '" stroke-linecap="round" stroke-linejoin="round">' + d + '</svg>';
  const ICON = {
    chev: svg('<path d="M9 6l6 6-6 6"/>', 11, 3),
    image: svg('<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="1.8"/><path d="M21 15l-5-5L5 21"/>'),
    video: svg('<rect x="2" y="5" width="15" height="14" rx="2"/><path d="M17 10l5-3v10l-5-3z"/>'),
    file: svg('<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>'),
  };

  // ------------------------------------------------------------------ markdown
  // absolute paths: C:\ or C:/ (not the "s:/" inside https://), \\server, and macOS/Linux roots
  const ABS_START = /^(?:[A-Za-z]:[\\/]|\\\\|\/(?:Users|home|Volumes|Applications|private|tmp|opt|var|etc|mnt)\/)/;
  const PATH_RE = /(?:(?<![A-Za-z0-9_/.:-])[A-Za-z]:[\\/]|(?<![\w\\])\\\\|(?<![\w/.:~-])\/(?:Users|home|Volumes|Applications|private|tmp|opt|var|etc|mnt)\/)[^\s<>"'`|*?]*[^\s<>"'`|*?.,;:)\]]/g;
  // relative names (`style.css`, `src/app.js`) are resolved against the session's folder
  function absPath(p) {
    if (ABS_START.test(p)) return p;
    const root = window.rlRoot ? window.rlRoot() : '';
    if (!root) return p;
    const sep = root.includes('\\') ? '\\' : '/';
    return root.replace(/[\\/]+$/, '') + sep + p.replace(/^\.[\\/]/, '').split(/[\\/]/).join(sep);
  }
  const fileOpenPref = () => { try { return JSON.parse(localStorage.smUi || '{}').fileOpen || 'editor'; } catch { return 'editor'; } };
  function preview(p) {
    const here = activeEntry();
    try { if (here && typeof openFileInPanel === 'function') openFileInPanel(here.id, p); } catch {} // eslint-disable-line no-undef
  }
  async function openPath(p0) {
    const p = absPath(p0);
    const tt = window.smToast || (() => {});
    let kind = null; try { kind = (await window.api.rlPathKind(p)).kind; } catch {}
    if (!kind) { tt('Can\'t find ' + p0); return; }
    if (kind === 'dir') { try { window.api.rlOpenFile ? window.api.rlOpenFile(p) : window.api.openPath(p); } catch {} return; }
    const how = fileOpenPref();
    if (how !== 'app' && (MEDIA(p) || IMAGE.test(p))) { playVideo(p); return; }
    if (how === 'app') { Promise.resolve(window.api.rlOpenFile ? window.api.rlOpenFile(p) : window.api.openPath(p)).then((r) => { if (r && r.error) tt('Could not open: ' + r.error); }); return; }
    if (how === 'editor' && window.rlOpenInEditor && !IMAGE.test(p)) { window.rlOpenInEditor(p); return; }
    preview(p);
  }
  // Pictures, videos and audio open in a viewer of their own: nothing else (terminal redraws, panels) can close it.
  let closePlayer = null;
  function playVideo(p) {
    const audio = AUDIO.test(p), image = IMAGE.test(p);
    if (closePlayer) closePlayer();
    const box = el('div', 'cc-player');
    box.innerHTML = '<div class="cc-player-card"><div class="cc-player-h"><span title="' + esc(p) + '">' + esc(p.split(/[\\/]/).pop()) + '</span>'
      + '<button data-c="reveal">Show in folder</button><button data-c="ext">Open in app</button><button data-c="x" title="Close (Esc)">×</button></div>'
      + (image ? '<img alt="" data-path="' + esc(p) + '" src="' + esc(fileUrl(p)) + '">'
        : audio ? '<audio controls autoplay data-path="' + esc(p) + '" src="' + esc(fileUrl(p)) + '"></audio>'
        : '<video controls autoplay data-path="' + esc(p) + '" src="' + esc(fileUrl(p)) + '"></video>') + '</div>';
    if (audio) box.classList.add('audio');
    if (image) box.classList.add('image');
    document.body.appendChild(box);
    const v = box.querySelector('video, audio, img');
    v.addEventListener('error', () => { const tt = window.smToast || (() => {}); tt(image ? 'This picture can’t be shown here. Opening it in your photo app.' : audio ? 'This audio can’t play here. Opening it in your audio app.' : 'This video can’t play here. Opening it in your video app.'); close(); try { window.api.rlOpenFile(p); } catch {} });
    const key = (e) => { if (e.key === 'Escape' && !document.fullscreenElement) { e.preventDefault(); e.stopPropagation(); close(); } };
    function close() { try { if (v.pause) v.pause(); } catch {} box.remove(); document.removeEventListener('keydown', key, true); if (closePlayer === close) closePlayer = null; }
    closePlayer = close;
    document.addEventListener('keydown', key, true);
    box.addEventListener('mousedown', (e) => { if (e.target === box) close(); });
    box.addEventListener('click', (e) => {
      const b = e.target.closest('button'); if (!b) return;
      if (b.dataset.c === 'x') close();
      else if (b.dataset.c === 'reveal') { try { window.api.clReveal(p); } catch {} }
      else if (b.dataset.c === 'ext') { try { if (v.pause) v.pause(); window.api.rlOpenFile(p); } catch {} }
    });
  }
  window.rlPlayVideo = playVideo;
  function inline(text) {
    // text is raw; returns html. Code spans are set aside first so nothing inside
    // them is touched, while bold/italic can still wrap them (**`GET /x` returns…**).
    const keep = []; const hold = (html) => '\u0000' + (keep.push(html) - 1) + '\u0000';
    let h = esc(String(text).replace(/`([^`\n]+)`/g, (m, code) => hold(ABS_START.test(code.trim()) || REL_FILE.test(code.trim()) ? fileLink(code.trim(), true) : '<code>' + esc(code) + '</code>')));
    // links become placeholders too, so the file-path pass can't touch them
    h = h.replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g, (m, t, u) => hold('<a href="' + u + '" target="_blank" rel="noopener">' + t + '</a>'));
    // [name](file:///G:/My%20Drive/x.mp4), [name](<G:\My Drive\x.mp4>), [name](C:\x\y.txt) and bare file:/// URLs: links to the file
    h = h.replace(/\[([^\]]+)\]\(\s*(?:&lt;((?:file:\/\/|[A-Za-z]:[\\/]|\\\\).+?)&gt;|((?:file:\/\/|[A-Za-z]:[\\/]|\\\\)[^)]*?))\s*\)/g, (m, t, a, b) => { const p = filePathOf(a || b); return p ? hold(fileLink(p, false, t)) : m; });
    h = h.replace(/(^|[\s(])(file:\/\/[^\s<\u0000]+[^\s<\u0000.,;:)])/g, (m, pre, u) => { const p = filePathOf(u); return p ? pre + hold(fileLink(p, false)) : m; });
    h = h.replace(/\*\*([^*]+?)\*\*/g, '<strong>$1</strong>');
    h = h.replace(/(^|[\s(])\*([^*\s][^*]*)\*(?=[\s).,!?:;]|$)/g, '$1<em>$2</em>');
    h = h.replace(/(^|[\s(])(https?:\/\/[^\s<\u0000]+[^\s<\u0000.,;:)])/g, (m, pre, u) => pre + hold('<a href="' + u + '" target="_blank" rel="noopener">' + u + '</a>'));
    h = h.replace(PATH_RE, (m) => fileLink(m.replace(/&amp;/g, '&'), false));
    return h.replace(/\u0000(\d+)\u0000/g, (m, i) => keep[+i]);
  }
  const REL_FILE = /^(?:\.{1,2}[\\/])?(?:[\w@.\-]+[\\/])*[\w@\-][\w@.\-]*\.(?:js|mjs|cjs|jsx|ts|tsx|json|md|mdx|css|scss|sass|less|html?|py|lua|rs|go|java|kt|swift|c|h|cc|cpp|hpp|cs|rb|php|sh|ps1|bat|cmd|ya?ml|toml|xml|txt|sql|vue|svelte|dart|env|ini|cfg|conf|gradle|lock|csv|log|png|jpe?g|gif|svg|webp|mp4|webm|mov|mkv|pdf|docx?|xlsx?|pptx?|odt|rtf|mp3|wav|m4a|flac|ogg|opus|aac|zip)$/i;
  function fileLink(p, code, label) {
    const name = p.split(/[\\/]/).pop();
    return '<a class="cc-path' + (code ? ' code' : '') + '" data-path="' + esc(p) + '" title="' + esc(p) + '">' + (label != null ? label : esc(name || p)) + '</a>';
  }
  // a file:/// URL (or a plain path) from html-escaped text -> a local path
  function filePathOf(u) {
    let s = String(u).replace(/&amp;/g, '&').trim();
    if (/^file:/i.test(s)) {
      const unc = /^file:\/\/(?!\/)(?!localhost\/)[^/]/i.test(s);   // file://server/share/x
      s = s.replace(/^file:\/\/(?:localhost)?\/?/i, '');
      try { s = decodeURIComponent(s); } catch {}
      if (unc) s = '\\\\' + s.replace(/\//g, '\\');
      else if (/^[A-Za-z]:\//.test(s)) s = s.replace(/\//g, '\\');
      else if (!/^[A-Za-z]:/.test(s)) s = '/' + s;
    }
    return ABS_START.test(s) ? s : null;
  }
  function mediaFor(html) {
    // Pictures and videos named in a block are shown under it.
    const seen = new Set(), out = [];
    html.replace(/data-path="([^"]+)"/g, (m, p) => {
      const path = p.replace(/&amp;/g, '&').replace(/&quot;/g, '"').replace(/&lt;/g, '<').replace(/&gt;/g, '>');
      if (seen.has(path)) return m;
      seen.add(path);
      if (IMAGE.test(path)) out.push('<div class="cc-media"><img loading="lazy" src="' + esc(fileUrl(path)) + '" data-path="' + esc(path) + '" alt="" onerror="this.parentNode.remove()"></div>');
      else if (AUDIO.test(path)) out.push('<div class="cc-media cc-aud"><audio controls preload="metadata" data-path="' + esc(path) + '" src="' + esc(fileUrl(path)) + '" onerror="this.parentNode.remove()"></audio></div>');
      else if (VIDEO.test(path)) out.push('<div class="cc-media cc-vid"><video controls preload="metadata" data-path="' + esc(path) + '" src="' + esc(fileUrl(path)) + '#t=0.1" onerror="this.parentNode.remove()"></video><button type="button" class="cc-fs" title="Full screen (or double-click the video)"><svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></svg></button></div>');
      return m;
    });
    return out.join('');
  }
  function markdown(src) {
    const lines = String(src).replace(/\r\n/g, '\n').split('\n');
    let html = '', i = 0;
    const isTableSep = (l) => /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(l);
    const cells = (l) => l.trim().replace(/^\||\|$/g, '').split('|').map((c) => c.trim());
    while (i < lines.length) {
      const line = lines[i];
      const fence = line.match(/^\s*```\s*([\w+-]*)/);
      if (fence) {
        const buf = []; i++;
        while (i < lines.length && !/^\s*```/.test(lines[i])) buf.push(lines[i++]);
        i++;
        html += '<pre class="cc-code">' + (fence[1] ? '<span class="cc-lang">' + esc(fence[1]) + '</span>' : '') + '<code>' + buf.map((l) => { const m = l.match(/^(\s*)((?:[A-Za-z]:[\\/]|\\\\)[^<>"|*?\n]*[^<>"|*?\s.,;:])\s*$/); return m ? esc(m[1]) + '<a class="cc-path code" data-path="' + esc(m[2]) + '" title="' + esc(m[2]) + '">' + esc(m[2]) + '</a>' : esc(l); }).join('\n') + '</code></pre>';
        continue;
      }
      if (!line.trim()) { i++; continue; }
      const hd = line.match(/^(#{1,6})\s+(.*)$/);
      if (hd) { const n = Math.min(hd[1].length + 2, 6); html += '<h' + n + '>' + inline(hd[2]) + '</h' + n + '>'; i++; continue; }
      if (/^\s*(-{3,}|\*{3,}|_{3,})\s*$/.test(line)) { html += '<hr>'; i++; continue; }
      if (line.includes('|') && i + 1 < lines.length && isTableSep(lines[i + 1])) {
        const head = cells(line); i += 2;
        let t = '<div class="cc-table"><table><thead><tr>' + head.map((c) => '<th>' + inline(c) + '</th>').join('') + '</tr></thead><tbody>';
        while (i < lines.length && lines[i].includes('|') && lines[i].trim()) { t += '<tr>' + cells(lines[i]).map((c) => '<td>' + inline(c) + '</td>').join('') + '</tr>'; i++; }
        html += t + '</tbody></table></div>';
        continue;
      }
      if (/^\s*>/.test(line)) {
        const buf = [];
        while (i < lines.length && /^\s*>/.test(lines[i])) buf.push(lines[i++].replace(/^\s*>\s?/, ''));
        html += '<blockquote>' + markdown(buf.join('\n')) + '</blockquote>';
        continue;
      }
      const li = line.match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/);
      if (li) {
        const ordered = /\d/.test(li[2]);
        let t = ordered ? '<ol>' : '<ul>';
        while (i < lines.length) {
          const m = lines[i].match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/);
          if (!m) {
            if (lines[i].trim() && /^\s{2,}/.test(lines[i])) { t = t.replace(/<\/li>$/, ' ' + inline(lines[i].trim()) + '</li>'); i++; continue; }
            break;
          }
          t += '<li' + (m[1].length >= 2 ? ' class="sub"' : '') + '>' + inline(m[3]) + '</li>';
          i++;
        }
        html += t + (ordered ? '</ol>' : '</ul>');
        continue;
      }
      const buf = [];
      while (i < lines.length && lines[i].trim() && !/^\s*```/.test(lines[i]) && !/^#{1,6}\s/.test(lines[i]) && !/^(\s*)([-*+]|\d+[.)])\s+/.test(lines[i]) && !/^\s*>/.test(lines[i]) && !(lines[i].includes('|') && i + 1 < lines.length && isTableSep(lines[i + 1]))) buf.push(lines[i++]);
      if (!buf.length) { html += '<p>' + inline(lines[i++]) + '</p>'; continue; }
      html += '<p>' + buf.map(inline).join('<br>') + '</p>';
    }
    return html;
  }

  // ------------------------------------------------------------------ tools
  const CAT = {
    Read: 'read', Glob: 'search', Grep: 'search', LS: 'search',
    Edit: 'edit', MultiEdit: 'edit', Write: 'write', NotebookEdit: 'edit',
    Bash: 'run', PowerShell: 'run', BashOutput: 'run', KillShell: 'run',
    WebFetch: 'web', WebSearch: 'web', Agent: 'agent', Task: 'agent',
  };
  const WORDS = {
    read: ['Read 1 file', 'Read # files'], search: ['1 search', '# searches'], edit: ['Edited 1 file', 'Edited # files'],
    write: ['Wrote 1 file', 'Wrote # files'], run: ['Ran 1 command', 'Ran # commands'], web: ['1 web lookup', '# web lookups'],
    agent: ['1 agent', '# agents'], other: ['Used 1 tool', 'Used # tools'],
  };
  function toolLabel(name) {
    if (/^mcp__/.test(name)) return name.split('__').slice(2).join(' ').replace(/_/g, ' ') || 'Tool';
    return name;
  }
  function toolWhat(name, input) {
    input = input || {};
    const s = (v) => (v == null ? '' : String(v));
    if (input.command) return s(input.command);
    if (input.file_path) return s(input.file_path);
    if (input.notebook_path) return s(input.notebook_path);
    if (input.pattern) return s(input.pattern) + (input.path ? '   in ' + s(input.path) : '');
    if (input.url) return s(input.url);
    if (input.query) return s(input.query);
    if (input.description) return s(input.description);
    if (input.skill) return s(input.skill);
    if (name === 'TodoWrite') return 'Updated the to-do list';
    for (const v of Object.values(input)) if (typeof v === 'string' && v.trim()) return v.split('\n')[0];
    return '';
  }

  // ------------------------------------------------------------------ state + rendering
  // What a session used: skills, plugin / MCP tools, files Claude wrote, published artifacts.
  const SKIP_CMDS = new Set(['model', 'effort', 'remote-control', 'clear', 'compact', 'resume', 'login', 'logout', 'config', 'help', 'exit', 'cost', 'status', 'mcp', 'plugin', 'plugins', 'agents', 'memory', 'permissions', 'init', 'rc', 'context', 'usage', 'rewind', 'ide', 'doctor', 'theme', 'vim', 'fast', 'add-dir']);
  function newUsed() { return { skills: new Map(), tools: new Map(), files: new Map(), links: new Map(), toolNames: new Map(), n: 0 }; }
  const bump = (m, k, extra) => { const o = m.get(k) || Object.assign({ count: 0 }, extra || {}); o.count++; o.at = Date.now(); m.delete(k); m.set(k, o); };
  function noteTool(st, p) {
    const u = st.used, n = p.name || '', inp = p.input || {};
    u.toolNames.set(p.id, n); u.n++;
    if (n === 'Skill' && inp.skill) bump(u.skills, String(inp.skill).replace(/^\//, ''));
    else if (/^mcp__/.test(n)) { const srv = n.split('__')[1] || n; bump(u.tools, srv.replace(/^plugin_[^_]+_/, '').replace(/^claude_ai_/, '')); }
    if (/^(Write|Edit|MultiEdit|NotebookEdit)$/.test(n) && inp.file_path) bump(u.files, String(inp.file_path), { made: n === 'Write' });
  }
  function noteResult(st, p) {
    const n = st.used.toolNames.get(p.id) || '';
    if (/claude-artifacts__(publish|edit_version)/.test(n)) { const m = String(p.v || '').match(/https:\/\/claude\.ai\/[^\s"')\]]+/); if (m) bump(st.used.links, m[0], { title: (String(p.v).match(/"title"\s*:\s*"([^"]+)"/) || [])[1] || '' }); }
  }
  function noteUserText(st, t) {
    const m = String(t || '').match(/<command-name>\/?([\w:.\-]+)<\/command-name>/);
    if (m && !SKIP_CMDS.has(m[1])) bump(st.used.skills, m[1]);
  }
  window.clChatUsage = (id) => { const st = store.get(id); return st ? st.used : null; };
  function stateFor(id) {
    let st = store.get(id);
    if (!st) {
      st = { id, offset: 0, missing: false, loaded: false, view: el('div', 'cc-thread'), used: newUsed(), turn: null, group: null, steps: new Map(), lastKind: null, fresh: null };
      store.set(id, st);
    }
    return st;
  }
  // Speed: only the newest turns stay in the page; older ones wait in memory behind a
  // "Show earlier" row. Sessions not looked at for a while are dropped and re-read on return.
  const KEEP_TURNS = 120, MORE_STEP = 60, EVICT_MS = 10 * 60 * 1000;
  function trim(st) {
    const turns = st.view.querySelectorAll(':scope > .cc-turn, :scope > .cc-divider');
    const extra = turns.length - KEEP_TURNS;
    if (extra <= 0) return;
    if (!st.hidden) st.hidden = [];
    for (let k = 0; k < extra; k++) { st.hidden.push(turns[k]); turns[k].remove(); }
    moreRow(st);
  }
  function moreRow(st) {
    if (!st.more) {
      st.more = el('button', 'cc-more');
      st.more.addEventListener('click', () => {
        const s = scroller(), before = s.scrollHeight, top0 = s.scrollTop;
        if (!(st.hidden && st.hidden.length) && st.headStart > 0) return loadOlder(st);
        const take = st.hidden.splice(Math.max(0, st.hidden.length - MORE_STEP));
        const frag = document.createDocumentFragment();
        for (const n of take) frag.appendChild(n);
        st.more.after(frag);
        moreRow(st);
        if (s.scrollTop === top0) s.scrollTop += s.scrollHeight - before;   // anchoring already kept the place unless you were at the very top
      });
    }
    const n = st.hidden ? st.hidden.length : 0;
    if (!n && !(st.headStart > 0)) { st.more.remove(); return; }
    st.more.textContent = n ? 'Show ' + Math.min(n, MORE_STEP) + ' earlier of ' + n : (st.loadingOlder ? 'Loading earlier messages\u2026' : 'Show earlier messages');
    if (st.more.parentNode !== st.view) st.view.prepend(st.more);
  }
  // long sessions: read the next older part of the history from disk and put it above what's shown
  async function loadOlder(st) {
    if (st.loadingOlder || !window.api.clTranscriptBefore) return;
    st.loadingOlder = true; moreRow(st);
    try {
      const res = await window.api.clTranscriptBefore(st.id, st.headStart);
      if (!res || res.error) { st.headStart = 0; return; }
      const tmp = { id: st.id, view: el('div', 'cc-thread'), used: newUsed(), turn: null, group: null, steps: new Map(), lastKind: null, fresh: null };
      for (const r of res.records || []) { try { apply(tmp, r); } catch (err) { console.warn('[cl-chat] older record', err); } }
      st.headStart = res.start || 0;
      const s = scroller(), before = s ? s.scrollHeight : 0, top0 = s ? s.scrollTop : 0;
      const frag = document.createDocumentFragment(); while (tmp.view.firstChild) frag.appendChild(tmp.view.firstChild);
      st.more.after(frag);
      if (s && s.scrollTop === top0) s.scrollTop += s.scrollHeight - before;   // keep what you were reading in place
    } finally { st.loadingOlder = false; moreRow(st); }
  }
  function evict() {
    const g = globals();
    for (const [id, st] of store) {
      if (id === shownFor) { st.seen = Date.now(); continue; }
      if (!g || !g.sessions.has(id) || Date.now() - (st.seen || 0) > EVICT_MS) store.delete(id);
    }
  }
  setInterval(evict, 60 * 1000);

  function startTurn(st, who) {
    const t = el('div', 'cc-turn ' + who);
    t.appendChild(el('div', 'cc-who', '<i></i>' + (who === 'you' ? '<span class="nm">You</span><button class="cc-rw" type="button" title="Rewind to before this message"><svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12a9 9 0 1 0 3-6.7"/><path d="M3 4v5h5"/></svg><span>Rewind</span></button>' : '<span class="nm">' + esc(st.runtime && st.runtime !== 'claude' && window.smAgentLabel ? window.smAgentLabel(st.runtime) : 'Claude') + '</span>')));
    st.view.appendChild(t);
    st.turn = t; st.group = null; st.lastKind = who;
    return t;
  }
  function claudeTurn(st) { return st.lastKind === 'claude' && st.turn ? st.turn : startTurn(st, 'claude'); }
  function updateGroup(group) {
    const counts = {};
    for (const step of group.querySelectorAll('.cc-step')) counts[step.dataset.cat] = (counts[step.dataset.cat] || 0) + 1;
    const txt = Object.entries(counts).map(([c, n]) => (n === 1 ? WORDS[c][0] : WORDS[c][1].replace('#', n))).join(' · ');
    const running = group.querySelector('.cc-step.running');
    group.querySelector('.cc-sum').innerHTML = ICON.chev + '<span>' + esc(txt) + '</span>' + (running ? '<em>running</em>' : '');
    group.classList.toggle('err', !!group.querySelector('.cc-step.err'));
  }
  // Agents Claude starts (the Agent tool: subagents, forks) get their own card, as the terminal
  // shows them: type, task, running/done, what the agent is doing now and how far it got.
  // The card opens to the instructions it was given and the answer it sent back.
  const AGENT_TOOLS = new Set(['Agent', 'Task']);
  function agentType(t) { t = String(t || ''); return t === 'fork' ? 'Fork' : t ? t.replace(/^[a-z]/, (c) => c.toUpperCase()) : 'Agent'; }
  function addAgent(st, part) {
    const turn = claudeTurn(st); st.group = null;
    const inp = part.input || {};
    const card = el('div', 'cc-act cc-agent running');
    card.dataset.tool = part.id;
    card.innerHTML = '<button class="cc-sum" type="button">' + ICON.chev + '<span class="cc-key">' + esc(agentType(inp.subagent_type)) + '</span>'
      + '<span class="cc-agent-desc">' + esc(String(inp.description || 'Agent')) + '</span><span class="cc-agent-state"><em>running</em></span></button>'
      + '<div class="cc-agent-now"></div>'
      + '<div class="cc-steps">' + (inp.prompt ? '<div class="cc-agent-lbl">Instructions</div><pre class="cc-out">' + esc(String(inp.prompt)) + '</pre>' : '') + '</div>';
    turn.appendChild(card);
    st.steps.set(part.id, { step: card, group: null, agent: true });
    setTimeout(pollAgents, 50);
  }
  function agentDone(card, err) {
    if (!card.classList.contains('running')) return;
    card.classList.remove('running');
    if (err) card.classList.add('err');
    card.querySelector('.cc-agent-state').textContent = err ? 'failed' : 'done';
  }
  function agentResult(hit, part) {
    const card = hit.step, v = String(part.v || '').replace(/\s+$/, '');
    // A background agent answers at once with "launched"; it is done when its own record says so.
    const launched = /^Async agent launched/i.test(v) || /agentId:\s*\S+.*\(?running in background/i.test(v);
    if (!launched) {
      if (v && !card.querySelector('.cc-agent-res')) card.querySelector('.cc-steps').insertAdjacentHTML('beforeend', '<div class="cc-agent-lbl">Answer</div><pre class="cc-out cc-agent-res">' + esc(v) + '</pre>');
      agentDone(card, part.err);
    }
  }
  const ago = (ms) => { const s = Math.max(0, Math.round(ms / 1000)); return s < 60 ? s + 's' : s < 3600 ? Math.floor(s / 60) + 'm ' + (s % 60) + 's' : Math.floor(s / 3600) + 'h ' + Math.floor((s % 3600) / 60) + 'm'; };
  let agentBusy = false;
  async function pollAgents() {
    const id = shownFor, st = id && store.get(id);
    if (agentBusy || !st || !window.api.clAgents || document.hidden) return;
    const cards = st.view.querySelectorAll('.cc-agent');
    if (!cards.length || ![...cards].some((c) => c.classList.contains('running') || !c.dataset.seen)) return;
    agentBusy = true;
    try {
      const list = await window.api.clAgents(id);
      const byTool = new Map((list || []).map((a) => [a.toolUseId, a]));
      for (const card of cards) {
        const a = byTool.get(card.dataset.tool);
        card.dataset.seen = '1';
        if (!a) continue;
        if (a.finished) agentDone(card, false);
        const now = card.querySelector('.cc-agent-now');
        const t0 = a.startedAt ? Date.parse(a.startedAt) : 0, t1 = a.finished && a.updatedAt ? Date.parse(a.updatedAt) : Date.now();
        const bits = [];
        if (a.steps) bits.push(a.steps + (a.steps === 1 ? ' step' : ' steps'));
        if (t0) bits.push(ago(t1 - t0));
        if (a.model) bits.push(String(a.model).replace(/^claude-/, '').replace(/-\d{8}$/, ''));
        const doing = card.classList.contains('running') ? (a.last ? '<span class="cc-key">' + esc(toolLabel(a.last.name)) + '</span><code>' + esc(a.last.what || '') + '</code>' : '<code>Starting…</code>') : '';
        const html = doing + '<span class="cc-agent-meta">' + esc(bits.join(' · ')) + '</span>';
        if (now._html !== html) { now._html = html; now.innerHTML = html; }
      }
    } catch (err) { console.warn('[cl-chat] agents', err); } finally { agentBusy = false; }
  }
  setInterval(pollAgents, 2000);
  function addTool(st, part) {
    if (AGENT_TOOLS.has(part.name)) { addAgent(st, part); return; }
    const turn = claudeTurn(st);
    if (!st.group || st.group.parentNode !== turn || turn.lastElementChild !== st.group) {
      st.group = el('div', 'cc-act');
      st.group.appendChild(el('button', 'cc-sum'));
      st.group.appendChild(el('div', 'cc-steps'));
      turn.appendChild(st.group);
    }
    const cat = CAT[part.name] || 'other';
    const what = toolWhat(part.name, part.input);
    const step = el('div', 'cc-step running');
    step.dataset.cat = cat;
    const isPath = ABS_START.test(what);
    step.innerHTML = '<div class="cc-step-h"><span class="cc-key">' + esc(toolLabel(part.name)) + '</span>'
      + (isPath ? fileLink(what, true) : '<code>' + esc(what.length > 400 ? what.slice(0, 400) + '…' : what) + '</code>') + '</div>';
    if (part.name === 'Edit' && part.input && typeof part.input.old_string === 'string') {
      const diff = el('pre', 'cc-diff');
      const lines = [];
      for (const l of String(part.input.old_string).split('\n').slice(0, 30)) lines.push('<del>- ' + esc(l) + '</del>');
      for (const l of String(part.input.new_string || '').split('\n').slice(0, 30)) lines.push('<ins>+ ' + esc(l) + '</ins>');
      diff.innerHTML = lines.join('\n');
      step.appendChild(diff);
    }
    st.group.querySelector('.cc-steps').appendChild(step);
    st.steps.set(part.id, { step, group: st.group });
    updateGroup(st.group);
    if (isPath && (part.name === 'Write' || part.name === 'Edit') && (IMAGE.test(what) || MEDIA(what))) turn.insertAdjacentHTML('beforeend', mediaFor(fileLink(what)));
  }
  // Files Claude sends you (screenshots, GIFs, reports) show right in the chat: pictures and GIFs
  // inline, videos as players, anything else as a file you can click to open.
  function sentFiles(st, input) {
    const turn = claudeTurn(st); st.group = null;
    const box = el('div', 'cc-files');
    if (input.caption) box.appendChild(el('div', 'cc-files-cap', esc(String(input.caption))));
    const media = [], other = [];
    for (const f of input.files.map(String)) ((IMAGE.test(f) || MEDIA(f)) ? media : other).push(f);
    if (media.length) box.insertAdjacentHTML('beforeend', '<div class="cc-files-media' + (media.length > 1 ? ' two' : '') + '">' + mediaFor(media.map((f) => fileLink(f)).join(' ')) + '</div>');
    if (other.length) box.insertAdjacentHTML('beforeend', '<div class="cc-files-list">' + other.map((f) => '<span class="cc-file">' + fileLink(f) + '</span>').join('') + '</div>');
    turn.appendChild(box);
  }
  function addResult(st, part) {
    const hit = st.steps.get(part.id);
    if (!hit) return;
    if (hit.agent) { agentResult(hit, part); return; }
    hit.step.classList.remove('running');
    if (part.err) hit.step.classList.add('err');
    const v = String(part.v || '').replace(/\s+$/, '');
    if (v && !hit.step.querySelector('.cc-out')) {
      const pre = el('pre', 'cc-out');
      pre.textContent = v;
      hit.step.appendChild(pre);
    }
    updateGroup(hit.group);
  }
  function userText(st, text, images) {
    const raw = String(text || '');
    const cmd = raw.match(/<command-name>([^<]*)<\/command-name>/);
    if (cmd && /^\/(model|effort|remote-control|compact)$/.test(cmd[1].trim())) return;
    if (cmd) {
      const args = (raw.match(/<command-args>([\s\S]*?)<\/command-args>/) || [])[1] || '';
      const t = startTurn(st, 'you');
      t.appendChild(el('div', 'cc-cmd', esc(cmd[1].trim() + (args.trim() ? ' ' + args.trim() : ''))));
      return;
    }
    const out = raw.match(/<local-command-stdout>([\s\S]*?)<\/local-command-stdout>/);
    if (out) {
      const clean = out[1].replace(/\x1b\[[0-9;]*m/g, '').trim();
      const sm = clean.match(/^Set model to `([^`]+)`/) || clean.match(/^Set model to (\S+(?: \d[\d.]*)?)/), km = /^Kept model as/.test(clean), se = clean.match(/^Set effort level to (\w+)/);
      if (sm || km || se) {
        if (sm) st.model = sm[1].trim();
        if (se) st.effort = se[1];
        if (sm || se) st.view.appendChild(el('div', 'cc-note', esc(sm ? 'Model switched to ' + sm[1].trim() : 'Effort set to ' + se[1])));
        return;
      }
      if (clean) { const t = claudeTurn(st); const pre = el('pre', 'cc-out cc-local'); pre.textContent = clean; t.appendChild(pre); }
      return;
    }
    if (/^<local-command-caveat>|^<system-reminder>|^<bash-(input|stdout|stderr)>|^<task-notification>/.test(raw.trim())) {
      const bash = raw.match(/<bash-input>([\s\S]*?)<\/bash-input>/);
      if (bash) { const t = startTurn(st, 'you'); t.appendChild(el('div', 'cc-cmd', '! ' + esc(bash[1].trim()))); }
      const so = raw.match(/<bash-stdout>([\s\S]*?)<\/bash-stdout>/);
      if (so && so[1].trim()) { const t = claudeTurn(st); const pre = el('pre', 'cc-out cc-local'); pre.textContent = so[1].trim(); t.appendChild(pre); }
      return;
    }
    if (/^\[Request interrupted by user/.test(raw.trim())) { const t = claudeTurn(st); t.appendChild(el('div', 'cc-note', 'Stopped')); return; }
    const t = startTurn(st, 'you');
    if (images.length) {
      const pics = el('div', 'cc-pics');
      for (const src of images) { const img = el('img'); img.src = src; img.dataset.zoom = '1'; pics.appendChild(img); }
      t.appendChild(pics);
    }
    const shown = raw.replace(/\s*\[Image #\d+\]/g, '').trim();
    if (shown) { const m = el('div', 'cc-msg'); m.textContent = shown; t.appendChild(m); }
  }
  function apply(st, rec) {
    if (rec.model) st.model = rec.model;
    if (rec.effort) st.effort = rec.effort;
    if (rec.mode) st.mode = rec.mode;
    if (rec.ctx) st.ctx = rec.ctx;
    if (rec.k === 'compact') { st.ctx = rec.post || 0; if (rec.auto && rec.pre && st.model) learnCompact(st.model, rec.pre); }
    if (rec.k === 'meta') return;
    if (rec.k === 'user') {
      const images = rec.parts.filter((p) => p.t === 'img').map((p) => p.src);
      const texts = rec.parts.filter((p) => p.t === 'text').map((p) => p.v);
      for (const p of rec.parts) if (p.t === 'result') { noteResult(st, p); addResult(st, p); }
      for (const t of texts) noteUserText(st, t);
      if ((texts.length || images.length) && st.pq) clearQueued(st, texts.join('\n'));
      if ((texts.length || images.length) && st.sent) { st.sent.remove(); st.sent = null; }   // the saved message takes the instant copy's place
      if (texts.length || images.length) { const before = st.turn; userText(st, texts.join('\n'), images); if (rec.uuid && st.turn && st.turn !== before && st.lastKind === 'you' && !st.turn.querySelector('.cc-cmd')) { st.turn.dataset.uuid = rec.uuid; st.turn.dataset.text = texts.join('\n'); markRewound(st); } }
    } else if (rec.k === 'assistant') {
      for (const p of rec.parts) {
        if (p.t === 'text') {
          if (!p.v.trim() || p.v.trim() === '(no content)') continue;
          const turn = claudeTurn(st);
          const html = markdown(p.v);
          const prose = el('div', 'cc-prose', html);
          turn.appendChild(prose);
          const media = mediaFor(html);
          if (media) turn.insertAdjacentHTML('beforeend', media);
          st.group = null;
        } else if (p.t === 'tool' && /^(SendUserFile|SendUserFiles)$/.test(p.name) && p.input && Array.isArray(p.input.files)) { sentFiles(st, p.input); }
        else if (p.t === 'tool') { if (p.name === 'TodoWrite' && p.input && Array.isArray(p.input.todos)) st.todos = p.input.todos; noteTool(st, p); addTool(st, p); }
      }
    } else if (rec.k === 'dur') {
      if (st.turn && st.lastKind === 'claude') {
        const s = Math.round(rec.ms / 1000);
        st.turn.appendChild(el('div', 'cc-took', 'Worked ' + (s >= 60 ? Math.floor(s / 60) + 'm ' + (s % 60) + 's' : s + 's')));
      }
    } else if (rec.k === 'compact') {
      st.view.appendChild(el('div', 'cc-divider', '<span>Conversation compacted</span>'));
      st.turn = null; st.lastKind = null;
    }
  }

  // ------------------------------------------------------------------ live prompt + status (read from the terminal)
  function screenLines(entry, count) {
    const buf = entry.terminal.buffer.active;
    const end = buf.baseY + buf.cursorY;
    const out = [];
    for (let r = Math.max(0, end - count); r <= Math.min(buf.length - 1, end + 6); r++) {
      const line = buf.getLine(r);
      out.push(line ? line.translateToString(true) : '');
    }
    return out;
  }
  const BOX = /[─-╿]/g;
  let lastCheck = null;
  function readPrompt(entry) {
    const lines = screenLines(entry, 70).map((l) => l.replace(BOX, ' ').replace(/\s+$/, ''));
    let selected = -1;
    const opts = [];
    for (let i = lines.length - 1; i >= 0; i--) {
      const m = lines[i].match(/^\s*(❯|›|>)?\s*(\d{1,2})[.)]\s+(.+)$/);
      if (m) {
        opts.unshift({ n: +m[2], text: m[3].trim(), row: i, sel: !!m[1] });
        if (m[1]) selected = i;
      } else if (opts.length && lines[i].trim() && !/^\s{3,}\S/.test(lines[i])) break;
    }
    if (opts.length < 2 || selected < 0 || opts[0].n !== 1) return readSetup(lines) || readChecklist(lines) || readMenu(lines);
    for (let k = 1; k < opts.length; k++) if (opts[k].n !== opts[k - 1].n + 1) return null;
    const q = [];
    for (let i = opts[0].row - 1; i >= 0 && q.length < 8; i--) {
      const t = lines[i].trim();
      if (!t) { if (q.length) break; continue; }
      if (/^[>❯]\s*$/.test(t)) break;
      q.unshift(t);
    }
    // Antigravity puts what it wants to do above a blank line: "Requesting permission for:\n   node -e …"
    for (let i = opts[0].row - 1, seen = 0; i >= 0 && seen < 10; i--, seen++) {
      if (!/^\s*Requesting permission for:\s*$/i.test(lines[i])) continue;
      const what = [];
      for (let k = i + 1; k < opts[0].row && what.length < 4; k++) { const t = lines[k].trim(); if (!t) break; if (q.includes(t)) break; what.push(t); }
      if (what.length) q.splice(1, 0, ...what);
      break;
    }
    const tail = [];
    for (let i = opts[opts.length - 1].row + 1; i < lines.length; i++) { const t = lines[i].trim(); if (t) tail.push(t); }
    return { options: opts, question: q, hint: tail.find((t) => /esc|enter|tab/i.test(t)) || '' };
  }
  // the key-hint line under a menu: Claude "enter to confirm · esc to cancel", Antigravity "↑/↓ Navigate · enter Confirm"
  const MENU_HINT = /enter to (confirm|select)|to navigate|navigate\s*·\s*enter\s+(confirm|select)/i;
  // Antigravity's first-run setup (colour scheme, then Terms of Service and data sharing).
  // Accepting terms is the person's own call, so the card only says what's asked and opens the Terminal.
  function readSetup(lines) {
    const all = lines.join('\n');
    const hint = lines.some((l) => MENU_HINT.test(l) || /navigate\s*·\s*enter\s+toggle/i.test(l));
    if (!hint) return null;
    if (/Terms of Service\s*&\s*Data Use/i.test(all)) return { kind: 'setup', question: ['Antigravity needs you to accept its Terms', 'Read its Terms of Service, choose whether Google may use your interaction data (that box starts ticked), then press Done. Do it in the Terminal tab.'] };
    if (/Welcome to Antigravity CLI/i.test(all) && /colou?r scheme/i.test(all)) return { kind: 'setup', question: ['Antigravity\u2019s first-run setup', 'It starts by asking for a colour scheme, then shows its Terms. Finish it once in the Terminal tab; after that, chats work here.'] };
    return null;
  }
  // Arrow-key menus without numbers ("❯ No, exit / Yes, I trust this folder / enter to confirm · esc to cancel")
  function readMenu(lines) {
    let hintRow = -1;
    for (let i = lines.length - 1, seen = 0; i >= 0 && seen < 8; i--) { if (!lines[i].trim()) continue; seen++; if (MENU_HINT.test(lines[i])) { hintRow = i; break; } }
    if (hintRow < 0) return null;
    const rows = [];
    for (let i = hintRow - 1; i >= 0; i--) {
      const t = lines[i];
      if (!t.trim()) { if (rows.length) break; continue; }
      const m = t.match(/^(\s*)(❯|›|>)?\s*(\S.*)$/);
      if (rows.length && !m[2] && rows[0].indent != null && Math.abs(m[1].length - rows[0].indent) > 3) break;
      rows.unshift({ text: m[3].trim(), cur: !!m[2], row: i, indent: m[1].length + (m[2] ? 2 : 0) });
      if (rows.length > 9) return null;
    }
    // the options are the run of rows the cursor sits in; text above them is the question
    const cur = rows.findIndex((r) => r.cur); if (cur < 0) return null;
    let a = cur; while (a > 0 && Math.abs(rows[a - 1].indent - rows[cur].indent) <= 1) a--;
    const opts = rows.slice(a); if (opts.length < 2) return null;
    const q = [];
    for (let i = opts[0].row - 1; i >= 0 && q.length < 8; i--) { const t = lines[i].trim(); if (!t) continue; if (/^[─━-]{3,}/.test(t) && (t.match(/[─━-]/g) || []).length >= Math.max(6, t.length * 0.6)) break; /* a rule, maybe with the session name in it */ if (/^security guide$/i.test(t)) continue; if (q.includes(t)) break; q.unshift(t); }
    // Claude Code's folder trust question, in plain words
    if (q.some((t) => /trust/i.test(t)) && opts.some((o) => /trust/i.test(o.text))) {
      const path = q.find((t) => /^([a-z]:\\|\/|~)/i.test(t));
      const who = (window.smAgentLabel && window.smAgentLabel(document.documentElement.dataset.agent || 'claude')) || 'Claude';
      q.length = 0; q.push('Do you trust this folder?'); q.push((path ? path + ' · ' : '') + (who === 'Claude' ? 'Claude Code' : who) + ' will be able to read, edit and run files in it.');
    }
    const hint = lines[hintRow].trim();
    return { kind: 'check', items: [], actions: opts.map((o, k) => ({ text: o.text, idx: k, cur: o.cur })), cursor: cur - a, question: q, hint, esc: (hint.match(/esc to ([a-z ]+)/i) || [])[1] || 'cancel' };
  }
  // Checkbox prompts ("[✓] meshy / [ ] cascadeur / ❯ Enable selected · space to select · esc to reject all")
  function readChecklist(lines) {
    let hintRow = -1;
    for (let i = lines.length - 1; i >= 0; i--) if (/space to (select|toggle)/i.test(lines[i])) { hintRow = i; break; }
    if (hintRow < 0) return null;
    const rows = []; let first = -1;
    for (let i = hintRow - 1; i >= 0; i--) {
      const t = lines[i];
      const m = t.match(/^\s*(❯|›|>)?\s*\[\s*([✓✔√xX*]?)\s*\]\s+(.+)$/);
      if (m) { rows.unshift({ kind: 'item', text: m[3].trim(), on: !!m[2], cur: !!m[1], row: i }); first = i; continue; }
      if (!t.trim()) { if (rows.some((r) => r.kind === 'item')) break; continue; }
      if (rows.some((r) => r.kind === 'item')) break;
      const a = t.match(/^\s*(❯|›|>)?\s*(.+)$/); rows.unshift({ kind: 'action', text: a[2].trim(), cur: !!a[1], row: i });
    }
    const items = rows.filter((r) => r.kind === 'item'); if (!items.length) return null;
    const nav = rows.slice().sort((x, y) => x.row - y.row); nav.forEach((r, k) => { r.idx = k; });
    const cursor = Math.max(0, nav.findIndex((r) => r.cur));
    const q = [];
    for (let i = first - 1; i >= 0 && q.length < 8; i--) { const t = lines[i].trim(); if (!t) { if (q.length > 1) break; continue; } if (/^[>❯]\s*$/.test(t)) break; q.unshift(t); }
    const hint = lines[hintRow].trim();
    return { kind: 'check', items, actions: nav.filter((r) => r.kind === 'action'), cursor, question: q, hint, esc: (hint.match(/esc to ([a-z ]+)/i) || [])[1] || 'cancel' };
  }
  function readStatus(entry) {
    const lines = screenLines(entry, 14);
    for (let i = lines.length - 1; i >= 0; i--) {
      if (/esc to interrupt|esc to cancel/i.test(lines[i]) && !MENU_HINT.test(lines[i]) && !/space to/i.test(lines[i])) {
        // Antigravity: "⣻  Running command... 2s" sits a few rows above its "esc to cancel" footer
        for (let k = i - 1; k >= Math.max(0, i - 8); k--) {
          const m = lines[k].match(/^\s*[\u2800-\u28ff]\s+(\S.*)$/);
          if (m) return m[1].replace(/\s+/g, ' ').trim();
        }
        return lines[i].replace(BOX, ' ').replace(/^[\s·✻✶✳✢*•◦⏺●]+/, '').replace(/\s+/g, ' ').trim();
      }
    }
    return null;
  }

  // ------------------------------------------------------------------ view
  function build() {
    const terminals = document.getElementById('terminals');
    if (!terminals) return false;
    root = el('div', '');
    root.id = 'cl-chat';
    root.innerHTML = '<div class="cc-scroll"><div class="cc-body"></div><div class="cc-live"><div class="cc-todo"></div><div class="cc-ask"></div><div class="cc-busy"></div><div class="cc-bg"></div></div></div><button class="cc-jump" title="Jump to the newest message">' + svg('<path d="M12 5v14M5 12l7 7 7-7"/>', 14, 2.6) + '</button>';
    tabs = el('div', '');
    tabs.id = 'cl-chat-tabs';
    tabs.innerHTML = '<button data-v="chat">Chat</button><button data-v="terminal">Terminal</button>' + (SPLIT_OK ? '<button data-v="split">Split</button>' : '');
    terminals.appendChild(root);
    terminals.appendChild(tabs);
    const scroll = root.querySelector('.cc-scroll');
    // Follow new output unless *you* scrolled up. Height changes (a card closing, a picture loading)
    // no longer count as scrolling away; and anything that resizes while following pins to the bottom.
    const touched = () => { userScrollAt = Date.now(); };
    scroll.addEventListener('wheel', touched, { passive: true });
    scroll.addEventListener('touchmove', touched, { passive: true });
    scroll.addEventListener('pointerdown', touched, { passive: true });
    scroll.addEventListener('keydown', touched);
    // scrolling up stops following new output right away
    scroll.addEventListener('wheel', (e) => { if (e.deltaY < 0) { follow = false; root.classList.add('away'); if (glideRaf) { cancelAnimationFrame(glideRaf); glideRaf = 0; } } }, { passive: true });
    scroll.addEventListener('scroll', () => {
      const gap = scroll.scrollHeight - scroll.clientHeight - scroll.scrollTop, recent = Date.now() - userScrollAt < 900;
      if (gap < 4 || (!recent && gap < 120)) follow = true;          // back at the bottom: follow again
      else if (recent) follow = false;
      root.classList.toggle('away', !follow);
    });
    try {
      const ro = new ResizeObserver(() => { if (follow && root.style.display !== 'none') glideBottom(); });
      ro.observe(root.querySelector('.cc-body')); ro.observe(root.querySelector('.cc-live'));
    } catch {}
    root.querySelector('.cc-jump').addEventListener('click', () => toBottom());
    tabs.addEventListener('click', (e) => {
      const b = e.target.closest('button'); if (!b || !shownFor) return;
      localStorage.setItem(MODE_KEY + shownFor, MODES.includes(b.dataset.v) ? b.dataset.v : 'chat');   // remember the choice, so the default view never overrides it
      const id = shownFor; shownFor = null; show(id);
      const here = activeEntry();
      if (b.dataset.v !== 'chat' && here) here.entry.terminal.focus();
    });
    root.addEventListener('keydown', (e) => {
      const f = e.target.closest && e.target.closest('input[data-free]');
      if (!f) return;
      e.stopPropagation();
      if (e.key === 'Enter') { e.preventDefault(); sendFree(f); }
      else if (e.key === 'Escape') { e.preventDefault(); f.blur(); }
    });
    root.addEventListener('click', (e) => {
      const sum = e.target.closest('.cc-sum');
      if (sum) { toggleSteps(sum.parentNode); return; }
      const nv = e.target.closest('[data-nav]');
      if (nv && shownFor && lastCheck) {
        const d = +nv.dataset.nav - lastCheck.cursor;
        // HTML turns the attribute's \r into \n; a real Enter is \r (Antigravity ignores \n)
        const press = nv.dataset.press === '\n' ? '\r' : nv.dataset.press;
        send(shownFor, (d > 0 ? '\x1b[B' : '\x1b[A').repeat(Math.abs(d)) + press);
        lastCheck = Object.assign({}, lastCheck, { cursor: +nv.dataset.nav });
        setTimeout(poll, 120); return;
      }
      if (e.target.closest('[data-act="terminal"]')) { if (window.smSetMode) window.smSetMode('terminal'); return; }
      const opt = e.target.closest('[data-key]');
      if (opt && shownFor) { send(shownFor, opt.dataset.key); setTimeout(poll, 120); return; }
      const p = e.target.closest('[data-path]');
      // inline pictures and players carry data-path only for the right-click menu; their own clicks stay theirs
      if (p && !/^(IMG|VIDEO|AUDIO)$/.test(p.tagName)) { e.preventDefault(); openPath(p.dataset.path); return; }
      const z = e.target.closest('img[data-zoom], .cc-media img');
      if (z) { if (z.dataset.path) playVideo(z.dataset.path); else zoom(z.src); return; }
      const a = e.target.closest('a[href^="http"]');
      if (a) { e.preventDefault(); try { window.api.openExternal(a.href); } catch {} }
    });
    return true;
  }
  function zoom(src) {
    const box = el('div', 'cc-zoom');
    box.innerHTML = '<img alt="">';
    box.firstChild.src = src;
    box.addEventListener('click', () => box.remove());
    document.body.appendChild(box);
  }
  const scroller = () => root.querySelector('.cc-scroll');
  const nearBottom = () => { const s = scroller(); return s.scrollHeight - s.scrollTop - s.clientHeight < 120; };
  let follow = true, userScrollAt = 0;
  const toBottom = () => { const s = scroller(); follow = true; if (glideRaf) { cancelAnimationFrame(glideRaf); glideRaf = 0; } s.scrollTop = s.scrollHeight; root.classList.remove('away'); };
  // New content while you're at the bottom: glide down to it instead of snapping (big jumps still snap).
  let glideRaf = 0;
  const glideBottom = () => {
    const s = scroller(); if (!s || !follow) return;
    const gap = s.scrollHeight - s.clientHeight - s.scrollTop;
    if (gap <= 1) return;
    if (gap > 900 || matchMedia('(prefers-reduced-motion: reduce)').matches) { s.scrollTop = s.scrollHeight; return; }
    if (glideRaf) return;                                    // the running glide picks up the new target
    const step = () => {
      if (!follow) { glideRaf = 0; return; }
      const g = s.scrollHeight - s.clientHeight - s.scrollTop;
      if (g <= 0.5) { glideRaf = 0; return; }
      s.scrollTop += Math.max(0.75, g * 0.16);
      glideRaf = requestAnimationFrame(step);
    };
    glideRaf = requestAnimationFrame(step);
  };

  function show(id) {
    if (!root && !build()) return;
    const terminals = document.getElementById('terminals');
    if (root.parentNode !== terminals) terminals.appendChild(root);
    const controls = document.getElementById('terminal-header-controls');
    if (controls && tabs.parentNode !== controls) { controls.prepend(tabs); tabs.classList.add('in-header'); }
    else if (!controls && tabs.parentNode !== terminals) { terminals.appendChild(tabs); tabs.classList.remove('in-header'); }
    if (id === shownFor) return;
    shownFor = id;
    if (!id) { root.style.display = 'none'; tabs.style.display = 'none'; document.body.classList.remove('cl-chat-on'); return; }
    const mode = modeOf(id);
    tabs.style.display = '';
    for (const b of tabs.children) b.classList.toggle('on', b.dataset.v === mode);
    document.body.classList.toggle('cl-chat-on', mode !== 'terminal');
    document.body.classList.toggle('rl-split', mode === 'split');
    if (mode === 'terminal') { root.style.display = 'none'; return; }
    root.style.display = '';
    const st = stateFor(id);
    st.seen = Date.now();
    const body = root.querySelector('.cc-body');
    follow = true;   // a session opens at its newest message
    body.replaceChildren(st.view);
    renderFresh(st);
    lastPoll = 0;
    poll().then(() => requestAnimationFrame(toBottom));
  }
  function renderFresh(st) {
    const empty = !st.view.querySelector('.cc-turn');
    if (empty && !st.fresh) {
      st.fresh = el('div', 'cc-fresh', '<h2>What’s the job?</h2><p>Type below to start. Menus and questions show up here as buttons; the Terminal tab shows the raw session any time.</p>');
      st.view.prepend(st.fresh);
    } else if (!empty && st.fresh) { st.fresh.remove(); st.fresh = null; }
  }

  async function poll() {
    if (polling || !shownFor || !root || root.style.display === 'none') return;
    const here = viewEntry();
    if (!here || here.id !== shownFor) return;
    polling = true;
    const id = shownFor, st = stateFor(id);
    try {
      const stick = follow;
      if (window.api.clTranscript && Date.now() - lastPoll > (document.hidden ? 4000 : 600)) {
        lastPoll = Date.now();
        const res = await window.api.clTranscript(id, st.offset);
        if (res && res.reset) {
          try { localStorage.removeItem('rlRewound:' + id); } catch {}
          store.delete(id); const nst = stateFor(id); nst.seen = Date.now();
          const body = root.querySelector('.cc-body'); if (shownFor === id && body) body.replaceChildren(nst.view);
          lastPoll = 0; setTimeout(poll, 0); return;   // the finally below clears `polling`; the fresh read starts after it
        }
        if (res && !res.error) {
          st.missing = !!res.missing;
          if (res.runtime) st.runtime = res.runtime;
          if (res.records && res.records.length) {
            if (res.truncated && !st.offset) { st.headStart = res.start || 0; moreRow(st); }
            const mo = st.loaded && shownFor === id ? new MutationObserver(() => {}) : null;   // only for replies arriving while you watch
            if (mo) mo.observe(st.view, { childList: true, subtree: true });
            const youBefore = st.view.querySelectorAll(':scope > .cc-turn.you').length;
            for (const r of res.records) { try { apply(st, r); } catch (err) { console.warn('[cl-chat] record', err); } }
            // A rewind hides its turn and everything after it until the transcript branches
            // (the reset above). A new prompt arriving without a branch means the rewind
            // never took effect: unhide, or every later message would stay hidden for good.
            if (st.loaded && st.view.querySelectorAll(':scope > .cc-turn.you').length > youBefore) {
              try { localStorage.removeItem('rlRewound:' + id); } catch {}
              st.view.querySelectorAll('.rw-cut').forEach((x) => x.classList.remove('rw-cut'));
            }
            if (mo) { riseIn(mo.takeRecords()); mo.disconnect(); }
            trim(st);
          }
          if (st.pq && st.pq.parentNode === st.view && st.view.lastElementChild !== st.pq) st.view.appendChild(st.pq);
          if (st.sent && st.sent.parentNode === st.view && st.view.lastElementChild !== st.sent) st.view.appendChild(st.sent);
          if (typeof res.offset === 'number') st.offset = res.offset;
          st.loaded = true;
          renderFresh(st);
        }
      }
      if (shownFor === id) {
        renderLive(here.entry, id);
        if (stick) glideBottom();
      }
    } finally { polling = false; }
  }
  let lastAskSig = '';
  // ---- Rewind: drive Claude Code's own /rewind menu from a button on your message
  let rewinding = false;
  function markRewound(st) {
    let cut = null; try { cut = localStorage.getItem('rlRewound:' + st.id); } catch {}
    if (!cut) return;
    const t = st.view.querySelector('.cc-turn[data-uuid="' + CSS.escape(cut) + '"]');
    if (t) { st.view.querySelectorAll('.rw-cut').forEach((x) => x !== t && x.classList.remove('rw-cut')); t.classList.add('rw-cut'); }
  }
  const norm = (x) => String(x || '').replace(/\s+/g, ' ').trim();
  // ---- messages sent while Claude is busy: Claude Code holds them until its next step, so
  // they wait at the bottom of the chat (with Send now) until the transcript shows them.
  // Waiting messages fold away smoothly instead of vanishing.
  function dropItem(st, item) {
    if (!item || item.classList.contains('gone')) return;
    item.style.height = item.offsetHeight + 'px'; void item.offsetHeight;
    item.classList.add('gone'); item.style.height = '0px';
    setTimeout(() => { item.remove(); if (st.pq && !st.pq.querySelector('.cc-q-item:not(.gone)')) dropQueue(st); }, 240);
  }
  function dropQueue(st) {
    const q = st.pq; if (!q) return; st.pq = null; clearInterval(q._watch);
    q.classList.add('gone'); setTimeout(() => q.remove(), 240);
  }
  // Claude Code can hand several waiting messages over as one, so every one it contains is done.
  function clearQueued(st, text) {
    const t = norm(text);
    const items = [...st.pq.querySelectorAll('.cc-q-item:not(.gone)')];
    let hit = items.filter((x) => { const q = x.dataset.text; return q && t.includes(q); });
    if (!hit.length && items.length) hit = [items[0]];
    hit.forEach((x) => dropItem(st, x));
  }
  // Claude's new reply blocks and steps rise softly into place, like your own messages.
  function riseIn(recs) {
    if (!recs.length || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const added = new Set();
    for (const r of recs) for (const n of r.addedNodes) if (n.nodeType === 1 && n.isConnected) added.add(n);
    let k = 0;
    for (const n of added) {
      let up = n.parentElement, nested = false;
      while (up && up !== root) { if (added.has(up)) { nested = true; break; } up = up.parentElement; }
      if (nested) continue;
      const turn = n.closest('.cc-turn');
      if (!turn || !turn.classList.contains('claude')) continue;
      n.animate([{ opacity: 0, transform: 'translateY(10px)' }, { opacity: 1, transform: 'none' }],
        { duration: 340, delay: Math.min(k++, 4) * 60, easing: 'cubic-bezier(.16,1,.3,1)', fill: 'backwards' });
    }
  }
  // The bubble rises out of the message box: it starts where you typed and glides up into place.
  function flyFromBox(msg) {
    if (!msg || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const box = document.querySelector('.cl-composer-box'); if (!box) return;
    toBottom();
    const b = box.getBoundingClientRect(), m = msg.getBoundingClientRect();
    const dy = Math.max(24, b.top + 12 - m.top), op = +getComputedStyle(msg).opacity || 1;   // waiting bubbles end faded
    msg.animate([
      { transform: 'translateY(' + dy + 'px) scale(.96)', opacity: 0 },
      { transform: 'translateY(' + (dy * 0.25) + 'px) scale(.99)', opacity: op, offset: 0.55 },
      { transform: 'none', opacity: op },
    ], { duration: 420, easing: 'cubic-bezier(.16,1,.3,1)' });
  }
  // the instant copy of a sent message looks like the saved one: pictures above, other files named in the text
  function sentBody(d) {
    const paths = Array.isArray(d.paths) ? d.paths : [];
    const pics = paths.filter((p) => IMAGE.test(p)), other = paths.filter((p) => !IMAGE.test(p));
    let h = '';
    if (pics.length) h += '<div class="cc-pics">' + pics.map((p) => '<img src="' + esc(fileUrl(p)) + '" data-zoom="1" alt="">').join('') + '</div>';
    const text = [d.text || '', ...other].filter(Boolean).join(' ');
    if (text) h += '<div class="cc-msg">' + esc(text) + '</div>';
    else if (!pics.length && d.files) h += '<div class="cc-msg"><span class="cc-q-files">' + d.files + (d.files === 1 ? ' file' : ' files') + '</span></div>';
    return h;
  }
  // the message couldn't be delivered (Claude quit): take its instant copy away
  window.addEventListener('cl-unsent', (e) => {
    const st = store.get((e.detail || {}).id); if (!st || !st.sent) return;
    st.sent.remove(); st.sent = null;
    const b = root && root.querySelector('.cc-busy'); if (b) b.style.display = 'none';
  });
  window.addEventListener('cl-sent', (e) => {
    const d = e.detail || {}; const here = viewEntry();
    const g = globals();
    if (!d.id || !g || g.grid || g.active !== d.id) return;                 // only the session on screen
    if (!here || here.id !== d.id || !readStatus(here.entry)) {          // Claude is free, or the session is still starting
      // Claude is free: show the message the moment you press Enter; the saved copy replaces it a moment later
      if ((!d.text && !(d.paths && d.paths.length)) || /^\//.test((d.text || '').trim())) return;
      const st = stateFor(d.id);
      if (st.sent) st.sent.remove();
      const t = startTurn({ view: document.createElement('div') }, 'you');   // same header row as the saved message, so the swap doesn't jump
      t.classList.add('cc-sent');
      t.insertAdjacentHTML('beforeend', sentBody(d));
      st.view.appendChild(t); st.sent = t; st.sentAt = Date.now();
      flyFromBox(t.querySelector('.cc-msg') || t.querySelector('.cc-pics'));
      showThinking(here ? 'Thinking…' : 'Starting…');
      setTimeout(() => { if (st.sent === t) { t.remove(); st.sent = null; } }, 120000);
      toBottom();
      return;
    }
    const st = stateFor(d.id);
    if (!st.pq) {
      st.pq = el('div', 'cc-turn you cc-queued');
      st.pq.innerHTML = '<div class="cc-q-list"></div><div class="cc-q-foot"><button type="button" class="cc-q-now" title="Stop Claude’s current step and send this now">Send now</button></div>';
      const pq = st.pq;
      pq.querySelector('.cc-q-now').addEventListener('click', async (ev) => {
        const b = ev.currentTarget; if (b.disabled) return; b.disabled = true; pq.classList.add('sending'); b.textContent = 'Sending…';
        const h = viewEntry(); if (!h || h.id !== d.id) { b.disabled = false; pq.classList.remove('sending'); return; }
        window.api.sendInput(d.id, '\x1b');                                // interrupt: Claude Code puts the waiting text back in its input
        for (let k = 0; k < 30 && readStatus(h.entry); k++) await wait(100);
        await wait(250);
        window.api.sendInput(d.id, '\r');                                  // and send it
        setTimeout(() => { if (b.isConnected) { b.disabled = false; pq.classList.remove('sending'); b.textContent = 'Send now'; } }, 4000);
      });
      // safety net: once Claude has been idle a few seconds, nothing is still waiting
      let idle = 0;
      pq._watch = setInterval(() => {
        const h = viewEntry(); if (!h || h.id !== d.id) return;
        idle = readStatus(h.entry) ? 0 : idle + 1;
        if (idle >= 4 && st.pq === pq) dropQueue(st);
      }, 1000);
    }
    const item = el('div', 'cc-q-item');
    item.dataset.text = norm(d.text);
    item.innerHTML = sentBody(d);
    st.pq.querySelector('.cc-q-list').appendChild(item);
    st.view.appendChild(st.pq);
    item.style.animation = 'none'; flyFromBox(item.querySelector('.cc-msg') || item.querySelector('.cc-pics'));
    requestAnimationFrame(toBottom);
  });
  // only what is on screen now (old menus further up in the scrollback must not count)
  function liveLines(entry) {
    const buf = entry.terminal.buffer.active, rows = entry.terminal.rows || 30, out = [];
    for (let r = buf.baseY; r < buf.baseY + rows && r < buf.length; r++) { const line = buf.getLine(r); out.push(line ? line.translateToString(true) : ''); }
    return out;
  }
  const menuOpen = (entry) => /esc to (cancel|go back)/.test(screenLines(entry, 8).join('\n'));
  function menuSel(entry) {
    const L = liveLines(entry); let i = L.length - 1;
    for (; i >= 0; i--) if (/^\s*❯\s/.test(L[i]) && !/^\s*❯\s*$/.test(L[i])) break;
    return i >= 0 ? norm(L[i].replace(/^\s*❯\s*/, '')) : '';
  }
  const scrHas = (entry, re) => re.test(liveLines(entry).join('\n'));
  async function waitFor(entry, re, ms) { for (let t = 0; t < ms; t += 50) { if (scrHas(entry, re)) return true; await wait(50); } return false; }
  /* Claude Code's rewind question as a centred card: the message, what happens, every option
     (numbered like Claude's), keys 1-9, arrows + Enter, Esc. Resolves with the option or null. */
  const RW_HINT = {
    'restore code and conversation': 'Undo Claude\'s file changes and go back in the chat.',
    'restore conversation': 'Go back in the chat. Files stay as they are.',
    'restore code': 'Undo Claude\'s file changes. The chat stays.',
    'summarize from here': 'Replace this message and everything after it with a short summary.',
    'summarize up to here': 'Shrink everything before this message into a summary.',
    'never mind': 'Close without changing anything.',
  };
  /* Rewind choices as a small row of buttons right under your message. They show at once,
     predicted from the chat (code options only if Claude changed files after this message);
     Claude's own menu is opened in the background and the choice is matched to it by name. */
  const RW_SHORT = { 'restore code and conversation': 'Restore chat + code', 'restore conversation': 'Restore chat', 'restore code': 'Restore code', 'summarize from here': 'Summarize from here', 'summarize up to here': 'Summarize up to here' };
  const rwKey = (l) => String(l).toLowerCase().replace(/\s+/g, ' ').trim();
  function rewindBar(turn, labels) {
    document.querySelectorAll('#cl-chat .rw-bar').forEach((x) => x.remove());
    const d = document.createElement('div'); d.className = 'rw-bar';
    const X = '<button class="x" data-x="1" title="Cancel (Esc)"><svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg></button>';
    const paint = () => { d.innerHTML = labels.map((l, i) => '<button data-i="' + i + '" title="' + esc(RW_HINT[rwKey(l)] || '') + '"' + (i === 0 ? ' class="go"' : '') + '>' + esc(RW_SHORT[rwKey(l)] || l) + '</button>').join('') + X; };
    paint();
    // on the same line as Rewind / You, so it's visible even when the message is long
    const who = turn.querySelector('.cc-who'); if (who) { who.appendChild(d); turn.classList.add('rw-open'); } else (turn.querySelector('.cc-msg') || turn.lastElementChild).after(d);
    requestAnimationFrame(() => d.classList.add('on'));
    let resolve; const picked = new Promise((r) => { resolve = r; }); let closed = false;
    const close = (v) => { if (closed) return; closed = true; document.removeEventListener('keydown', key, true); document.removeEventListener('mousedown', out, true); d.classList.remove('on'); setTimeout(() => { d.remove(); turn.classList.remove('rw-open'); }, 150); resolve(v); };
    const key = (e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); close(null); } };
    const out = (e) => { if (!d.contains(e.target)) close(null); };
    document.addEventListener('keydown', key, true); setTimeout(() => document.addEventListener('mousedown', out, true), 0);
    d.addEventListener('click', (e) => { const b = e.target.closest('button'); if (!b) return; if (b.dataset.x) close(null); else { d.classList.add('busy'); b.classList.add('on'); close(labels[+b.dataset.i]); } });
    // swap the guessed buttons for the options Claude Code really offers, once they're read
    const update = (real) => { if (closed || d.classList.contains('busy') || !real.length) return; if (real.join('|') === labels.join('|')) return; labels = real; paint(); };
    return { picked, update, get closed() { return closed; } };
  }
  let rwAbort = null, rwCleanup = null;
  async function rewindTo(turn) {
    if (rwAbort) rwAbort.v = true;   // a new click cancels whatever is still preparing
    if (rwCleanup) { try { await rwCleanup; } catch {} }
    const toast = window.smToast || (() => {});
    const here = activeEntry(); if (!here || here.id !== shownFor || rewinding) return;
    const id = here.id, entry = here.entry;
    // a Rewind menu left open (e.g. by an interrupted try) is closed first instead of blocking
    if (/enter to (continue|confirm) · esc to (cancel|go back)/.test(screenLines(entry, 4).join('\n')) && scrHas(entry, /Restore the code and\/or conversation|Restore to the point before/)) { window.api.sendInput(id, '\x1b'); await wait(120); window.api.sendInput(id, '\x1b'); await wait(250); }
    if (readStatus(entry) || readPrompt(entry)) { toast('Wait until Claude is done'); return; }
    const text = turn.dataset.text || '', first = norm(text.split('\n').find((l) => l.trim()) || '');
    if (!first) return;
    // later turns with the same first line: skip that many matches
    let skip = 0; for (let n = turn.nextElementSibling; n; n = n.nextElementSibling) if (n.dataset && n.dataset.text && norm(n.dataset.text.split('\n').find((l) => l.trim()) || '') === first) skip++;
    rewinding = true;
    // predict the choices: code options only if Claude changed files after this message
    let changed = false; for (let n = turn.nextElementSibling; n && !changed; n = n.nextElementSibling) if (n.querySelector && n.querySelector('.cc-step[data-cat="edit"], .cc-step[data-cat="write"]')) changed = true;
    const guess = (changed ? ['Restore code and conversation', 'Restore conversation', 'Restore code'] : ['Restore conversation']).concat(['Summarize from here', 'Summarize up to here']);
    const ui = rewindBar(turn, guess);
    const esc2 = async () => {
      for (let k = 0; k < 3 && menuOpen(entry); k++) { window.api.sendInput(id, '\x1b'); await wait(160); }
      if (!menuOpen(entry)) window.api.sendInput(id, '\x15');   // clear a "/rewind" left on Claude's input line
    };
    const selIs = () => { const sel = menuSel(entry).replace(/…$/, '').trim(); return sel && sel.length >= 3 && (first.startsWith(sel) || sel.startsWith(first)); };
    // open Claude's menu while the buttons are already showing
    const ab = { v: false }; rwAbort = ab;
    const prepare = (async () => {
      window.api.sendInput(id, '\x15'); await wait(60); window.api.sendInput(id, '/rewind'); await wait(120); window.api.sendInput(id, '\r');
      if (!await waitFor(entry, /Restore the code and\/or conversation/, 4000)) return { err: 'Could not open Rewind' };
      if (ab.v) return { err: 'cancelled' };
      let after = 0; for (let n = turn.nextElementSibling; n; n = n.nextElementSibling) if (n.classList && n.classList.contains('you') && !/^\s*[\/!]/.test(n.dataset.text || '')) after++;
      window.api.sendInput(id, '\x1b[A'.repeat(after + 1)); await wait(160);
      const tries = async (dir, max) => { for (let k = 0; k < max && !ab.v; k++) { if (selIs() && skip <= 0) return true; window.api.sendInput(id, dir); await wait(45); } return selIs(); };
      let found = selIs() || await tries('\x1b[A', 12) || await tries('\x1b[B', 24);
      for (let k = 0; k < 300 && !found && !ab.v; k++) { window.api.sendInput(id, '\x1b[A'); await wait(60); if (selIs()) { if (skip-- <= 0) found = true; } }
      if (ab.v) return { err: 'cancelled' };
      if (!found) return { err: 'That message is before the last compaction, so it can’t be rewound to.' };
      window.api.sendInput(id, '\r');
      if (!await waitFor(entry, /Restore to the point before/, 3000)) return { err: 'Could not open Rewind' };
      const opts = []; for (const l of screenLines(entry, 40)) { const m = l.match(/^\s*(❯\s*)?(\d+)\.\s+(.+?)\s*$/); if (m) opts.push({ n: +m[2], label: m[3], on: !!m[1] }); }
      return opts.length ? { opts } : { err: 'Could not read the Rewind options' };
    })();
    prepare.then((r) => { if (r && r.opts) ui.update(r.opts.map((o) => o.label).filter((l) => !/^never ?mind|^cancel|^nevermind/i.test(l))); }).catch(() => {});
    try {
      const choice = await ui.picked;
      if (!choice) {
        ab.v = true;
        rwCleanup = (async () => { try { await prepare; } catch {} await esc2(); })().finally(() => { rwCleanup = null; });
        return;
      }
      const ready = await prepare;
      if (ready.err) { await esc2(); toast(ready.err); return; }
      const opts = ready.opts, pick = opts.find((o) => rwKey(o.label) === rwKey(choice));
      if (!pick) { await esc2(); toast('Claude doesn’t offer “' + (RW_SHORT[rwKey(choice)] || choice) + '” for this message'); return; }
      let cur = (opts.find((o) => o.on) || opts[0]).n;
      while (cur < pick.n) { window.api.sendInput(id, '\x1b[B'); await wait(110); cur++; }
      while (cur > pick.n) { window.api.sendInput(id, '\x1b[A'); await wait(110); cur--; }
      window.api.sendInput(id, '\r'); await wait(1200);
      if (/conversation/i.test(pick.label) && !/summar/i.test(pick.label)) {
        window.api.sendInput(id, '\x15');
        try { localStorage.setItem('rlRewound:' + id, turn.dataset.uuid); } catch {}
        markRewound(stateFor(id));
        const ta = document.querySelector('#cl-composer textarea');
        if (ta) { ta.value = text; ta.dispatchEvent(new Event('input', { bubbles: true })); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); }
        toast('Rewound. Your message is back in the box to edit and send.');
      } else toast(pick.label + ': done');
    } finally { rewinding = false; }
  }
  document.addEventListener('click', (e) => { const b = e.target.closest('#cl-chat .cc-rw'); if (b) { e.preventDefault(); rewindTo(b.closest('.cc-turn')); } });
  /* A step only counts as running while Claude is working and the step is in the latest group of
     the latest reply. Steps that never got a result (interrupted, refused, skipped) are finished. */
  function settleSteps(st, working) {
    if (!st || !st.view) return;
    const runs = st.view.querySelectorAll('.cc-step.running'); if (!runs.length) return;
    const turns = st.view.querySelectorAll('.cc-turn'); const lastTurn = turns[turns.length - 1];
    const live = working && lastTurn && lastTurn.classList.contains('claude') ? lastTurn.lastElementChild : null;
    const touched = new Set();
    runs.forEach((step) => { const grp = step.closest('.cc-act'); if (grp && grp === live) return; step.classList.remove('running'); if (grp) touched.add(grp); });
    touched.forEach(updateGroup);
  }
  // Claude Code's "type your own answer" choice: shown as a text box in the card
  const FREE_OPT = /^(type something|other|type your own|something else)\b/i;
  async function sendFree(input) {
    const id = shownFor; if (!id) return;
    const text = input.value.replace(/\r?\n/g, ' ').trim(); if (!text) { input.focus(); return; }
    const here = viewEntry(); const prompt = here && readPrompt(here.entry);
    if (!prompt || !prompt.options) return;
    const at = prompt.options.findIndex((o) => o.sel), to = prompt.options.findIndex((o) => String(o.n) === input.dataset.free);
    if (to < 0) return;
    input.disabled = true;
    const d = to - Math.max(0, at);
    if (d) { send(id, (d > 0 ? '\x1b[B' : '\x1b[A').repeat(Math.abs(d))); await wait(150); }   // move Claude Code's selection onto the free-text choice
    send(id, text); await wait(200);
    send(id, '\r');
    setTimeout(poll, 150);
  }
  // open/close a "Ran 1 command" group with a smooth height + fade
  function toggleSteps(group) {
    const box = group.querySelector('.cc-steps');
    const opening = group._open === undefined ? !group.classList.contains('open') : !group._open;
    group._open = opening;
    if (!box || matchMedia('(prefers-reduced-motion: reduce)').matches) { group.classList.toggle('open', opening); return; }
    if (box._anim) { box._anim.cancel(); box._anim = null; }
    const from = box.getBoundingClientRect().height;   // 0 when closed, or mid-animation height
    group.classList.add('open');
    const full = box.getBoundingClientRect().height;
    const ease = 'cubic-bezier(.2,.8,.2,1)';
    box.style.overflow = 'hidden';
    const anim = opening
      ? box.animate([{ height: from + 'px', marginTop: '0px', marginBottom: '0px', paddingTop: '0px', paddingBottom: '0px', opacity: 0, transform: 'translateY(-4px)' }, { height: full + 'px', marginTop: '4px', marginBottom: '4px', paddingTop: '2px', paddingBottom: '2px', opacity: 1, transform: 'none' }], { duration: 240, easing: ease })
      : box.animate([{ height: (from || full) + 'px', opacity: 1 }, { height: '0px', marginTop: '0px', marginBottom: '0px', paddingTop: '0px', paddingBottom: '0px', opacity: 0 }], { duration: 180, easing: ease });
    box._anim = anim;
    anim.onfinish = () => { box._anim = null; box.style.overflow = ''; if (!opening) group.classList.remove('open'); };
  }

  // Claude Code's status/footer line, reduced to what matters in the chat:
  // no keyboard hints, no permission mode (the mode button shows it), no "← 1 agent".
  function cleanStatus(raw) {
    const parts = String(raw).replace(/\(?\s*esc to (interrupt|cancel)\s*\)?/ig, '').replace(/[()]/g, ' ').split(/\s+·\s+/)
      .filter((x) => !/^\s*[⧉◫□]/.test(x))                        // a background agent's name: shown on its own quiet line
      .map((x) => x.replace(/[▸▶►⏵❯›»]+/g, '').replace(/\(?(shift\+tab|ctrl\+\w+|tab) to [^)·]*\)?/ig, '').replace(/[←→↑↓]\s*\d*\s*agents?/ig, '').replace(/^[\s·✻✶✳✢*•◦⏺●⧉◫□■]+/, '').trim())
      .filter((x) => x && !/permissions? (on|off)|accept edits|plan mode|auto mode|bypass|^\d+\s+agents?$/i.test(x) && !/^[^\w…]+$/.test(x));
    const verb = parts.find((x) => /…|\.\.\.|\b\d+s\b|tokens/i.test(x));
    let w = verb || parts[0] || 'Working…';
    w = w.replace(/\s+/g, ' ').replace(/[·\s]+$/, '').trim();
    return w.length > 70 ? w.slice(0, 68) + '…' : w;
  }
  // the working line under the chat, shown the moment you send (before Claude's own status appears)
  function showThinking(words) {
    const busy = root && root.querySelector('.cc-busy'); if (!busy) return;
    busy.style.display = '';
    const sp = busy.querySelector('span');
    if (!sp) busy.innerHTML = '<i></i><span>' + esc(words) + '</span><em>Esc to stop</em>';
    else if (sp.textContent !== words) sp.textContent = words;
  }
  // The agent's step list (Claude's TodoWrite, Antigravity's update_steps): shown while unfinished.
  let lastTodoSig = '';
  function renderTodos(id) {
    const box = root && root.querySelector('.cc-todo'); if (!box) return;
    const st = store.get(id), list = (st && st.todos) || [];
    const done = list.filter((t) => t.status === 'completed').length;
    const show = list.length > 0 && done < list.length;
    const sig = show ? JSON.stringify(list) : '';
    if (sig === lastTodoSig) return;
    lastTodoSig = sig;
    if (!show) { box.innerHTML = ''; box.style.display = 'none'; return; }
    box.style.display = '';
    box.innerHTML = '<div class="cc-todo-h"><b>' + done + '/' + list.length + '</b> steps</div><ul>'
      + list.map((t) => '<li class="' + (t.status === 'completed' ? 'done' : t.status === 'in_progress' ? 'now' : '') + '"><i></i><span>'
        + esc(t.status === 'in_progress' && t.activeForm ? t.activeForm : t.content || '') + '</span></li>').join('') + '</ul>';
  }
  function renderLive(entry, id) {
    renderTodos(id);
    if (rewinding) { const b = root.querySelector('.cc-busy'); if (b) b.style.display = 'none'; return; }
    const ask = root.querySelector('.cc-ask'), busy = root.querySelector('.cc-busy');
    const prompt = readPrompt(entry);
    const sig = prompt ? JSON.stringify(prompt) : '';
    if (sig !== lastAskSig) {
      lastAskSig = sig;
      if (!prompt) { ask.innerHTML = ''; ask.style.display = 'none'; }
      else {
        const title = prompt.question.length ? prompt.question[0] : 'Claude is asking';
        const rest = prompt.question.slice(1);
        ask.style.display = '';
        if (prompt.kind === 'setup') {
          ask.innerHTML = '<div class="cc-ask-strip"><i></i>Needs you</div><div class="cc-ask-body"><div class="cc-ask-q">' + esc(prompt.question[0]) + '</div>'
            + '<p class="cc-ask-sub">' + esc(prompt.question[1]) + '</p>'
            + '<div class="cc-ask-a"><button class="cc-btn go" data-act="terminal"><span>Open Terminal</span></button></div></div>';
        } else if (prompt.kind === 'check') {
          lastCheck = prompt;
          ask.innerHTML = '<div class="cc-ask-strip"><i></i>Needs you</div><div class="cc-ask-body"><div class="cc-ask-q">' + esc(title) + '</div>'
            + (rest.length ? '<p class="cc-ask-sub">' + esc(rest.join(' ')) + '</p>' : '')
            + (prompt.items.length ? '<div class="cc-checks">' + prompt.items.map((o) => '<button class="cc-check' + (o.on ? ' on' : '') + '" data-nav="' + o.idx + '" data-press=" "><i></i><span>' + esc(o.text) + '</span></button>').join('') + '</div>' : '')
            + '<div class="cc-ask-a">' + prompt.actions.map((o, i) => '<button class="cc-btn' + (i === 0 ? ' go' : '') + '" data-nav="' + o.idx + '" data-press="\r"><span>' + esc(o.text) + '</span></button>').join('')
            + '<button class="cc-btn no" data-key="\x1b"><span>' + esc(prompt.esc.replace(/^./, (c) => c.toUpperCase())) + '</span><kbd>Esc</kbd></button></div></div>';
        } else ask.innerHTML = '<div class="cc-ask-strip"><i></i>Needs you</div><div class="cc-ask-body"><div class="cc-ask-q">' + esc(title) + '</div>'
          + (rest.length ? (rest.length > 2 || rest.some((l) => /^\s{2,}|[{}();=<>]/.test(l)) ? '<pre class="cc-ask-detail">' + esc(rest.join('\n')) + '</pre>' : '<p class="cc-ask-sub">' + esc(rest.join(' ')) + '</p>') : '')
          + '<div class="cc-ask-a">' + prompt.options.map((o, i) => FREE_OPT.test(o.text)
            ? '<label class="cc-free"><input type="text" data-free="' + o.n + '" placeholder="Type your own answer…" spellcheck="true"><kbd>Enter</kbd></label>'
            : '<button class="cc-btn' + (i === 0 ? ' go' : '') + (o.sel ? ' sel' : '') + '" data-key="' + o.n + '"><span>' + esc(o.text) + '</span><kbd>' + o.n + '</kbd></button>').join('')
          + (prompt.options.some((o) => /never mind|cancel/i.test(o.text)) ? '' : '<button class="cc-btn no" data-key="\x1b"><span>Cancel</span><kbd>Esc</kbd></button>') + '</div></div>';
      }
    }
    let status = prompt ? null : readStatus(entry);
    const stw = store.get(id);
    if (!status && !prompt && stw && stw.sent && Date.now() - (stw.sentAt || 0) < 120000) status = 'Thinking…';   // sent, Claude hasn't picked it up yet
    busy.style.display = status ? '' : 'none';
    if (status) { // update the words only, so the working marker keeps animating instead of restarting
      const words = cleanStatus(status);
      const sp = busy.querySelector('span');
      if (!sp) busy.innerHTML = '<i></i><span>' + esc(words) + '</span><em>Esc to stop</em>';
      else if (sp.textContent !== words) sp.textContent = words;
    }
    // background shells/tasks Claude left running ("1 shell still running" under its last reply)
    const bgEl = root.querySelector('.cc-bg');
    if (bgEl) {
      let bg = '';
      if (!prompt) for (const l of screenLines(entry, 14)) { const ag = l.match(/[⧉◫□]\s*([^·←]+?)\s*(?:·|←)[^\n]*?(\d+)\s+agents?/i); if (ag) { bg = ag[2] + ' agent' + (+ag[2] === 1 ? '' : 's') + ' running · ' + ag[1].replace(/[….]+$/, '').trim(); break; } }
      if (!bg && !prompt && !status) for (const l of screenLines(entry, 14)) { const m = l.match(/\b(\d+)\s+((?:background\s+)?(?:shells?|tasks?|agents?|commands?))\s+(?:still\s+)?running\b/i); if (m) { bg = m[1] + ' ' + m[2].toLowerCase() + ' still running'; break; } }
      if (bgEl.dataset.t !== bg) {
        bgEl.dataset.t = bg; bgEl.style.display = bg ? '' : 'none';
        bgEl.innerHTML = bg ? '<i></i><span title="' + esc(bg) + '">' + esc(bg) + '</span><button type="button" class="cc-bg-see">See in Terminal</button>' : '';
        const b = bgEl.querySelector('.cc-bg-see'); if (b) b.addEventListener('click', () => { const t = tabs && tabs.querySelector('[data-v="terminal"]'); if (t) t.click(); });
      }
    }
    document.body.classList.toggle('cl-chat-asking', !!prompt);
    settleSteps(store.get(id), !!status || !!prompt);
    renderInfo(entry, id);
  }

  // ------------------------------------------------------------------ model · effort · mode in the message box
  const MODEL_NAMES = { fable: 'Fable', opus: 'Opus', sonnet: 'Sonnet', haiku: 'Haiku' };
  function modelName(m) {
    const x = String(m || '').match(/claude-([a-z]+)-(\d+)(?:-(\d+))?/);
    if (!x) return m ? String(m) : '';
    return (MODEL_NAMES[x[1]] || x[1]) + ' ' + x[2] + (x[3] && x[3].length < 3 ? '.' + x[3] : '');
  }
  const MODE_NAMES = { bypassPermissions: 'Bypass', acceptEdits: 'Accept edits', plan: 'Plan', default: 'Manual', auto: 'Auto', manual: 'Manual' };
  function liveMode(entry) {
    const lines = screenLines(entry, 8).join('\n');
    if (/bypass permissions on/i.test(lines)) return 'Bypass';
    if (/plan mode on/i.test(lines)) return 'Plan';
    if (/accept edits on/i.test(lines)) return 'Accept edits';
    if (/auto mode on/i.test(lines)) return 'Auto';
    if (/manual mode on/i.test(lines)) return 'Manual';
    return null;
  }
  const MODEL_OPTS = [['fable', 'Fable 5.2'], ['opus', 'Opus 5.5'], ['sonnet', 'Sonnet 5.5'], ['haiku', 'Haiku 5.5']];
  const EFFORT_OPTS = [['low', 'Low'], ['medium', 'Medium'], ['high', 'High'], ['xhigh', 'X-High'], ['max', 'Max']];
  const MODE_OPTS = ['Manual', 'Accept edits', 'Plan', 'Auto', 'Bypass'];
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  let switching = false;
  const MODEL_INFO = { fable: 'Most capable. Best for hard, long work.', opus: 'Strong all-rounder for everyday work.', sonnet: 'Fast and capable. Good for quick jobs.', haiku: 'Fastest and lightest. Simple tasks.' };
  const EFFORT_INFO = { low: 'Quick answers, least thinking.', medium: 'Balanced thinking for most work.', high: 'Thinks longer before answering.', xhigh: 'Deep thinking for tricky problems.', max: 'Thinks as long as it needs.' };
  const MODE_INFO = { 'Manual': 'Asks before every change.', 'Accept edits': 'Edits files freely, asks for commands.', 'Plan': 'Plans first, changes nothing.', 'Auto': 'Decides for itself what is safe.', 'Bypass': 'Never asks. Only if the session allows it.' };
  const GLYPHS = 'ABCDEFGHJKLMNPQRSTUVWXYZ0123456789#%&/<>';
  function decode(el, delay) {
    if (!el || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const final = el.textContent, len = final.length, t0 = performance.now() + (delay || 0), dur = 260 + len * 14;
    const frame = (now) => {
      const p = Math.max(0, Math.min(1, (now - t0) / dur));
      const keep = Math.floor(p * len);
      let out = final.slice(0, keep);
      for (let i = keep; i < len; i++) out += final[i] === ' ' ? ' ' : GLYPHS[(Math.random() * GLYPHS.length) | 0];
      el.textContent = out;
      if (p < 1) requestAnimationFrame(frame); else el.textContent = final;
    };
    requestAnimationFrame(frame);
  }
  let dropEl = null, optimistic = null;
  function closeDrop(instant) {
    const d = dropEl; if (!d) return; dropEl = null;
    document.querySelectorAll('.cl-composer-info .open').forEach((x) => x.classList.remove('open'));
    document.removeEventListener('mousedown', d._out, true); document.removeEventListener('keydown', d._key, true);
    if (instant) { d.remove(); return; }
    d.classList.add('out'); setTimeout(() => d.remove(), 160);
  }
  function pillMenu(anchor, what) {
    if (dropEl && dropEl._what === what) { closeDrop(); return; }
    closeDrop(true);
    const here = activeEntry(); if (!here) return;
    const id = here.id, st = stateFor(id);
    const cur = what === 'model' ? modelName(st.model) : what === 'effort' ? String(st.effort || '').toLowerCase() : (liveMode(here.entry) || '');
    const d = document.createElement('div'); d.className = 'cl-drop ' + what; d._what = what;
    let items = [];
    if (what === 'model') items = MODEL_OPTS.map(([v, l]) => ({ v, l, desc: MODEL_INFO[v], on: cur.toLowerCase().startsWith(l.split(' ')[0].toLowerCase()) }));
    if (what === 'mode') items = MODE_OPTS.map((l) => ({ v: l, l, desc: MODE_INFO[l], on: cur === l }));
    const title = what === 'model' ? 'Model' : what === 'effort' ? 'Effort' : 'Mode';
    let body = '';
    if (what === 'effort') {
      const idx = Math.max(0, EFFORT_OPTS.findIndex(([v]) => v === cur));
      body = '<div class="cd-power" data-n="' + (idx + 1) + '">' + EFFORT_OPTS.map(([v, l], i) => '<button class="cd-seg" data-i="' + i + '" data-v="' + v + '" title="' + l + '"><i></i></button>').join('') + '</div>'
        + '<div class="cd-plabels">' + EFFORT_OPTS.map(([v, l], i) => '<span data-i="' + i + '">' + l + '</span>').join('') + '</div>'
        + '<div class="cd-pdesc"><b>' + esc((EFFORT_OPTS[idx] || [, ''])[1]) + '</b><span>' + esc(EFFORT_INFO[(EFFORT_OPTS[idx] || [''])[0]] || '') + '</span></div>';
    } else {
      body = '<div class="cd-list"><span class="cd-glide"></span>' + items.map((o, i) => '<button class="cd-item' + (o.on ? ' on' : '') + '" data-i="' + i + '" style="--d:' + (i * 28) + 'ms"><span class="cd-dia"></span><span class="cd-txt"><b>' + esc(o.l) + '</b><small>' + esc(o.desc) + '</small></span>' + (o.on ? '<em>Now</em>' : '') + '</button>').join('') + '</div>';
    }
    d.innerHTML = '<div class="cd-head"><span>' + title + '</span><em>' + esc(what === 'effort' ? (EFFORT_OPTS.find(([v]) => v === cur) || [, cur])[1] || '' : cur) + '</em></div>' + body;
    document.body.appendChild(d); dropEl = d; anchor.classList.add('open');
    const r = anchor.getBoundingClientRect();
    // span exactly the row of pills: left edge of the first to right edge of the last
    const pills = [...(anchor.closest('.cl-composer-info') || anchor.parentElement).querySelectorAll('[data-act]')].filter((b) => b.offsetWidth);
    if (pills.length > 1) {
      const a0 = pills[0].getBoundingClientRect(), a1 = pills[pills.length - 1].getBoundingClientRect();
      d.style.minWidth = '0'; d.style.width = Math.round(a1.right - a0.left) + 'px'; d.style.boxSizing = 'border-box';
      d.style.left = Math.round(a0.left) + 'px';
    } else d.style.left = Math.max(8, Math.min(r.left - 6, innerWidth - d.offsetWidth - 8)) + 'px';
    d.style.bottom = (innerHeight - r.top + 10) + 'px';
    d.style.setProperty('--ox', Math.max(12, r.left - parseFloat(d.style.left) + r.width / 2) + 'px');
    const pick = (v, l, btn) => {
      if (btn) btn.classList.add('picked');
      setTimeout(() => { closeDrop(); if (!(items.find((o) => o.v === v) || {}).on && !(what === 'effort' && v === cur)) doSwitch(id, what, v, l); }, 170);
    };
    if (what === 'effort') {
      const power = d.querySelector('.cd-power'), desc = d.querySelector('.cd-pdesc');
      const show = (i) => { power.dataset.n = i + 1; d.querySelectorAll('.cd-plabels span').forEach((x) => x.classList.toggle('on', +x.dataset.i === i)); desc.innerHTML = '<b>' + esc(EFFORT_OPTS[i][1]) + '</b><span>' + esc(EFFORT_INFO[EFFORT_OPTS[i][0]]) + '</span>'; };
      const base = Math.max(0, EFFORT_OPTS.findIndex(([v]) => v === cur)); show(base);
      power.addEventListener('mouseover', (e) => { const sgm = e.target.closest('.cd-seg'); if (sgm) show(+sgm.dataset.i); });
      power.addEventListener('mouseleave', () => show(base));
      power.addEventListener('click', (e) => { const sgm = e.target.closest('.cd-seg'); if (sgm) { const [v, l] = EFFORT_OPTS[+sgm.dataset.i]; power.classList.add('picked'); pick(v, l); } });
      d._sel = base; d._show = show;
    } else {
      const list = d.querySelector('.cd-list'), glide = d.querySelector('.cd-glide');
      const moveTo = (btn) => { if (!btn) { glide.style.opacity = '0'; return; } glide.style.opacity = '1'; glide.style.transform = 'translateY(' + btn.offsetTop + 'px)'; glide.style.height = btn.offsetHeight + 'px'; };
      list.addEventListener('mouseover', (e) => { const btn = e.target.closest('.cd-item'); if (btn) { moveTo(btn); d._sel = +btn.dataset.i; } });
      list.addEventListener('mouseleave', () => moveTo(null));
      list.addEventListener('click', (e) => { const btn = e.target.closest('.cd-item'); if (btn) { const o = items[+btn.dataset.i]; pick(o.v, o.l, btn); } });
      d._sel = Math.max(0, items.findIndex((o) => o.on)); d._move = (i) => { const btn = list.children[i + 1]; moveTo(btn); };
    }
    d._out = (e) => { if (!d.contains(e.target) && !anchor.contains(e.target)) closeDrop(); };
    d._key = (e) => {
      const n = what === 'effort' ? EFFORT_OPTS.length : items.length;
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeDrop(); return; }
      const step = what === 'effort' ? { ArrowRight: 1, ArrowLeft: -1, ArrowUp: 1, ArrowDown: -1 }[e.key] : { ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (step) { e.preventDefault(); e.stopPropagation(); d._sel = (d._sel + step + n) % n; if (d._show) d._show(d._sel); if (d._move) d._move(d._sel); return; }
      if (e.key === 'Enter') { e.preventDefault(); e.stopPropagation(); if (what === 'effort') { const [v, l] = EFFORT_OPTS[d._sel]; pick(v, l); } else { const o = items[d._sel]; pick(o.v, o.l, d.querySelectorAll('.cd-item')[d._sel]); } }
    };
    setTimeout(() => { document.addEventListener('mousedown', d._out, true); document.addEventListener('keydown', d._key, true); }, 0);
    requestAnimationFrame(() => d.classList.add('in'));
  }
  function askSwitch(label, ctx) {
    return new Promise((resolve) => {
      document.querySelectorAll('.cl-ctx').forEach((n) => n.remove());
      const anchor = document.querySelector('.cl-composer-info [data-act="model"]');
      const m = el('div', 'cl-ctx cl-ask-switch');
      m.setAttribute('role', 'dialog');
      const k = ctx >= 1000 ? Math.round(ctx / 1000) + 'k' : String(ctx);
      m.innerHTML = '<div class="q"><b>Switch to ' + esc(label) + '?</b><span>Claude re-reads the whole chat (' + esc(k) + ' tokens) on the new model, without the usual cache discount. On a long chat that uses a lot of credits.</span></div>'
        + '<button data-c="yes">Switch to ' + esc(label) + '</button><button data-c="no">Keep the current model</button>';
      document.body.appendChild(m);
      const r = anchor ? anchor.getBoundingClientRect() : { left: innerWidth / 2 - 160, top: innerHeight - 80 };
      m.style.left = Math.max(8, Math.min(r.left, innerWidth - m.offsetWidth - 8)) + 'px';
      m.style.top = Math.max(8, r.top - m.offsetHeight - 10) + 'px';
      const done = (ok) => { m.remove(); document.removeEventListener('mousedown', out, true); document.removeEventListener('keydown', key, true); resolve(ok); };
      const out = (e) => { if (!m.contains(e.target)) done(false); };
      const key = (e) => { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); done(false); } };
      setTimeout(() => { document.addEventListener('mousedown', out, true); document.addEventListener('keydown', key, true); }, 0);
      m.addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) done(b.dataset.c === 'yes'); });
      const no = m.querySelector('[data-c="no"]'); if (no) no.focus();
    });
  }
  async function doSwitch(id, what, v, label) {
    const toast = window.smToast || (() => {});
    const here = activeEntry(); if (!here || here.id !== id) return;
    if (switching) return;
    if (readStatus(here.entry) || readPrompt(here.entry)) { toast('Wait until Claude is done'); return; }
    // A new model re-reads the whole conversation without the prompt cache. Claude
    // only warns in the terminal, so ask here instead of answering for the user.
    if (what === 'model' && (stateFor(id).ctx || 0) > 0) {
      switching = true;
      let ok = false; try { ok = await askSwitch(label, stateFor(id).ctx); } finally { switching = false; }
      if (!ok) return;
      // the question may have stayed open a while: still this session, and still idle?
      const now = activeEntry();
      if (!now || now.id !== id) return;
      if (readStatus(now.entry) || readPrompt(now.entry)) { toast('Wait until Claude is done'); return; }
    }
    switching = true;
    try {
      if (what === 'mode') {
        // the default mode shows no "… on" line: that is Manual
        const cur = () => liveMode(here.entry) || 'Manual';
        const start = cur();
        for (let i = 0; i < 6 && cur() !== v; i++) { window.api.sendInput(id, '\x1b[Z'); await wait(450); }
        if (cur() === v) toast('Mode: ' + label);
        else {
          // not offered here: go back to where we started rather than leaving the session in some other mode
          for (let i = 0; i < 6 && cur() !== start; i++) { window.api.sendInput(id, '\x1b[Z'); await wait(450); }
          toast(label + ' is not available in this session');
        }
      } else {
        window.api.sendInput(id, '\x15'); await wait(150); // clear Claude's own input line
        window.api.sendInput(id, '/' + what + ' ' + v); await wait(250);
        window.api.sendInput(id, '\r'); await wait(1100);
        if (what === 'model' && /Switch model\?/.test(screenLines(here.entry, 14).join('\n'))) { window.api.sendInput(id, '\r'); await wait(900); }
        const st = stateFor(id);
        if (what === 'model') st.model = label; else st.effort = v;
        toast((what === 'model' ? 'Model: ' : 'Effort: ') + label);
      }
    } finally { switching = false; infoSig = ''; renderInfo(here.entry, id); }
  }
  let infoSig = '';
  // ---- context meter: tokens in the session vs. the point where Claude Code auto-compacts
  const compactAt = (model) => {
    const learned = +localStorage.getItem('rlCompactAt:' + modelName(model)) || 0;
    if (learned) return learned;
    const m = String(model || '').match(/(\d+)[-.]\d+/);
    return m && +m[1] >= 5 ? 370000 : 160000;
  };
  function learnCompact(model, pre) { const k = 'rlCompactAt:' + modelName(model); const old = +localStorage.getItem(k) || 0; if (pre > old) localStorage.setItem(k, String(pre)); }
  const fmtK = (n) => n >= 1e6 ? (n / 1e6).toFixed(1) + 'M' : Math.round(n / 1000) + 'K';
  // was the Context menu open when the mouse went down on its pill? (the menu closes on that press)
  let ctxOpenAtDown = 0;
  document.addEventListener('mousedown', (e) => { if (e.target.closest && e.target.closest('.cl-ctx-pill') && document.querySelector('.sm-menu.sm-menu-sm')) ctxOpenAtDown = Date.now(); }, true);
  function ctxMenu(b, id) {
    const st = stateFor(id); const at = compactAt(st.model); const used = st.ctx || 0; const pct = Math.min(100, Math.round(used / at * 100));
    window.smMenu(b, [
      { head: fmtK(used) + ' of ' + fmtK(at) + ' used' },
      { icon: 'archive', label: 'Compact now', title: 'Summarise older turns to free up space. Claude does this by itself at ' + fmtK(at) + '.', run: () => sendCmd(id, '/compact', 'Compacting…') },
    ]);
    // as wide as the Context pill + send button, lined up with them
    const m = document.querySelector('.sm-menu'), sendB = b.closest('.cl-composer-box') && b.closest('.cl-composer-box').querySelector('.cl-composer-send');
    if (m && sendB) {
      const pr = b.getBoundingClientRect(), sr = sendB.getBoundingClientRect();
      m.classList.add('sm-menu-sm');
      m.style.minWidth = '0'; m.style.boxSizing = 'border-box';
      const w = Math.max(Math.round(sr.right - pr.left), 140);
      m.style.width = w + 'px'; m.style.left = Math.round(sr.right - w) + 'px';
      m.style.top = Math.round(Math.min(pr.top, sr.top) - m.getBoundingClientRect().height - 6) + 'px';
    }
  }
  async function sendCmd(id, cmd, note) {
    const toast = window.smToast || (() => {});
    const here = activeEntry(); if (!here || here.id !== id) return;
    if (readStatus(here.entry) || readPrompt(here.entry)) { toast('Wait until Claude is done'); return; }
    window.api.sendInput(id, '\x15'); await wait(150);
    window.api.sendInput(id, cmd); await wait(120); window.api.sendInput(id, '\r');
    if (note) toast(note);
  }
  function renderInfo(entry, id) {
    const box = document.querySelector('#cl-composer .cl-composer-box');
    if (!box) return;
    let info = box.querySelector('.cl-composer-info');
    if (!info) {
      info = el('div', 'cl-composer-info');
      box.insertBefore(info, box.querySelector('.cl-composer-send'));
      info.addEventListener('click', (e) => {
        const b = e.target.closest('button'); if (!b || !shownFor || !window.smMenu) return;
        if (b.dataset.ctx) { if (Date.now() - ctxOpenAtDown < 400) return; ctxMenu(b, shownFor); return; }   // a second click closes it
        pillMenu(b, b.dataset.act);
      });
    }
    const st = stateFor(id);
    const model = modelName(st.model), effort = st.effort ? st.effort[0].toUpperCase() + st.effort.slice(1) : '';
    // the footer is hidden while Claude asks a question: keep the last mode it showed
    const seen = liveMode(entry); if (seen) st.lastMode = seen;
    const mode = seen || st.lastMode || MODE_NAMES[st.mode] || '';
    let vals = { model, effort, mode };
    if (optimistic && optimistic.id === id && Date.now() < optimistic.until) {
      if (vals[optimistic.what].toLowerCase() === optimistic.label.toLowerCase()) optimistic = null; else vals[optimistic.what] = optimistic.label;
    }
    const at = compactAt(st.model), used = st.ctx || 0, pct = used ? Math.min(100, Math.round(used / at * 100)) : 0;
    const sig = vals.model + '|' + vals.effort + '|' + vals.mode + '|' + pct;
    if (sig === infoSig && info.childNodes.length) return;
    const prev = {}; info.querySelectorAll('button[data-act]').forEach((x) => { prev[x.dataset.act] = (x.querySelector('b') || {}).textContent; });
    infoSig = sig;
    info.innerHTML = (vals.model ? '<button data-act="model" title="Change model"><small>Model</small><b>' + esc(vals.model) + '</b></button>' : '')
      + (vals.effort ? '<button data-act="effort" title="Change effort"><small>Effort</small><b>' + esc(vals.effort) + '</b></button>' : '')
      + (vals.mode ? '<button data-act="mode" title="Change mode"><small>Mode</small><b>' + esc(vals.mode) + '</b></button>' : '')
      + (used ? '<button data-ctx="1" class="cl-ctx-pill' + (pct >= 90 ? ' hot' : pct >= 70 ? ' warm' : '') + '" title="' + fmtK(used) + ' tokens of about ' + fmtK(at) + ' before Claude auto-compacts"><small>Context</small><b>' + pct + '%</b><i style="--p:' + pct + '%"></i></button>' : '');
    info.querySelectorAll('button[data-act]').forEach((x) => { const bEl = x.querySelector('b'); if (prev[x.dataset.act] && bEl && prev[x.dataset.act] !== bEl.textContent) { bEl.classList.remove('roll'); void bEl.offsetWidth; bEl.classList.add('roll'); } });
        if (dropEl) { const o = info.querySelector('[data-act="' + dropEl._what + '"]'); if (o) o.classList.add('open'); }
  }


  // ------------------------------------------------------------------ right-click on any path
  async function pathMenu(p0, x, y) {
    const p = absPath(p0);
    let kind = 'file'; try { kind = (await window.api.rlPathKind(p)).kind || 'file'; } catch {}
    document.querySelectorAll('.cl-ctx').forEach((n) => n.remove());
    const m = el('div', 'cl-ctx');
    m.setAttribute('role', 'menu');
    m.innerHTML = '<div class="p" title="' + esc(p) + '">' + esc(p) + '</div>'
      + (kind === 'dir'
        ? '<button data-c="ext">Open in File Explorer</button>'
        : IMAGE.test(p) ? '<button data-c="play">View</button><button data-c="ext">Open with default app</button><button data-c="reveal">Show in File Explorer</button>'
        : MEDIA(p) ? '<button data-c="play">Play</button><button data-c="ext">Open with default app</button><button data-c="reveal">Show in File Explorer</button>'
        : (window.rlOpenInEditor ? '<button data-c="edit">Open in editor</button>' : '') + '<button data-c="open">Open in preview</button><button data-c="ext">Open with default app</button><button data-c="reveal">Show in File Explorer</button>')
      + '<hr><button data-c="copy">Copy path</button>';
    document.body.appendChild(m);
    m.style.left = Math.max(4, Math.min(x, innerWidth - m.offsetWidth - 8)) + 'px';
    m.style.top = Math.max(4, Math.min(y, innerHeight - m.offsetHeight - 8)) + 'px';
    const close = () => { m.remove(); document.removeEventListener('mousedown', out, true); document.removeEventListener('keydown', key, true); };
    const out = (e) => { if (!m.contains(e.target)) close(); };
    const key = (e) => { if (e.key === 'Escape') { e.preventDefault(); close(); } };
    document.addEventListener('mousedown', out, true);
    document.addEventListener('keydown', key, true);
    m.addEventListener('click', (e) => {
      const b = e.target.closest('button'); if (!b) return;
      try {
        if (b.dataset.c === 'open') preview(p);
        else if (b.dataset.c === 'play') playVideo(p);
        else if (b.dataset.c === 'edit') window.rlOpenInEditor(p);
        else if (b.dataset.c === 'reveal') { if (window.api.clReveal) window.api.clReveal(p); }
        else if (b.dataset.c === 'ext') Promise.resolve(window.api.rlOpenFile ? window.api.rlOpenFile(p) : window.api.openPath(p)).then((r) => { const tt = window.smToast || (() => {}); if (r && r.error) tt('Could not open: ' + r.error); else if (r && r.revealed) tt('Programs and scripts aren’t run from here; showing it in its folder instead'); });
        else if (b.dataset.c === 'copy') { if (window.api.writeClipboard) window.api.writeClipboard(p); else navigator.clipboard.writeText(p); }
      } catch {}
      close();
    });
    const first = m.querySelector('button'); if (first) first.focus();
  }
  window.addEventListener('cl-path-menu', (e) => { const d = e.detail || {}; if (d.path) pathMenu(d.path, d.x, d.y); });
  document.addEventListener('contextmenu', (e) => {
    const t = e.target.closest && e.target.closest('[data-path], [data-file-path]');
    if (!t) return;
    const p = t.dataset.path || t.dataset.filePath;
    // relative paths only inside the chat, where they are Claude's own file links
    if (!p || (!/^(?:[A-Za-z]:[\\/]|\\\\|\/)/.test(p) && !t.closest('#cl-chat'))) return;
    e.preventDefault(); e.stopPropagation();
    pathMenu(p, e.clientX, e.clientY);
  }, true);

  // Number keys answer a visible prompt when the message box is empty.
  document.addEventListener('keydown', (e) => {
    if (!shownFor || !root || root.style.display === 'none' || e.ctrlKey || e.altKey || e.metaKey) return;
    const ask = root.querySelector('.cc-ask');
    if (!ask || ask.style.display === 'none') return;
    // only from the (empty) message box or when nothing is being typed in; never from search, forms or editors
    const a = document.activeElement;
    const box = document.querySelector('#cl-composer textarea');
    const editable = a && (a.tagName === 'TEXTAREA' || a.tagName === 'INPUT' || a.tagName === 'SELECT' || a.isContentEditable);
    if (editable && (a !== box || a.value)) return;
    if (document.querySelector('#sm-veil.on, #sm-np, .sm-menu, #sm-kit, #rw-dlg')) return;
    const b = /^[1-9]$/.test(e.key) && ask.querySelector('[data-key="' + e.key + '"]');
    if (b) { e.preventDefault(); e.stopPropagation(); b.click(); }
  }, true);

  function tick() {
    const here = viewEntry();
    show(here ? here.id : null);
    if (root) root.classList.toggle('ended', !!(here && here.entry.closed));
    if (here && root && root.style.display !== 'none' && !(document.hidden && Date.now() - lastPoll < 4000)) poll();
  }
  const start = () => { setInterval(tick, 300); tick(); };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start); else start();

})();
