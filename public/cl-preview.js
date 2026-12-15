// claude-theme-patch: extra previews (Word, Excel, video, audio), image zoom,
// and clickable project-relative file paths in terminals.
// Loaded after viewer-panel.js and terminal-links.js; wraps their public
// entry points instead of editing them, so app updates keep working.
(function () {
  'use strict';

  // ------------------------------------------------------------ viewer
  const VP = window.ViewerPanel;
  const EXTRA = ['docx', 'sheet', 'video', 'audio'];
  if (VP && VP.prototype && typeof VP.prototype._renderPreview === 'function') {
    const P = VP.prototype;
    const isMedia0 = P._isMedia;
    const open0 = P.open;
    const render0 = P._renderPreview;
    const destroy0 = P.destroy;

    P._isMedia = function () {
      return EXTRA.includes(this.previewType) || isMedia0.call(this);
    };

    P.open = function (title, filePath, content, preview) {
      this._clPreview = preview || {};
      return open0.apply(this, arguments);
    };

    P.destroy = function () {
      this._clPreview = null;
      return destroy0.apply(this, arguments);
    };

    const fileName = (p) => String(p || '').split(/[\\/]/).pop();

    function showError(panel, message) {
      const error = document.createElement('div');
      error.className = 'viewer-preview-error';
      const text = document.createElement('div');
      text.textContent = message;
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'cl-open-external';
      button.textContent = 'Open in default app';
      button.addEventListener('click', () => {
        if (window.api && window.api.openFileExternally) window.api.openFileExternally(panel.filePath);
      });
      error.append(text, button);
      panel.previewEl.replaceChildren(error);
    }

    P._renderPreview = function () {
      if (!EXTRA.includes(this.previewType)) return render0.call(this);
      const preview = this._clPreview || {};
      const name = fileName(this.filePath);
      this.previewEl.replaceChildren();

      if (this.previewType === 'video' || this.previewType === 'audio') {
        this.previewEl.className = 'viewer-media-preview viewer-media-preview--image cl-av-preview';
        this.previewEl.style.display = 'flex';
        const player = document.createElement(this.previewType);
        player.controls = true;
        player.preload = 'metadata';
        player.title = name;
        player.addEventListener('error', () => {
          showError(this, `This ${this.previewType} could not be played here. Its format may not be supported.`);
        });
        player.src = preview.fileUrl || '';
        this.previewEl.appendChild(player);
        return;
      }

      // docx / sheet: sandboxed frame, same pattern as the PowerPoint preview.
      this.previewEl.className = 'viewer-media-preview';
      this.previewEl.style.display = 'block';
      if (!preview.previewUrl || !preview.base64) {
        showError(this, 'This document could not be displayed.');
        return;
      }
      const frame = document.createElement('iframe');
      frame.className = 'viewer-preview-frame cl-doc-frame';
      frame.title = `Document preview: ${name}`;
      frame.setAttribute('sandbox', 'allow-scripts');
      frame.referrerPolicy = 'no-referrer';
      const version = this._openVersion;
      const kind = this.previewType;
      const base64 = preview.base64;
      frame.addEventListener('load', () => {
        if (version !== this._openVersion || !frame.contentWindow) return;
        const bytes = Uint8Array.from(atob(base64), (char) => char.charCodeAt(0));
        // Opaque-origin sandbox, so postMessage needs '*'. The destination is
        // this exact frame, and only the document's bytes are shared.
        frame.contentWindow.postMessage({ type: 'relay-doc', kind, name, buffer: bytes.buffer }, '*', [bytes.buffer]);
      }, { once: true });
      frame.src = preview.previewUrl;
      this.previewEl.appendChild(frame);
    };
  }

  // Click an image preview to toggle between fit-to-panel and actual size.
  document.addEventListener('click', (event) => {
    const img = event.target instanceof Element ? event.target.closest('.viewer-media-preview--image > img') : null;
    if (img) img.parentElement.classList.toggle('cl-zoomed');
  });

  // ------------------------------------------------------------ empty sidebar folders
  // A folder with no sessions at all has nothing to archive, so its archive
  // button silently did nothing. Let it hide the folder instead; the app brings
  // a hidden folder back by itself when a new session starts there.
  document.addEventListener('click', async (event) => {
    const button = event.target instanceof Element
      ? event.target.closest('#sidebar-content .project-header > .project-archive-btn') : null;
    if (!button) return;
    const header = button.parentElement;
    const group = header.closest('.project-group');
    if (!group || group.querySelector('.session-item')) return; // has sessions: normal archive
    // With a search or filter on, a group can look empty without being empty.
    const search = document.getElementById('search-input');
    const filtered = (search && search.value.trim() !== '')
      || ['star-toggle', 'running-toggle', 'today-toggle'].some((id) => document.getElementById(id)?.classList.contains('active'));
    const projectPath = header.title;
    if (filtered || !projectPath || !window.api || typeof window.api.removeProject !== 'function') return;
    event.stopPropagation();
    event.preventDefault();
    const name = header.querySelector('.project-name')?.textContent || projectPath;
    if (!confirm(`Hide "${name}" from the sidebar?\n\nIt has no sessions. Nothing is deleted, and it comes back when a new session starts there.`)) return;
    await window.api.removeProject(projectPath);
    if (typeof loadProjects === 'function') loadProjects();
  }, true);

  // ------------------------------------------------------------ pinned folders
  // A pin button on each sidebar folder header. Pinned folders float to the top
  // (in the order they were pinned). Ordering is done with CSS `order`, so the
  // app's own DOM order and re-rendering are left alone.
  const sidebar = document.getElementById('sidebar-content');
  if (sidebar) {
    const PIN_KEY = 'cl-pinned-folders';
    const PIN_SVG = '<svg width="13" height="13" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M9.828.722a.5.5 0 0 1 .354.146l4.95 4.95a.5.5 0 0 1-.707.707c-.28-.28-.576-.49-.888-.656L10.073 9.333l-.07 3.181a.5.5 0 0 1-.853.354l-3.535-3.536-4.243 4.243a.5.5 0 1 1-.707-.707l4.243-4.243L1.372 5.11a.5.5 0 0 1 .354-.854l3.18-.07L8.37.722A3.37 3.37 0 0 1 9.12.074a.5.5 0 0 1 .708.002l-.707.707z"/></svg>';
    const readPins = () => {
      try {
        const value = JSON.parse(localStorage.getItem(PIN_KEY) || '[]');
        return Array.isArray(value) ? value.filter((item) => typeof item === 'string') : [];
      } catch { return []; }
    };
    // Same id scheme the sidebar uses for its folder groups.
    const groupId = (projectPath) => (typeof folderId === 'function'
      ? folderId(projectPath) : 'project-' + projectPath.replace(/[^a-zA-Z0-9_-]/g, '_'));
    const pinStyle = document.createElement('style');
    pinStyle.id = 'cl-pin-style';
    document.head.appendChild(pinStyle);

    const applyPins = () => {
      const pins = readPins();
      pinStyle.textContent = pins.map((projectPath, index) => {
        const group = '#sidebar-content > #' + CSS.escape(groupId(projectPath));
        return `${group} { order: ${index - 1000}; }\n${group} > .project-header > .cl-pin-btn { opacity: 1; color: #e2b55f; }`;
      }).join('\n');
      for (const button of sidebar.querySelectorAll('.cl-pin-btn')) {
        const pinned = pins.includes(button.parentElement.title);
        button.title = pinned ? 'Unpin folder' : 'Pin folder to top';
        button.setAttribute('aria-pressed', String(pinned));
      }
    };

    // The sidebar is re-rendered often and drops unknown nodes, so put the
    // button back whenever it goes missing. Always appended last; CSS places it.
    const ensurePinButtons = () => {
      let added = false;
      for (const header of sidebar.querySelectorAll('.project-group > .project-header')) {
        if (header.querySelector(':scope > .cl-pin-btn')) continue;
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'cl-pin-btn';
        button.innerHTML = PIN_SVG;
        header.appendChild(button);
        added = true;
      }
      if (added) applyPins();
    };
    new MutationObserver(ensurePinButtons).observe(sidebar, { childList: true, subtree: true });

    document.addEventListener('click', (event) => {
      const button = event.target instanceof Element
        ? event.target.closest('#sidebar-content .project-header > .cl-pin-btn') : null;
      if (!button) return;
      event.stopPropagation();
      event.preventDefault();
      const projectPath = button.parentElement.title;
      if (!projectPath) return;
      const pins = readPins();
      const at = pins.indexOf(projectPath);
      if (at >= 0) pins.splice(at, 1); else pins.push(projectPath);
      localStorage.setItem(PIN_KEY, JSON.stringify(pins));
      applyPins();
    }, true);

    ensurePinButtons();
    applyPins();
  }

  // ------------------------------------------------------------ search
  // The app's search index only answers queries of 3+ characters and never
  // looks at folder names, so short words and folder searches came back empty,
  // and a hit inside a conversation looked no different from an unfiltered row.
  // app.js calls this right after its own search (see patch.js).
  let searchState = null; // { query, snippets: Map<sessionId, html> }
  const escapeHtml = (text) => String(text).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

  window.clExtendSearch = function (query, results, ids, projects) {
    const needle = String(query || '').toLowerCase();
    const snippets = new Map();
    for (const result of results || []) {
      if (!result || typeof result.snippet !== 'string' || !result.snippet.includes('<mark>')) continue;
      const html = escapeHtml(result.snippet.replace(/\s+/g, ' ')).replace(/&lt;mark&gt;/g, '<mark>').replace(/&lt;\/mark&gt;/g, '</mark>');
      snippets.set(result.id, html);
    }
    searchState = { query: String(query || ''), snippets };
    if (!needle || !ids || !Array.isArray(projects)) return;
    for (const project of projects) {
      const folder = String(project.projectPath || '').split(/[\\/]/).filter(Boolean).slice(-2).join('/').toLowerCase();
      const folderHit = folder.includes(needle);
      for (const session of project.sessions || []) {
        const title = String(session.name || session.aiTitle || session.summary || '').toLowerCase();
        if (folderHit || title.includes(needle)) ids.add(session.sessionId);
      }
    }
  };

  const searchSidebar = document.getElementById('sidebar-content');
  const searchBox = document.getElementById('search-input');
  if (searchSidebar && searchBox) {
    const decorate = () => {
      const query = searchBox.value.trim();
      const active = !!query && !!searchState && searchState.query === query
        && !!document.querySelector('.sidebar-tab.active[data-tab="sessions"]');
      for (const stale of searchSidebar.querySelectorAll('.cl-snippet')) {
        const item = stale.closest('.session-item');
        const html = active && item ? searchState.snippets.get(item.dataset.sessionId) : null;
        if (!html || stale.dataset.q !== query) stale.remove();
      }
      const empty = searchSidebar.querySelector(':scope > .cl-search-empty');
      if (!active) { if (empty) empty.remove(); return; }
      for (const item of searchSidebar.querySelectorAll('.session-item')) {
        const html = searchState.snippets.get(item.dataset.sessionId);
        if (!html || item.querySelector('.cl-snippet')) continue;
        const line = document.createElement('div');
        line.className = 'cl-snippet';
        line.dataset.q = query;
        line.innerHTML = html;
        (item.querySelector('.session-row') || item).appendChild(line);
      }
      const none = !searchSidebar.querySelector('.session-item');
      if (none && !empty) {
        const note = document.createElement('div');
        note.className = 'cl-search-empty';
        note.textContent = 'No sessions match “' + query + '”';
        searchSidebar.appendChild(note);
      } else if (empty && (!none || !empty.textContent.includes('“' + query + '”'))) empty.remove();
    };
    let decorateQueued = false;
    const queueDecorate = () => {
      if (decorateQueued) return;
      decorateQueued = true;
      requestAnimationFrame(() => { decorateQueued = false; try { decorate(); } catch (err) { console.warn('[cl-search]', err); } });
    };
    new MutationObserver(queueDecorate).observe(searchSidebar, { childList: true, subtree: true });
    searchBox.addEventListener('input', () => setTimeout(queueDecorate, 400));
  }

  // ------------------------------------------------------------ relative paths
  const TFL = window.TerminalFileLinks;
  if (TFL && typeof TFL.createFileLinkProvider === 'function' && typeof TFL.logicalLine === 'function') {
    const create0 = TFL.createFileLinkProvider;
    const ABSOLUTE = /^(?:[\\/]|~[\\/]|[a-z]:[\\/]|[a-z][a-z\d+.-]*:\/\/)/i;
    const RELATIVE = /^(?:\.{1,2}[\\/])*[\w@$+~\-][^:*?"<>|]*\.[A-Za-z][A-Za-z0-9]{0,7}(?::\d+(?::\d+)?)?$/;

    function relativeReferences(text) {
      const found = [];
      const tokens = /[^\s"'`<>|]+/g;
      let match;
      while ((match = tokens.exec(text)) && found.length < 16) {
        let value = match[0];
        let start = match.index;
        // Tool-call style output, e.g. Read(src/app.js) or Update(docs/plan.md)
        const lead = (value.match(/^(?:[A-Za-z]+\()?[(\[{*]*/) || [''])[0].length;
        value = value.slice(lead); start += lead;
        value = value.replace(/[.,;:!?*)\]}]+$/, '');
        if (value.length < 3 || value.length > 260) continue;
        if (ABSOLUTE.test(value) || value.includes('://') || !RELATIVE.test(value)) continue;
        found.push({ reference: value, start, end: start + value.length });
      }
      return found;
    }

    function joinPath(base, relative) {
      const separator = /^[a-z]:[\\/]/i.test(base) || base.includes('\\') ? '\\' : '/';
      return base.replace(/[\\/]+$/, '') + separator + relative.replace(/^(?:\.[\\/])+/, '');
    }

    // ---------------------------------------------------------- paths with spaces
    // "G:\My Drive\Clips\final cut.mp4": nothing in plain text marks where such a
    // path ends, so every "….ext" ending after a drive letter is offered and the
    // longest one that is a real file wins. A path that the program wrapped onto
    // the next line (at one of its spaces) is put back together first.
    const SPACED_START = /(?<![A-Za-z0-9])[A-Za-z]:[\\/]/g;

    function spacedMatches(terminal, head) {
      if (!head || !head.positions.length) return [];
      let text = head.text.replace(/\s+$/, '');
      SPACED_START.lastIndex = 0;
      if (!SPACED_START.test(text)) return [];
      const own = text.length; // a path has to start on this line
      let positions = head.positions.slice(0, own);
      let next = head.positions[head.positions.length - 1].end.y; // 0-based row after this line
      for (let extra = 0; extra < 2; extra++) {
        const more = TFL.logicalLine(terminal, next + 1);
        if (!more || more.first !== next || !more.positions.length) break;
        const body = more.text.replace(/\s+$/, '');
        const lead = body.length - body.trimStart().length;
        if (lead >= body.length) break; // blank line: the paragraph ended
        text += ' ' + body.slice(lead);
        positions = positions.concat([null], more.positions.slice(lead, body.length));
        next = more.positions[more.positions.length - 1].end.y;
      }
      const matches = [];
      SPACED_START.lastIndex = 0;
      let match;
      while ((match = SPACED_START.exec(text)) && match.index < own && matches.length < 8) {
        const start = match.index;
        const rest = text.slice(start + 2, start + 262);
        const stop = rest.search(/[:*?"<>|\t]|\s{2,}/);
        const body = stop < 0 ? rest : rest.slice(0, stop);
        if (!body.includes(' ')) continue; // no spaces: the ordinary matcher has it
        const options = [];
        const ends = /\.[A-Za-z0-9]{1,8}(?![A-Za-z0-9])/g;
        let e;
        while ((e = ends.exec(body)) && options.length < 8) {
          const end = start + 2 + e.index + e[0].length;
          const value = text.slice(start, end);
          const a = positions[start], b = positions[end - 1];
          if (!value.includes(' ') || !a || !b) continue;
          const rows = new Map();
          for (let i = start; i < end; i++) {
            const p = positions[i];
            if (!p) continue;
            const span = rows.get(p.start.y);
            if (!span) rows.set(p.start.y, { y: p.start.y, x1: p.start.x, x2: p.end.x });
            else { span.x1 = Math.min(span.x1, p.start.x); span.x2 = Math.max(span.x2, p.end.x); }
          }
          options.push({ path: value, start: a.start, end: b.end, spans: [...rows.values()] });
        }
        if (options.length) matches.push(options.reverse()); // longest first
      }
      return matches;
    }
    const before = (p, q) => p.y < q.y || (p.y === q.y && p.x <= q.x);

    // ---------------------------------------------------------- inline images
    // Terminals only draw text, so pictures are laid over the terminal instead:
    // every file path that exists gets a permanent underline, and every image
    // path gets a thumbnail in the empty space to the right of its line. Nothing
    // is drawn over text, and the terminal's own output is never modified.
    const IMAGE = /\.(?:png|jpe?g|jfif|gif|webp|bmp|svg|avif|ico)$/i;
    const VIDEO = /\.(?:mp4|m4v|webm|mov|mkv|ogv)$/i; // shown the same way, as a player
    const MAX_THUMB_ROWS = 8;
    const BIG_ROWS = 14;        // height of a picture shown under its paragraph, in terminal rows
    const BLOCK_ROWS = 10;      // how far below a path its paragraph may run
    const MAX_STRIP = 4;        // pictures side by side under one paragraph
    const IDLE_MS = 1200;       // no output for this long = the program is waiting
    const SAFE_MARGIN = 12;     // rows above the cursor that a waiting program may still redraw

    // Opens real blank rows in the terminal's history so a picture can sit in
    // the flow of the text. Rows at and below 'index' keep their place on screen
    // and everything above moves up, the same way the terminal itself scrolls,
    // so the running program (which only ever addresses the screen from the
    // cursor upward) is not disturbed as long as 'index' is above what it redraws.
    function insertBlankRows(terminal, index, count) {
      try {
        const core = terminal._core;
        const buffers = core && core.buffers;
        const buf = buffers && buffers.active;
        if (!buf || buf !== buffers.normal || !buf.lines) return false;
        if (typeof buf.lines.splice !== 'function' || typeof buf.getBlankLine !== 'function' || typeof buf.getNullCell !== 'function') return false;
        if (!Number.isInteger(buf.ybase) || !Number.isInteger(buf.ydisp)) return false;
        const service = core._bufferService;
        if (!service || !service._onScroll || typeof service._onScroll.fire !== 'function') return false;
        if (!(count > 0) || count > 40 || index < 0 || index > buf.lines.length) return false;
        if (terminal.hasSelection && terminal.hasSelection()) return false;
        const atBottom = buf.ydisp >= buf.ybase;
        const before = buf.lines.length;
        const blanks = [];
        for (let i = 0; i < count; i++) blanks.push(buf.getBlankLine(buf.getNullCell()));
        buf.lines.splice(index, 0, ...blanks);
        const grown = buf.lines.length - before; // less than count once the history is full
        const trimmed = count - grown;
        // Same bookkeeping the terminal does when a line scrolls into history.
        buf.ybase += grown;
        if (atBottom) buf.ydisp = buf.ybase;                                   // keep following the bottom
        else if (index <= buf.ydisp) buf.ydisp += grown;                       // room made above the view: view stays put
        else if (trimmed) buf.ydisp = Math.max(buf.ydisp - trimmed, 0);
        service._onScroll.fire(buf.ydisp);                                     // scrollbar + redraw
        terminal.refresh(0, terminal.rows - 1);
        return true;
      } catch (err) {
        console.warn('[cl-inline] could not make room for a picture:', err);
        return false;
      }
    }
    const MAX_THUMB_BYTES = 40 * 1024 * 1024;
    const imageInfo = new Map(); // url -> { state, ratio, height, waiters }

    function toFileUrl(filePath, version) {
      const parts = filePath.replace(/\\/g, '/').replace(/^\/+/, '').split('/');
      const url = 'file:///' + parts.map((part, i) => (i === 0 && /^[a-z]:$/i.test(part) ? part : encodeURIComponent(part))).join('/');
      return version ? url + '?v=' + version : url;
    }

    function imageSize(url, onReady, video) {
      let info = imageInfo.get(url);
      if (!info) {
        info = { state: 'loading', ratio: 1, height: 0, waiters: new Set() };
        imageInfo.set(url, info);
        if (imageInfo.size > 400) imageInfo.delete(imageInfo.keys().next().value);
        const done = (state) => {
          info.state = state;
          const waiters = [...info.waiters];
          info.waiters.clear();
          waiters.forEach((fn) => { try { fn(); } catch {} });
        };
        if (video) {
          const probe = document.createElement('video');
          const finish = (state) => { probe.onloadedmetadata = probe.onerror = null; probe.removeAttribute('src'); probe.load(); done(state); };
          probe.preload = 'metadata';
          probe.muted = true;
          probe.onloadedmetadata = () => {
            const ok = probe.videoWidth > 0 && probe.videoHeight > 0; // 0x0: audio only or a codec that cannot be shown
            if (ok) { info.ratio = probe.videoWidth / probe.videoHeight; info.height = probe.videoHeight; }
            finish(ok ? 'ok' : 'bad');
          };
          probe.onerror = () => finish('bad');
          probe.src = url;
        } else {
          const probe = new Image();
          probe.onload = () => {
            if (probe.naturalWidth && probe.naturalHeight) { info.ratio = probe.naturalWidth / probe.naturalHeight; info.height = probe.naturalHeight; }
            done('ok');
          };
          probe.onerror = () => done('bad');
          probe.src = url;
        }
      }
      if (info.state === 'loading' && onReady) info.waiters.add(onReady);
      return info;
    }

    let pop = null;
    function hidePop() { if (pop) { pop.remove(); pop = null; } }
    function showPop(url, x, y) {
      hidePop();
      pop = document.createElement('div');
      pop.className = 'cl-img-pop';
      const img = document.createElement('img');
      img.src = url;
      img.onerror = hidePop;
      pop.appendChild(img);
      pop.style.left = Math.max(8, Math.min(x + 16, window.innerWidth - 520)) + 'px';
      if (y > window.innerHeight / 2) pop.style.bottom = (window.innerHeight - y + 14) + 'px';
      else pop.style.top = (y + 22) + 'px';
      document.body.appendChild(pop);
    }

    function withImagePopover(options) {
      const show = options.showTooltip || (() => {});
      const hide = options.hideTooltip || (() => {});
      return {
        ...options,
        showTooltip(event, text) {
          show(event, text);
          const filePath = typeof text === 'string' ? text.replace(/:\d+(?::\d+)?$/, '') : '';
          if (ABSOLUTE.test(filePath) && IMAGE.test(filePath) && event) showPop(toFileUrl(filePath), event.clientX, event.clientY);
        },
        hideTooltip() { hide(); hidePop(); },
      };
    }

    function createInlineLayer(terminal, options) {
      const known = new Map(); // looked-up path -> { until, target } (target null: not a file)
      const pending = new Set();
      const thumbs = new Map(); // key -> element
      const subs = [];
      let layer = null, lines = null, frame = 0, disposed = false, resolving = false;
      let segments = [], lineSig = '', geo = null, clickHost = null;
      const roomMade = new Map(); // paragraph + picture -> { recent, total, at }: rows inserted for it while on screen
      let lastWrite = Date.now(), lastLength = 0, idleTimer = 0;

      const schedule = () => {
        if (disposed || frame) return;
        frame = requestAnimationFrame(() => { frame = 0; try { scan(); } catch (err) { console.warn('[cl-inline]', err); } });
      };

      async function flushResolve() {
        if (resolving || disposed) return;
        resolving = true;
        try {
          while (pending.size && !disposed) {
            const batch = [...pending].slice(0, 32);
            let targets = [];
            try { targets = (await options.resolve(batch)) || []; } catch { targets = []; }
            const now = Date.now();
            batch.forEach((reference, i) => {
              pending.delete(reference);
              const target = targets[i] && targets[i].filePath ? targets[i] : null;
              known.set(reference, { target, until: now + (target ? 20000 : 8000) });
            });
            if (known.size > 800) for (const key of [...known.keys()].slice(0, 300)) known.delete(key);
          }
        } finally { resolving = false; }
        schedule();
      }

      function lookup(reference) {
        const hit = known.get(reference);
        if (!hit || hit.until < Date.now()) {
          if (!pending.has(reference)) { pending.add(reference); Promise.resolve().then(flushResolve); }
        }
        return hit ? hit.target : null; // keep showing the last answer while it refreshes
      }

      function open(target) {
        hidePop();
        const session = options.getSession && options.getSession();
        if (!session) return;
        Promise.resolve(options.openFile(session.sessionId, target.filePath, target)).catch(() => {});
      }

      // Number of columns in use on a buffer row (text or a coloured background).
      function usedColumns(buffer, row, cell) {
        const line = buffer.getLine(row);
        if (!line) return 0;
        for (let x = line.length - 1; x >= 0; x--) {
          line.getCell(x, cell);
          const chars = cell.getChars();
          if ((chars && chars !== ' ') || !cell.isBgDefault()) return x + Math.max(1, cell.getWidth());
        }
        return 0;
      }

      // Links stop working when a full-screen program captures the mouse; this
      // keeps a plain click on an underlined path opening it in that case.
      function onCapturedClick(event) {
        if (event.button !== 0 || !geo || !layer || !terminal.modes || terminal.modes.mouseTrackingMode === 'none') return;
        if (event.target.closest && event.target.closest('.cl-thumb')) return;
        const rect = layer.getBoundingClientRect();
        const col = Math.floor((event.clientX - rect.left) / geo.cw) + 1;
        const row = geo.top + Math.floor((event.clientY - rect.top) / geo.ch);
        const hit = segments.find((s) => s.row === row && col >= s.x1 && col <= s.x2);
        if (hit) open(hit.target);
      }

      // Right-click on an underlined path: Relay Session Manager shows its file menu.
      function onPathContext(event) {
        if (!geo || !layer) return;
        const rect = layer.getBoundingClientRect();
        const col = Math.floor((event.clientX - rect.left) / geo.cw) + 1;
        const row = geo.top + Math.floor((event.clientY - rect.top) / geo.ch);
        const hit = segments.find((s) => s.row === row && col >= s.x1 && col <= s.x2);
        if (!hit) return;
        event.preventDefault(); event.stopPropagation();
        window.dispatchEvent(new CustomEvent('cl-path-menu', { detail: { path: hit.target.filePath, x: event.clientX, y: event.clientY } }));
      }

      function scan() {
        if (disposed) return;
        const host = terminal.element;
        const screen = host && host.querySelector('.xterm-screen');
        if (!screen || !screen.clientWidth || !screen.clientHeight) return;
        if (!layer || layer.parentNode !== screen) {
          if (layer) layer.remove();
          layer = document.createElement('div');
          layer.className = 'cl-inline-layer';
          lines = document.createElement('div');
          layer.appendChild(lines);
          screen.appendChild(layer);
          thumbs.clear();
          lineSig = '';
        }
        if (clickHost !== host) {
          if (clickHost) { clickHost.removeEventListener('click', onCapturedClick, true); clickHost.removeEventListener('contextmenu', onPathContext, true); }
          clickHost = host;
          host.addEventListener('click', onCapturedClick, true);
          host.addEventListener('contextmenu', onPathContext, true);
        }

        const buffer = terminal.buffer.active;
        const cols = terminal.cols, rows = terminal.rows, top = buffer.viewportY;
        const cw = screen.clientWidth / cols, ch = screen.clientHeight / rows;
        geo = { cw, ch, top };
        const session = options.getSession && options.getSession();
        const root = session && typeof session.projectPath === 'string' && ABSOLUTE.test(session.projectPath) ? session.projectPath : '';
        const first = Math.max(0, top - (BIG_ROWS + BLOCK_ROWS + 4));
        const last = Math.min(buffer.length, top + rows) - 1;

        // 1. every reference in view that points at an existing file
        const found = [];
        for (let row = first; row <= last;) {
          const line = buffer.getLine(row);
          if (!line || !/[\\/.]/.test(line.translateToString(true))) { row++; continue; }
          const context = TFL.logicalLine(terminal, row + 1);
          if (!context || !context.positions.length) { row++; continue; }
          const references = TFL.findFileReferences(context.text).map((m) => ({ start: m.start, end: m.end, path: m.reference }));
          if (root) for (const m of relativeReferences(context.text)) references.push({ start: m.start, end: m.end, path: joinPath(root, m.reference) });
          for (const m of references) {
            const target = lookup(m.path);
            const a = context.positions[m.start], b = context.positions[m.end - 1];
            if (target && a && b) found.push({ target, start: a.start, end: b.end });
          }
          for (const options of spacedMatches(terminal, context)) {
            let hit = null;
            for (const option of options) { // ask about every ending; keep the longest that is a file
              const target = lookup(option.path);
              if (target && !hit) hit = { target, start: option.start, end: option.end, spans: option.spans };
            }
            if (!hit) continue;
            for (let i = found.length - 1; i >= 0; i--) { // a shorter match inside it is the same mention
              const f = found[i];
              if (!f.spans && before(hit.start, f.start) && before(f.end, hit.end)) found.splice(i, 1);
            }
            found.push(hit);
          }
          row = Math.max(row, context.positions[context.positions.length - 1].end.y - 1) + 1;
        }

        // 2. permanent underlines
        segments = [];
        for (const f of found) {
          if (f.spans) {
            for (const s of f.spans) if (s.y - 1 >= top && s.y - 1 < top + rows) segments.push({ row: s.y - 1, x1: s.x1, x2: s.x2, target: f.target });
            continue;
          }
          for (let y = f.start.y; y <= f.end.y; y++) {
            const row = y - 1;
            if (row < top || row >= top + rows) continue;
            segments.push({ row, x1: y === f.start.y ? f.start.x : 1, x2: y === f.end.y ? f.end.x : cols, target: f.target });
          }
        }
        const sig = cw + '|' + ch + '|' + top + '|' + segments.map((s) => s.row + ':' + s.x1 + '-' + s.x2).join(',');
        if (sig !== lineSig) {
          lineSig = sig;
          const fragment = document.createDocumentFragment();
          for (const s of segments) {
            const mark = document.createElement('div');
            mark.className = 'cl-file-ul';
            mark.style.cssText = 'left:' + (s.x1 - 1) * cw + 'px;top:' + (s.row - top) * ch + 'px;width:' + (s.x2 - s.x1 + 1) * cw + 'px;height:' + ch + 'px';
            fragment.appendChild(mark);
          }
          lines.replaceChildren(fragment);
        }

        // 3. pictures. Preferred: big, under the paragraph that mentions them, in
        //    real blank rows. Fallback: a small thumbnail in the empty space to the
        //    right of the line, until it is safe to make room.
        const cell = buffer.getNullCell();
        const used = new Map();
        const usedAt = (row) => {
          if (!used.has(row)) used.set(row, usedColumns(buffer, row, cell));
          return used.get(row);
        };
        const isBlank = (row) => row >= buffer.length || usedAt(row) === 0;
        const textAt = (row) => { const l = buffer.getLine(row); return l ? l.translateToString(true) : ''; };
        if (buffer.length < lastLength) roomMade.clear(); // the screen was cleared and reprinted
        lastLength = buffer.length;

        const cursorRow = buffer.baseY + buffer.cursorY;
        const idle = Date.now() - lastWrite >= IDLE_MS;
        const diag = { at: Date.now(), type: buffer.type, baseY: buffer.baseY, cursorRow, rows, cols, length: buffer.length, top, sinceWrite: Date.now() - lastWrite, found: found.length, groups: [] };
        try { (window.__clDiag = window.__clDiag || {})[(session && session.sessionId) || 'terminal'] = diag; } catch {}
        const canMakeRoom = (index) => {
          if (buffer.type !== 'normal') { diag.why = 'screen: ' + buffer.type; return false; }
          if (index <= buffer.baseY) return true;            // history: the program cannot reach it
          if (!idle || index > cursorRow) { diag.why = !idle ? 'busy' : 'below cursor'; return false; } // on screen: only while the program waits
          if (index <= cursorRow - SAFE_MARGIN) return true;
          // Claude Code / Codex waiting for input: a full-width rule tops the input box.
          let rule = -1;
          for (let r = cursorRow - 1; r >= Math.max(buffer.baseY, cursorRow - 10); r--) {
            const text = textAt(r).trim();
            // The rule may carry the session's name near its right end ("\u2500\u2500\u2500\u2500 My session \u2500").
            const drawn = text.replace(/[^\u2500\u2501\u2550\u254c\u254d-]/g, '').length;
            if (drawn >= cols * 0.5 && /^[\u2500\u2501\u2550\u254c\u254d-]{8,}/.test(text) && text.length - drawn <= 80) rule = r;
          }
          if (!(rule >= 0 && index <= rule - 1)) diag.why = rule < 0 ? 'no rule' : 'under rule';
          return rule >= 0 && index <= rule - 1;
        };

        const images = [];
        for (const f of found) {
          const target = f.target;
          const video = VIDEO.test(target.filePath);
          if (!video && (!IMAGE.test(target.filePath) || target.size > MAX_THUMB_BYTES)) continue;
          const url = toFileUrl(target.filePath, target.mtimeMs ? Math.round(target.mtimeMs) : 0);
          const info = imageSize(url, schedule, video);
          if (info.state !== 'ok') continue;
          const nth = images.filter((other) => other.url === url).length;
          images.push({ target, url, info, video, key: url + '#' + nth, anchor: f.end.y - 1, big: false });
        }

        const groups = new Map(); // last row of the paragraph -> pictures mentioned in it
        for (const image of images) {
          let end = -1;
          for (let i = 1; i <= BLOCK_ROWS && end < 0; i++) if (isBlank(image.anchor + i)) end = image.anchor + i - 1;
          if (end < 0) continue; // a long listing or log: no room is made inside those
          let group = groups.get(end);
          if (!group) { group = { end, items: [], urls: new Set(), all: [] }; groups.set(end, group); }
          group.all.push(image);
          if (!group.urls.has(image.url)) { group.urls.add(image.url); group.items.push(image); }
        }

        const wanted = new Map();
        let madeRoom = false;
        for (const group of [...groups.values()].sort((a, b) => a.end - b.end)) {
          if (group.items.length > MAX_STRIP) continue;
          const lead = textAt(group.items[0].anchor);
          let indent = lead.length - lead.trimStart().length;
          if (/^[^\w\s\\/.~:]\s/.test(lead.slice(indent))) indent += 2; // bullet: line up with the text
          const available = (cols - indent - 1) * cw;
          const gap = cw;
          const sizeAt = (rowsTall) => {
            const height = rowsTall * ch - 6;
            const boxes = group.items.map((image) => {
              const h = image.info.height ? Math.min(height, image.info.height) : height;
              return { image, width: h * image.info.ratio, height: h };
            });
            return { boxes, total: boxes.reduce((sum, b) => sum + b.width, 0) + gap * (boxes.length - 1) };
          };
          const natural = Math.max(...group.items.map((image) => (image.info.height ? Math.ceil((image.info.height + 6) / ch) : BIG_ROWS)));
          let rowsTall = Math.max(2, Math.min(BIG_ROWS, natural));
          let layout = sizeAt(rowsTall);
          while (rowsTall > 2 && layout.total > available) { rowsTall--; layout = sizeAt(rowsTall); }
          if (layout.total > available) continue;

          const need = rowsTall + 1; // the picture rows plus one empty row before the next text
          let blank = 0;
          while (blank < need && isBlank(group.end + 1 + blank)) blank++;
          if (blank < need) {
            const index = group.end + 1;
            const id = textAt(group.end) + '|' + group.items.map((image) => image.url).join('|');
            // Rows in the history are never redrawn by the program, so room there always
            // holds. Rows still on screen can be repainted (a resize, a full redraw), which
            // wipes the room: try again a couple of times, but never fight a program that
            // keeps repainting. The same line printed again later is a new mention, so the
            // count only holds for a short while; a lifetime cap stops slow loops.
            const inHistory = index <= buffer.baseY;
            let record = roomMade.get(id);
            const now = Date.now();
            if (record && now - record.at > 20000) record.recent = 0;
            // A repaint puts the line back within the rows that were opened for it. The
            // same line further down is a new mention of the file: start counting afresh.
            if (record && group.end > record.row + record.rows + 1) { record.recent = 0; record.total = 0; }
            const allowed = inHistory || !record || (record.recent < 2 && record.total < 6);
            diag.groups.push({ end: group.end, blank, need, inHistory, allowed, record: record && { recent: record.recent, total: record.total } });
            if (!madeRoom && allowed && canMakeRoom(index) && insertBlankRows(terminal, index, need - blank)) {
              madeRoom = true;
              if (!inHistory) {
                if (!record) { record = { recent: 0, total: 0, at: 0, row: 0, rows: 0 }; roomMade.set(id, record); }
                record.recent++; record.total++; record.at = now; record.row = group.end; record.rows = need;
                if (roomMade.size > 500) roomMade.delete(roomMade.keys().next().value);
              }
              group.all.forEach((image) => { image.big = true; }); // placed on the next pass
            }
            continue;
          }
          if (cursorRow > group.end && cursorRow <= group.end + need) continue; // never cover the input line
          let left = indent * cw;
          layout.boxes.forEach((box) => {
            wanted.set(box.image.key, {
              big: true, url: box.image.url, target: box.image.target, video: box.image.video,
              style: 'left:' + left + 'px;top:' + ((group.end + 1 - top) * ch + 3) + 'px;width:' + box.width + 'px;height:' + box.height + 'px',
            });
            left += box.width + gap;
          });
          group.all.forEach((image) => { image.big = true; });
        }
        if (madeRoom) schedule();

        const placed = [];
        for (const image of images) {
          if (image.big) continue;
          const anchor = image.anchor;
          // Images listed close together line up as one strip instead of a staircase.
          const neighbour = placed.find((p) => p.r1 <= anchor && anchor < p.r2);
          const row = neighbour ? neighbour.r1 : anchor;
          const key = image.key;
          if (wanted.has(key)) continue;
          const info = image.info;
          const tallest = Math.max(1, Math.min(MAX_THUMB_ROWS, info.height ? Math.ceil(info.height / ch) : MAX_THUMB_ROWS));
          let box = null;
          for (let h = tallest; h >= 1 && !box; h--) {
            const width = h * ch * info.ratio;
            const w = Math.max(1, Math.ceil(width / cw));
            let c = 0;
            for (let r = row; r < row + h; r++) c = Math.max(c, usedAt(r));
            c += 2;
            for (let moved = true; moved;) {
              moved = false;
              for (const p of placed) {
                if (p.r1 < row + h && p.r2 > row && p.c1 < c + w + 1 && p.c2 + 1 > c) { c = p.c2 + 1; moved = true; }
              }
            }
            if (c + w <= cols) box = { r1: row, r2: row + h, c1: c, c2: c + w, width, height: h * ch };
          }
          if (!box) continue;
          placed.push(box);
          wanted.set(key, {
            big: false, url: image.url, target: image.target, video: image.video,
            style: 'left:' + box.c1 * cw + 'px;top:' + (box.r1 - top) * ch + 'px;width:' + box.width + 'px;height:' + box.height + 'px',
          });
        }
        for (const [key, element] of thumbs) {
          if (!wanted.has(key)) { element.remove(); thumbs.delete(key); }
        }
        for (const [key, want] of wanted) {
          let element = thumbs.get(key);
          if (!element) {
            element = document.createElement('div');
            element.className = 'cl-thumb';
            if (want.video) {
              element.classList.add('cl-video');
              const player = document.createElement('video');
              player.preload = 'metadata';
              player.playsInline = true;
              player.tabIndex = -1;
              player.src = want.url + '#t=0.1'; // show a frame instead of a black box before playing
              element.appendChild(player);
              const expand = document.createElement('button');
              expand.type = 'button';
              expand.className = 'cl-video-open';
              expand.title = 'Open in the preview panel';
              expand.textContent = '\u2197';
              expand.addEventListener('click', (event) => {
                event.stopPropagation();
                player.pause();
                if (element._clTarget) open(element._clTarget);
              });
              element.appendChild(expand);
              player.addEventListener('dblclick', (event) => { event.stopPropagation(); try { player.requestFullscreen(); } catch {} });
            } else {
              const img = document.createElement('img');
              img.src = want.url;
              img.alt = '';
              img.draggable = false;
              element.appendChild(img);
            }
            element.addEventListener('mousedown', (event) => event.stopPropagation());
            element.addEventListener('mouseup', (event) => {
              event.stopPropagation();
              // The player's own controls take the click; typing must keep going to the terminal.
              if (element._clVideo) setTimeout(() => { try { terminal.focus(); } catch {} }, 0);
            });
            element.addEventListener('click', (event) => {
              event.stopPropagation();
              if (element._clVideo && element._clBig) return; // big player: play/pause/seek in place
              if (element._clTarget) open(element._clTarget);
            });
            element.addEventListener('mouseenter', () => {
              if (element._clVideo) return;
              const rect = element.getBoundingClientRect();
              if (rect.height < 150) showPop(element._clUrl, rect.right, rect.top + rect.height / 2);
            });
            element.addEventListener('mouseleave', hidePop);
            layer.appendChild(element);
            thumbs.set(key, element);
          }
          element._clTarget = want.target;
          element.dataset.path = want.target.filePath;   // right-click: Play / Show in File Explorer / Copy path
          element._clUrl = want.url;
          element.title = want.target.filePath;
          element._clVideo = !!want.video;
          element._clBig = !!want.big;
          if (want.video) {
            const player = element.querySelector('video');
            if (player && player.controls !== want.big) player.controls = want.big; // small thumbnail: a still frame only
          }
          element.classList.toggle('cl-big', want.big);
          if (element._clStyle !== want.style) { element._clStyle = want.style; element.style.cssText = want.style; }
        }
      }

      subs.push(terminal.onRender(schedule), terminal.onScroll(schedule), terminal.onResize(schedule));
      if (typeof terminal.onSelectionChange === 'function') subs.push(terminal.onSelectionChange(schedule)); // room is not made while text is selected
      // A program that clears the screen and prints everything again (Claude Code does
      // this on every resize) starts from a clean slate: forget what was opened before.
      const resetRoom = () => { roomMade.clear(); };
      subs.push(terminal.onResize(resetRoom));
      try {
        if (terminal.parser && typeof terminal.parser.registerCsiHandler === 'function') {
          subs.push(terminal.parser.registerCsiHandler({ final: 'J' }, (params) => {
            const mode = params && params[0];
            if (mode === 2 || mode === 3) resetRoom();
            return false; // let the terminal handle the clear as usual
          }));
        }
      } catch {}
      if (typeof terminal.onWriteParsed === 'function') {
        subs.push(terminal.onWriteParsed(() => {
          lastWrite = Date.now();
          clearTimeout(idleTimer);
          idleTimer = setTimeout(schedule, IDLE_MS + 60); // look again once the program has gone quiet
        }));
      }
      idleTimer = setTimeout(schedule, IDLE_MS + 60);
      schedule();

      return {
        dispose() {
          disposed = true;
          if (frame) cancelAnimationFrame(frame);
          clearTimeout(idleTimer);
          subs.forEach((s) => { try { s.dispose(); } catch {} });
          if (clickHost) { clickHost.removeEventListener('click', onCapturedClick, true); clickHost.removeEventListener('contextmenu', onPathContext, true); }
          if (layer) layer.remove();
          thumbs.clear();
          hidePop();
        },
      };
    }

    TFL.createFileLinkProvider = function (terminal, original) {
      const options = withImagePopover(original);
      const base = create0.call(this, terminal, options);
      const cache = new Map();
      let disposed = false;
      let inline = null;
      try {
        if (typeof TFL.findFileReferences === 'function') inline = createInlineLayer(terminal, options);
      } catch (err) { console.warn('[cl-inline]', err); }

      async function relativeLinks(y) {
        const session = options.getSession && options.getSession();
        const root = session && typeof session.projectPath === 'string' ? session.projectPath : '';
        if (!root || !ABSOLUTE.test(root)) return [];
        const context = TFL.logicalLine(terminal, y);
        if (!context) return [];
        const matches = relativeReferences(context.text).filter((m) =>
          context.positions[m.start]?.start.y <= y && context.positions[m.end - 1]?.end.y >= y);
        if (!matches.length) return [];
        const absolute = matches.map((m) => joinPath(root, m.reference));
        const key = absolute.join('\n');
        let cached = cache.get(key);
        if (!cached || cached.until < Date.now()) {
          cached = { until: Date.now() + 1500, promise: Promise.resolve().then(() => options.resolve(absolute)).catch(() => []) };
          cache.set(key, cached);
          if (cache.size > 128) cache.delete(cache.keys().next().value);
        }
        const targets = await cached.promise;
        const current = TFL.logicalLine(terminal, y);
        if (disposed || !current || current.text !== context.text || current.first !== context.first || current.cols !== context.cols) return [];
        const hide = options.hideTooltip || (() => {});
        return matches.flatMap((m, index) => {
          const target = targets && targets[index];
          if (!target || !target.filePath) return [];
          return [{
            text: m.reference,
            range: { start: context.positions[m.start].start, end: context.positions[m.end - 1].end },
            filePath: target.filePath,
            activate: () => { hide(); return options.openFile(options.getSession().sessionId, target.filePath, target); },
            hover: (event) => options.showTooltip && options.showTooltip(event, TFL.formatTarget ? TFL.formatTarget(target) : target.filePath),
            leave: hide,
            dispose: hide,
          }];
        });
      }

      async function spacedLinks(y) {
        const matches = [];
        for (let at = y, back = 0; at >= 1 && back < 3; back++) { // the path may start up to two lines above
          const head = TFL.logicalLine(terminal, at);
          if (!head) break;
          for (const options of spacedMatches(terminal, head)) {
            const here = options.filter((o) => o.spans.some((s) => s.y === y));
            if (here.length) matches.push(here);
          }
          at = head.first;
        }
        if (!matches.length) return [];
        const paths = [...new Set(matches.flat().map((o) => o.path))].slice(0, 32);
        const key = 'spaced\n' + paths.join('\n');
        let cached = cache.get(key);
        if (!cached || cached.until < Date.now()) {
          cached = { until: Date.now() + 1500, promise: Promise.resolve().then(() => options.resolve(paths)).catch(() => []) };
          cache.set(key, cached);
          if (cache.size > 128) cache.delete(cache.keys().next().value);
        }
        const targets = await cached.promise;
        if (disposed) return [];
        const hide = options.hideTooltip || (() => {});
        const links = [];
        for (const choices of matches) {
          const option = choices.find((o) => { const t = targets && targets[paths.indexOf(o.path)]; return t && t.filePath; });
          if (!option) continue;
          const target = targets[paths.indexOf(option.path)];
          links.push({
            text: option.path,
            range: { start: option.start, end: option.end },
            filePath: target.filePath,
            activate: () => { hide(); return options.openFile(options.getSession().sessionId, target.filePath, target); },
            hover: (event) => options.showTooltip && options.showTooltip(event, TFL.formatTarget ? TFL.formatTarget(target) : target.filePath),
            leave: hide,
            dispose: hide,
          });
        }
        return links;
      }

      // Every link: only a left click opens it (xterm activates on any button's
      // release), and the one under the mouse is kept for the right-click menu.
      let hovered = null;
      const guard = (link) => ({
        ...link,
        activate: (event, text) => { if (event && event.button) return; return link.activate(event, text); },
        hover: (event, text) => { hovered = link; return link.hover && link.hover(event, text); },
        leave: (event, text) => { if (hovered === link) hovered = null; return link.leave && link.leave(event, text); },
      });
      return {
        hoveredTarget: () => (hovered && hovered.filePath ? { filePath: hovered.filePath } : null),
        dispose() { disposed = true; hovered = null; cache.clear(); if (inline) inline.dispose(); base.dispose(); },
        provideLinks(y, callback) {
          base.provideLinks(y, async (links) => {
            let extra = [];
            try { if (!disposed) extra = await relativeLinks(y); } catch { extra = []; }
            try { if (!disposed) extra = extra.concat(await spacedLinks(y)); } catch {}
            callback([...(links || []), ...extra].map(guard));
          });
        },
      };
    };
  }
})();
