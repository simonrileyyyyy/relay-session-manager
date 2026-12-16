// claude-theme-patch: log uncaught main-process errors instead of stacking error dialogs
(function clCrashGuard() {
  const seen = new Map();
  const note = (kind, err) => {
    const msg = (err && (err.stack || err.message)) || String(err);
    const key = msg.split('\n')[0]; const n = (seen.get(key) || 0) + 1; seen.set(key, n);
    if (n <= 3 || n % 100 === 0) { try { console.error('[' + kind + '] ' + (n > 1 ? '(x' + n + ') ' : '') + msg); } catch {} }
  };
  process.on('uncaughtException', (err) => note('uncaught', err));
  process.on('unhandledRejection', (err) => note('unhandled-rejection', err));
})();
// claude-theme-patch: no crash dialog when a watched file or folder disappears
(function clWatchGuard() {
  const fsModule = require('fs');
  const watch = fsModule.watch;
  fsModule.watch = function (...args) {
    const watcher = watch.apply(this, args);
    watcher.on('error', (err) => {
      try { console.warn('[watch] ' + String(args[0]) + ': ' + (err && err.message)); } catch {}
    });
    return watcher;
  };
})();
const { app, BrowserWindow, clipboard, dialog, ipcMain, Menu, protocol, screen, shell } = require('electron');
const path = require('path');
const fs = require('fs');
const os = require('os');
const pty = require('node-pty');
const log = require('electron-log');
// getFolderIndexMtimeMs moved to session-cache.js
const { startMcpServer, shutdownMcpServer, shutdownAll: shutdownAllMcp, resolvePendingDiff, rekeyMcpServer } = require('./mcp-bridge');
const { fetchAndTransformUsage } = require('./claude-auth');
const { runStatsCommand, refreshStatsCache } = require('./stats-refresh');
const { readHead } = require('./jsonl-scan');
const codexAuth = require('./codex-auth');

// RELAY_DATA_DIR isolates a dev/test instance from the installed app:
// db.js puts relay.db under it, and pointing userData there gives the
// instance its own single-instance lock (requestSingleInstanceLock keys on
// userData), so both can run side by side.
if (process.env.RELAY_DATA_DIR) {
  app.setPath('userData', path.resolve(process.env.RELAY_DATA_DIR, 'electron'));
}

log.transports.file.level = app.isPackaged ? 'info' : 'debug';
log.transports.console.level = app.isPackaged ? 'info' : 'debug';

try { require('electron-reloader')(module, { watchRenderer: true }); } catch {};

// Clean env for child processes — strips Electron internals that cause nested
// Electron apps (or node-pty inside them) to malfunction, and pins a UTF-8
// LC_CTYPE when the launch environment has no locale. See pty-env.js.
const { buildPtyEnv } = require('./pty-env');
const cleanPtyEnv = buildPtyEnv(process.env);
const { shouldStartFresh, shouldBlockArchivedSession } = require('./session-launch');
const { createTerminalActivity } = require('./terminal-activity');

// Shell profiles → shell-profiles.js
const { getShellProfiles, resolveShell, isWslShell, windowsToWslPath, shellArgs, quoteArgvForShell } = require('./shell-profiles');
const { encodeProjectPath } = require('./encode-project-path');
const { resolveEffectiveSettings } = require('./resolve-effective-settings');
const { listProjectDirectory, readProjectFile, readPreviewFile, openFileExternally } = require('./project-files');
const { manageProjectEntry } = require('./file-management');
const { resolveTerminalFiles } = require('./terminal-file-links');
const { PREVIEW_SCHEME, PREVIEW_SCHEMES, handlePreviewAssetRequest } = require('./preview-assets');
protocol.registerSchemesAsPrivileged(PREVIEW_SCHEMES);
const { lastAssistantMessage } = require('./session-preview');


// --- Auto-updater (only in packaged builds) ---
let autoUpdater = null;
if (app.isPackaged || process.env.FORCE_UPDATER) {
  autoUpdater = require('electron-updater').autoUpdater;
  autoUpdater.logger = log;
  autoUpdater.autoDownload = true;
  autoUpdater.autoInstallOnAppQuit = true;
  if (!app.isPackaged) autoUpdater.forceDevUpdateConfig = true;

  function sendUpdaterEvent(type, data) {
    log.info(`[updater] ${type}`, data || '');
    if (mainWindow && !mainWindow.isDestroyed()) {
      mainWindow.webContents.send('updater-event', type, data);
    }
  }
  autoUpdater.on('checking-for-update', () => sendUpdaterEvent('checking'));
  autoUpdater.on('update-available', (info) => sendUpdaterEvent('update-available', info));
  autoUpdater.on('update-not-available', (info) => sendUpdaterEvent('update-not-available', info));
  autoUpdater.on('download-progress', (progress) => sendUpdaterEvent('download-progress', progress));
  autoUpdater.on('update-downloaded', (info) => sendUpdaterEvent('update-downloaded', info));
  autoUpdater.on('error', (err) => {
    log.error('[updater] Error:', err?.message || String(err));
    if (mainWindow && !mainWindow.isDestroyed()) {
      mainWindow.webContents.send('updater-event', 'error', { message: err?.message || String(err) });
    }
  });
}
const {
  getMeta, getAllMeta, toggleStar, setName, setArchived,
  isCachePopulated, getAllCached, getCachedByFolder, getCachedSession, upsertCachedSessions,
  updateCachedAiTitle,
  deleteCachedSession, deleteCachedFolder,
  getAllFolderMeta, setFolderMeta,
  upsertSearchEntries, updateSearchTitle, deleteSearchSession, deleteSearchFolder, deleteSearchType,
  searchByType, isSearchIndexPopulated, searchFtsRecreated,
  getSetting, setSetting, deleteSetting,
  copySessionAssignment, moveSessionAssignment, rekeyPlanLinks,
  closeDb,
} = require('./db');
const dbModule = require('./db');

const { getHarness, DEFAULT_HARNESS, transcriptPath, availableHarnesses, allHarnesses, progressBusyState,
        harnessForFolder: getHarnessForFolder } = require('./harnesses');
const claudeHarness = getHarness(DEFAULT_HARNESS);
const harnessIo = require('./harnesses/io');
const PROJECTS_DIR = claudeHarness.sessionsRoot();
const PLANS_DIR = path.join(os.homedir(), '.claude', 'plans');
const CLAUDE_DIR = path.join(os.homedir(), '.claude');
const STATS_CACHE_PATH = path.join(CLAUDE_DIR, 'stats-cache.json');
const MAX_BUFFER_SIZE = 256 * 1024;

// Active PTY sessions
const activeSessions = new Map();
let mainWindow = null;
let appIsQuitting = false;

function createWindow() {
  // Restore saved window bounds
  const savedBounds = getSetting('global')?.windowBounds;
  let bounds = { width: 1400, height: 900 };

  let restorePosition = null;
  if (savedBounds && savedBounds.width && savedBounds.height) {
    bounds.width = savedBounds.width;
    bounds.height = savedBounds.height;

    // Only restore position if it's on a visible display
    if (savedBounds.x != null && savedBounds.y != null) {
      const displays = screen.getAllDisplays();
      const onScreen = displays.some(d => {
        const b = d.bounds;
        return savedBounds.x >= b.x - 100 && savedBounds.x < b.x + b.width &&
               savedBounds.y >= b.y - 100 && savedBounds.y < b.y + b.height;
      });
      if (onScreen) {
        restorePosition = { x: savedBounds.x, y: savedBounds.y };
      }
    }
  }

  mainWindow = new BrowserWindow({
    ...bounds,
    backgroundColor: '#0b0c0e',
    ...(process.platform === 'win32' ? { titleBarStyle: 'hidden', titleBarOverlay: { color: '#0b0c0e', symbolColor: '#ffffff', height: 46 } } : {}),
    minWidth: 800,
    minHeight: 500,
    autoHideMenuBar: process.platform === 'linux', // Relay draws its own header
    title: 'Relay Session Manager',
    icon: path.join(__dirname, '..', 'build', 'icon.png'),
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      nodeIntegration: false,
      nodeIntegrationInSubFrames: false,
      contextIsolation: true,
    },
  });

  // Set position after creation to prevent macOS from clamping size
  if (restorePosition) {
    mainWindow.setBounds({ ...restorePosition, width: bounds.width, height: bounds.height });
  }

  // Opens maximized unless it was last closed at a normal size
  if (getSetting('global')?.windowMaximized !== false) mainWindow.maximize();

  mainWindow.loadFile(path.join(__dirname, '..', 'public', 'index.html'));

  // Open external links in the system browser instead of a child BrowserWindow
  mainWindow.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:\/\//i.test(url)) shell.openExternal(url).catch(() => {});
    return { action: 'deny' };
  });
  mainWindow.webContents.on('will-navigate', (event, url) => {
    if (url !== mainWindow.webContents.getURL()) {
      event.preventDefault();
      if (/^https?:\/\//i.test(url)) shell.openExternal(url).catch(() => {});
    }
  });
  // Override window.open so xterm WebLinksAddon's default handler (which does
  // window.open() then sets location.href) routes through our IPC instead of
  // creating a child BrowserWindow.
  mainWindow.webContents.on('did-finish-load', () => {
    mainWindow.webContents.executeJavaScript(`
      window.open = function(url) {
        if (url && /^https?:\\/\\//i.test(url)) { window.api.openExternal(url); return null; }
        const proxy = {};
        Object.defineProperty(proxy, 'location', { get() {
          const loc = {};
          Object.defineProperty(loc, 'href', {
            set(u) { if (/^https?:\\/\\//i.test(u)) window.api.openExternal(u); }
          });
          return loc;
        }});
        return proxy;
      };
      void 0;
    `);
  });

  // Prevent Cmd+R / Ctrl+Shift+R from reloading the page (Chromium built-in).
  // Ctrl+R alone on macOS is NOT a reload shortcut and must pass through to xterm
  // for reverse-i-search.
  mainWindow.webContents.on('before-input-event', (event, input) => {
    if (input.type !== 'keyDown') return;
    const key = input.key.toLowerCase();
    if (key === 'r' && input.meta) event.preventDefault();
    if (key === 'r' && input.control && input.shift) event.preventDefault();
  });

  // Save window bounds on move/resize (debounced)
  let boundsTimer = null;
  const saveBounds = () => {
    if (boundsTimer) clearTimeout(boundsTimer);
    boundsTimer = setTimeout(() => {
      if (!mainWindow || mainWindow.isDestroyed() || mainWindow.isMinimized()) return;
      const global = getSetting('global') || {};
      global.windowMaximized = mainWindow.isMaximized();
      // keep the normal-size bounds while maximized, so un-maximizing goes back to them
      if (!global.windowMaximized) { const b = mainWindow.getBounds(); global.windowBounds = { x: b.x, y: b.y, width: b.width, height: b.height }; }
      setSetting('global', global);
    }, 500);
  };
  mainWindow.on('resize', saveBounds);
  mainWindow.on('maximize', saveBounds);
  mainWindow.on('unmaximize', saveBounds);
  mainWindow.on('move', saveBounds);

  // Also save immediately before close (debounce may not have flushed)
  mainWindow.on('close', () => {
    if (boundsTimer) clearTimeout(boundsTimer);
    if (!mainWindow.isMinimized()) {
      const global = getSetting('global') || {};
      global.windowMaximized = mainWindow.isMaximized();
      if (!global.windowMaximized) { const b = mainWindow.getBounds(); global.windowBounds = { x: b.x, y: b.y, width: b.width, height: b.height }; }
      setSetting('global', global);
    }
  });

  mainWindow.on('closed', () => {
    // On macOS the app stays alive in the dock after the last window closes.
    // Kill all running PTY processes so orphaned `claude` processes don't
    // accumulate in the background with no way for the user to interact.
    for (const [id, session] of activeSessions) {
      if (!session.exited) {
        try { session.pty.kill(); } catch {}
      }
      activeSessions.delete(id);
    }
    mainWindow = null;
  });
}

function buildMenu() {
  const template = [
    {
      label: app.name,
      submenu: [
        { role: 'about' },
        { type: 'separator' },
        // Relay's own Settings sheet (the page also handles Cmd/Ctrl+, itself)
        { label: 'Settings…', click: () => { mainWindow?.webContents.executeJavaScript("document.getElementById('sm-gear2')?.click()").catch(() => {}); } },
        { type: 'separator' },
        { role: 'hide' },
        { role: 'hideOthers' },
        { role: 'unhide' },
        { type: 'separator' },
        { role: 'quit' },
      ],
    },
    {
      label: 'Edit',
      submenu: [
        { role: 'undo' },
        { role: 'redo' },
        { type: 'separator' },
        { role: 'cut' },
        { role: 'copy' },
        { role: 'paste' },
        { role: 'selectAll' },
      ],
    },
    {
      label: 'View',
      submenu: [
        // Developer tools only in development, not in the installed app
        ...(app.isPackaged ? [] : [{ role: 'toggleDevTools' }, { type: 'separator' }]),
        { role: 'resetZoom' },
        { role: 'zoomIn' },
        { role: 'zoomOut' },
        { type: 'separator' },
        { role: 'togglefullscreen' },
      ],
    },
    { role: 'windowMenu' },
  ];
  Menu.setApplicationMenu(Menu.buildFromTemplate(template));
}

// --- Session cache helpers ---

const { deriveProjectPath } = claudeHarness;

// Session cache → session-cache.js
const sessionCache = require('./session-cache');
const { SessionIndexer } = require('./session-indexer');
const sessionIndexer = new SessionIndexer({
  projectsDir: PROJECTS_DIR,
  onStatus: (text, type) => sessionCache.sendStatus(text, type),
  onChanged: () => sessionCache.notifyRendererProjectsChanged('sessions'),
  onError: err => log.error('[indexer]', err),
});
sessionCache.init({
  indexer: sessionIndexer,
  PROJECTS_DIR,
  activeSessions,
  getMainWindow: () => mainWindow,
  log,
  db: {
    deleteCachedFolder, getCachedByFolder, getCachedSession, upsertCachedSessions, deleteCachedSession,
    deleteSearchFolder, deleteSearchSession, upsertSearchEntries,
    setFolderMeta, getAllFolderMeta, getAllMeta, getAllCached, getSetting, setSetting, getMeta, setName,
    updateCachedAiTitle, updateSearchTitle,
  },
});
const { refreshFolder, reconcileCacheFromFilesystem, buildProjectsFromCache,
        notifyRendererProjectsChanged, sendStatus, populateCacheViaWorker,
        refreshHarnessTitles, initializeHiddenProjectTimestamps } = sessionCache;

// --- Projects (a piece of work with a folder on disk) ---
const projects = require('./projects');
projects.init({
  db: dbModule,
  log,
  buildProjectsFromCache,
  notifyRendererProjectsChanged,
  isHarnessId: (id) => allHarnesses().some(h => h.id === id),
  plansDir: PLANS_DIR,
});
// Projects with an attached folder start their sessions in it (see projects.js).
projects.migrateDefaultStart(!!dbModule.getSetting('migrated:defaultStart'), () => dbModule.setSetting('migrated:defaultStart', true));
// An upgrade can change the working rules in the brief. Bring every project's
// managed blocks up to date once at startup; unchanged files are not written.
projects.syncAllProjectBriefs().catch(err => log.error('[projects] brief sync failed:', err?.message || String(err)));
// Watch every project's plan-tracker.md and todos.md so a tick made by a
// session is credited to it and the page refreshes.
projects.initPlanWatch({
  activeSessions,
  send: (channel, ...args) => {
    if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send(channel, ...args);
  },
});

// --- IPC: browse-folder ---
ipcMain.handle('browse-folder', async () => {
  const result = await dialog.showOpenDialog(mainWindow, {
    properties: ['openDirectory', 'createDirectory'],
    title: 'Choose a folder',
  });
  if (result.canceled || !result.filePaths.length) return null;
  return result.filePaths[0];
});

// --- IPC: add-project ---
ipcMain.handle('add-project', async (_event, projectPath) => {
  try {
    // Validate the path exists and is a directory
    const stat = fs.statSync(projectPath);
    if (!stat.isDirectory()) return { error: 'Path is not a directory' };

    // Unhide if previously hidden
    const global = getSetting('global') || {};
    if (global.hiddenProjects && global.hiddenProjects.includes(projectPath)) {
      global.hiddenProjects = global.hiddenProjects.filter(p => p !== projectPath);
      if (global.hiddenProjectTimestamps) {
        delete global.hiddenProjectTimestamps[projectPath];
      }
      setSetting('global', global);
    }

    // Create the corresponding folder in ~/.claude/projects/ so it persists
    const folder = encodeProjectPath(projectPath);
    const folderPath = path.join(PROJECTS_DIR, folder);
    if (!fs.existsSync(folderPath)) {
      fs.mkdirSync(folderPath, { recursive: true });
    }

    // Seed a minimal .jsonl so deriveProjectPath can read the cwd
    if (!fs.readdirSync(folderPath).some(f => f.endsWith('.jsonl'))) {
      const seedId = require('crypto').randomUUID();
      const seedFile = path.join(folderPath, seedId + '.jsonl');
      const now = new Date().toISOString();
      const line = JSON.stringify({ type: 'user', cwd: projectPath, sessionId: seedId, uuid: require('crypto').randomUUID(), timestamp: now, message: { role: 'user', content: 'New project' } });
      fs.writeFileSync(seedFile, line + '\n');
    }

    // Immediately index the new folder so it's in cache before frontend renders
    await refreshFolder(folder);
    notifyRendererProjectsChanged();

    return { ok: true, folder, projectPath };
  } catch (err) {
    return { error: err.message };
  }
});

// --- IPC: remove-project ---
ipcMain.handle('remove-project', (_event, projectPath) => {
  try {
    // Add to hidden projects list
    const global = getSetting('global') || {};
    const hidden = global.hiddenProjects || [];
    if (!hidden.includes(projectPath)) hidden.push(projectPath);
    global.hiddenProjects = hidden;
    global.hiddenProjectTimestamps = {
      ...(global.hiddenProjectTimestamps || {}),
      [projectPath]: Date.now(),
    };
    setSetting('global', global);

    // Clean up DB cache and search index for this folder
    const folder = encodeProjectPath(projectPath);
    deleteCachedFolder(folder);
    deleteSearchFolder(folder);
    deleteSetting('project:' + projectPath);

    notifyRendererProjectsChanged();
    return { ok: true };
  } catch (err) {
    return { error: err.message };
  }
});

// --- IPC: projects ---
// Every mutating handler notifies the renderer itself (projects.js), so both
// the Sessions and the Projects tab refresh from one event.
function guarded(fn) {
  return async (_event, ...args) => {
    try { return await fn(...args); } catch (err) {
      log.error('[projects]', err);
      return { error: err.message };
    }
  };
}
ipcMain.handle('get-project-tree', guarded((showArchived) => {
  // Mirrors get-projects: until the cache is populated there is nothing to
  // file, and the renderer is told via projects-changed once there is.
  if (!isCachePopulated() || !isSearchIndexPopulated()) return { projects: [] };
  return projects.buildProjectTree(!!showArchived);
}));
ipcMain.handle('create-project', guarded((spec) => projects.createProject(spec || {})));
ipcMain.handle('update-project', guarded((id, patch) => projects.updateProject(id, patch || {})));
ipcMain.handle('delete-project', guarded((id) => projects.deleteProject(id)));
ipcMain.handle('attach-project-folder', guarded((id, spec) => projects.attachFolder(id, spec || {})));
ipcMain.handle('detach-project-folder', guarded((id, folderPath, opts) => projects.detachFolder(id, folderPath, opts || {})));
ipcMain.handle('set-session-assignment', guarded((sessionId, projectId, trackId) => {
  const cleanProjectId = projectId || null;
  const cleanTrackId = trackId || null;
  const result = projects.assignSession(sessionId, cleanProjectId, cleanTrackId);
  // Raw terminals have no transcript to rehydrate this relationship from.
  // Keep the live PTY metadata aligned with the durable renderer descriptor so
  // a renderer reload cannot put a moved terminal back in its old location.
  if (!result?.error) {
    const session = activeSessions.get(sessionId);
    if (session?.isPlainTerminal) {
      session.projectId = cleanProjectId;
      session.trackId = cleanProjectId ? cleanTrackId : null;
    }
  }
  return result;
}));
ipcMain.handle('create-track', guarded((projectId, spec) => projects.createTrack(projectId, spec || {})));
ipcMain.handle('update-track', guarded((id, patch) => projects.updateTrack(id, patch || {})));
ipcMain.handle('delete-track', guarded((id, options = {}) => {
  const track = dbModule.getTrack(id);
  if (!track) return { error: 'Track not found' };
  const archiveSessions = options.archiveSessions === true;
  // Raw terminals have no transcript row, but participate in track deletion.
  for (const [sid, session] of activeSessions) {
    if (session.trackId === id && session.isPlainTerminal) dbModule.setSessionAssignment(sid, track.projectId, id);
  }
  const result = projects.deleteTrack(id, { archiveSessions });
  if (result.error) return result;
  const affected = new Set(result.sessionIds);
  for (const [sid, session] of activeSessions) {
    if (session.trackId !== id && !affected.has(sid)) continue;
    session.trackId = null;
    session.formerTrackName = track.name;
    if (archiveSessions && !session.exited) {
      session.stopRequested = true;
      try { session.pty.kill(); } catch (error) { log.error('[delete-track] stop failed', error); }
    }
  }
  return result;
}));
ipcMain.handle('get-projects-root', guarded(() => projects.projectsRoot()));
ipcMain.handle('get-project-git-status', guarded((id, opts) => projects.folderGitStatus(id, opts || {})));
ipcMain.handle('get-folder-git-status', guarded((folderPath) => projects.folderGitInfo(String(folderPath || ''))));

// The .env files a folder has, and the ones the dialog ticks by default,
// so a new worktree can be offered its repository's local environment.
ipcMain.handle('list-env-files', guarded((folderPath) => ({
  ok: true,
  files: projects.listEnvFiles(String(folderPath || '')),
  defaults: projects.defaultEnvSelection(String(folderPath || '')),
})));
ipcMain.handle('save-project-brief', guarded((id, content) => projects.saveBrief(id, content)));
ipcMain.handle('create-project-file', guarded((id, name, content) => projects.createProjectFile(id, name, content)));
ipcMain.handle('add-project-files', guarded((id, sourcePaths) => projects.addProjectFiles(id, sourcePaths)));
ipcMain.handle('list-recent-project-files', guarded((id) => projects.listRecentProjectFiles(id)));
ipcMain.handle('get-project-plan', guarded((id) => projects.readProjectPlan(id)));
ipcMain.handle('set-plan-item', guarded((id, kind, line, done) => projects.setPlanItem(id, kind, line, done)));
ipcMain.handle('rl-plan-write', guarded((id, kind, text) => projects.writePlanFile(id, kind, text)));
ipcMain.handle('rl-plan-read', guarded((id, kind) => { const t = projects.readProjectPlan(id); if (t.error) return t; const f = kind === 'todos' ? t.todosPath : t.trackerPath; try { return { ok: true, text: require('fs').readFileSync(f, 'utf8') }; } catch { return { ok: true, text: '' }; } }));
ipcMain.handle('append-plan-item', guarded((id, kind, text) => projects.appendPlanItem(id, kind, text)));
ipcMain.handle('edit-plan-item', guarded((id, kind, line, text) => projects.editPlanItem(id, kind, line, text)));
ipcMain.handle('adopt-plan', guarded((id, filename, opts) => projects.adoptPlan(id, filename, opts || {})));
ipcMain.handle('list-templates', guarded(() => projects.listTemplates()));

// --- IPC: get-projects ---
ipcMain.handle('open-external', (_event, url) => {
  log.info('[open-external IPC]', url);
  if (/^https?:\/\//i.test(url)) return shell.openExternal(url);
});

// Reveal a folder in the OS file manager. Only existing directories, so a
// renderer value can never launch a file.
ipcMain.handle('open-path', async (_event, target) => {
  try {
    const resolved = path.resolve(String(target || ''));
    if (!fs.existsSync(resolved) || !fs.statSync(resolved).isDirectory()) return { error: 'Not a folder' };
    const err = await shell.openPath(resolved);
    return err ? { error: err } : { ok: true };
  } catch (err) {
    return { error: err.message };
  }
});

// Open a file in its default app (skill files, files Claude mentions). Programs and scripts are
// never launched from here: for those the file is shown in its folder instead.
const RL_RUNNABLE = /\.(exe|com|bat|cmd|ps1|psm1|vbs|vbe|js|jse|wsf|wsh|msi|msp|scr|lnk|url|hta|cpl|jar|reg|pif|app|command|sh|bash|zsh|py|pyw|rb|pl|appref-ms|application|gadget|inf|scf|ws)$/i;
// Settings > Font style > Your font: pick a font file; Relay keeps its own copy in its data folder
const RL_FONT_EXT = /\.(ttf|otf|woff2?)$/i;
const rlFontFile = () => { try { const d = app.getPath('userData'); const f = fs.readdirSync(d).find((n) => /^custom-font\./.test(n) && RL_FONT_EXT.test(n)); return f ? path.join(d, f) : null; } catch { return null; } };
const rlFontInfo = (f) => { try { const meta = JSON.parse(fs.readFileSync(path.join(app.getPath('userData'), 'custom-font.json'), 'utf8')); return { name: meta.name, data: fs.readFileSync(f).toString('base64') }; } catch { return { name: 'Your font', data: fs.readFileSync(f).toString('base64') }; } };
ipcMain.handle('rl-pick-font', async (event) => {
  const win = BrowserWindow.fromWebContents(event.sender);
  const r = await dialog.showOpenDialog(win, { title: 'Choose a font file', properties: ['openFile', 'dontAddToRecent'], filters: [{ name: 'Fonts', extensions: ['ttf', 'otf', 'woff', 'woff2'] }] });
  if (r.canceled || !r.filePaths.length) return null;
  const src = r.filePaths[0]; if (!RL_FONT_EXT.test(src)) return { error: 'Pick a .ttf, .otf, .woff or .woff2 file' };
  if (fs.statSync(src).size > 20 * 1024 * 1024) return { error: 'That font file is too large' };
  const d = app.getPath('userData'), old = rlFontFile(); if (old) try { fs.unlinkSync(old); } catch {}
  const dest = path.join(d, 'custom-font' + path.extname(src).toLowerCase()); fs.copyFileSync(src, dest);
  const name = path.basename(src).replace(RL_FONT_EXT, '').replace(/[-_](regular|variable|vf|wght|roman)$/i, '').replace(/[-_]+/g, ' ');
  fs.writeFileSync(path.join(d, 'custom-font.json'), JSON.stringify({ name }));
  return rlFontInfo(dest);
});
ipcMain.handle('rl-custom-font', () => { const f = rlFontFile(); return f ? rlFontInfo(f) : null; });

// read one skill's SKILL.md for the in-app viewer (only SKILL.md files, small ones)
ipcMain.handle('rl-read-skill', (_event, file) => {
  try {
    const t = String(file || '');
    if (!path.isAbsolute(t) || path.basename(t).toLowerCase() !== 'skill.md') return { error: 'Not a skill file' };
    const st = fs.statSync(t); if (!st.isFile() || st.size > 1024 * 1024) return { error: 'Skill file is too large to show' };
    return { text: fs.readFileSync(t, 'utf8') };
  } catch (err) { return { error: err.code === 'ENOENT' ? 'Skill file not found' : err.message }; }
});

// save an edited SKILL.md (only an existing SKILL.md file)
ipcMain.handle('rl-write-skill', (_event, file, text) => {
  try {
    const t = String(file || '');
    if (!path.isAbsolute(t) || path.basename(t).toLowerCase() !== 'skill.md' || !fs.statSync(t).isFile()) return { error: 'Not a skill file' };
    if (typeof text !== 'string' || text.length > 1024 * 1024) return { error: 'Skill is too large' };
    fs.writeFileSync(t, text, 'utf8');
    return { ok: true };
  } catch (err) { return { error: err.code === 'ENOENT' ? 'Skill file not found' : err.message }; }
});

ipcMain.handle('rl-open-file', async (_event, target) => {
  try {
    const t = String(target || '');
    if (!path.isAbsolute(t) || !fs.existsSync(t)) return { error: 'File not found' };
    const real = fs.realpathSync(t);
    if (fs.statSync(real).isDirectory()) { const err = await shell.openPath(real); return err ? { error: err } : { ok: true }; }
    if (RL_RUNNABLE.test(real)) { shell.showItemInFolder(real); return { ok: true, revealed: true }; }
    const err = await shell.openPath(real);
    return err ? { error: err } : { ok: true };
  } catch (err) { return { error: err.message }; }
});

// --- IPC: clipboard write ---
// The renderer's navigator.clipboard.writeText is gated on focus/user-activation and
// is flaky-to-dead on Linux/Wayland (Ozone). The main-process clipboard has no such
// strings attached, so all terminal copies go through here.
// the picture on the clipboard as a PNG file, so the terminal can show what was attached
ipcMain.handle('rl-clipboard-image', () => {
  try { const { clipboard } = require('electron'); const img = clipboard.readImage(); if (!img || img.isEmpty()) return null; return saveAttachment(img.toPNG(), 'png'); } catch { return null; }
});
function saveAttachment(data, safe) {
  const fsx = require('fs'), pathx = require('path'), osx = require('os');
  if (!data.length || data.length > 40 * 1024 * 1024) return null;
  const dir = pathx.join(osx.tmpdir(), 'relay-attachments');
  fsx.mkdirSync(dir, { recursive: true });
  try { for (const f of fsx.readdirSync(dir)) { const fp = pathx.join(dir, f); if (Date.now() - fsx.statSync(fp).mtimeMs > 7 * 864e5) fsx.rmSync(fp, { force: true }); } } catch {}
  const file = pathx.join(dir, 'pasted-' + Date.now() + '-' + Math.random().toString(36).slice(2, 6) + '.' + safe);
  fsx.writeFileSync(file, data);
  return file;
}
ipcMain.handle('cl-save-image', (_event, bytes, ext) => { // pasted picture -> file the session can read
  try {
    const safe = /^(png|jpg|jpeg|gif|webp|bmp)$/i.test(String(ext)) ? String(ext).toLowerCase() : 'png';
    return saveAttachment(Buffer.from(bytes), safe);
  } catch { return null; }
});
let clLastPickDir = '';
ipcMain.handle('cl-pick-files', async (event) => {
  const { dialog, BrowserWindow, app: appx } = require('electron');
  const pathx = require('path'), fsx = require('fs');
  const local = (d) => d && /^[A-Za-z]:/.test(d) && d[0].toUpperCase() === (process.env.SystemDrive || 'C:')[0].toUpperCase() && !/My Drive|Google Drive|OneDrive/i.test(d);
  let start = local(clLastPickDir) ? clLastPickDir : '';
  if (!start) { const shots = pathx.join(appx.getPath('pictures'), 'Screenshots'); start = fsx.existsSync(shots) ? shots : appx.getPath('downloads'); }
  const win = BrowserWindow.fromWebContents(event.sender);
  const r = await dialog.showOpenDialog(win, { defaultPath: start, properties: ['openFile', 'multiSelections', 'dontAddToRecent'] });
  if (r.canceled || !r.filePaths.length) return [];
  clLastPickDir = pathx.dirname(r.filePaths[0]);
  return r.filePaths;
});
// ---- Relay: skills & plugins (runs Claude Code's own `claude plugin` commands)
function rlClaude(args, timeout = 180000, extra = {}) {
  return new Promise((resolve) => {
    const raw = new Set(extra.raw || []);
    if (!args.every((a, i) => raw.has(i) || /^[\w@./:\-]+$/.test(String(a)))) return resolve({ error: 'That name has characters that are not allowed.' });
    const { execFile } = require('child_process');
    const fs = require('fs');
    const cwd = extra.cwd && fs.existsSync(extra.cwd) ? extra.cwd : require('os').homedir();
    const opts = { env: cleanPtyEnv, timeout, maxBuffer: 128 * 1024 * 1024, windowsHide: true, cwd };
    const done = (err, out, errOut) => resolve(err ? { error: String(errOut || err.message || 'failed').trim().slice(-500), out: String(out || '') } : { out: String(out || '') });
    let exe = null;
    if (process.platform === 'win32' && raw.size) { try { exe = require('child_process').execFileSync('where', ['claude'], { env: cleanPtyEnv, encoding: 'utf8', windowsHide: true }).split(/\r?\n/).find((x) => /\.exe$/i.test(x.trim())); } catch {} }
    if (raw.size && process.platform === 'win32' && !exe) return resolve({ error: 'Could not find claude.exe.' });
    const child = raw.size && process.platform !== 'win32' ? rlClaudeArgv(args, opts, done) : exe ? execFile(exe.trim(), args, opts, done) : process.platform === 'win32' ? execFile('claude', args, { ...opts, shell: true }, done)
      : execFile(process.env.SHELL || '/bin/zsh', ['-lc', 'claude ' + args.join(' ')], opts, done);
    if (extra.input != null && child.stdin) { child.stdin.write(extra.input); child.stdin.end(); }
  });
}
function rlClaudeArgv(args, opts, done) {
  // mac/linux: run claude through a login shell but pass arguments as positional parameters, never parsed by the shell
  const { execFile } = require('child_process');
  return execFile(process.env.SHELL || '/bin/zsh', ['-lc', 'claude "$@"', 'claude'].concat(args), opts, done);
}
// ---- MCP servers: list with health, add, remove (through Claude Code's own mcp commands)
ipcMain.handle('rl-mcp-list', async (_e, projectPath) => {
  const r = await rlClaude(['mcp', 'list'], 90000, { cwd: projectPath });
  if (r.error && !r.out) return { error: r.error };
  const out = [];
  for (const line of String(r.out).split(/\r?\n/)) {
    const m = line.match(/^(.+?): (.+) - (.+)$/); if (!m) continue;
    const target = m[2].replace(/\?[^\s)]*/, (q) => q.length > 1 ? '?…' : q);
    out.push({ name: m[1].trim(), target, status: m[3].replace(/^[^A-Za-z⏸]+/, '').split(' — ')[0].trim(), detail: m[3].split(' — ')[1] || '', ok: /connected/i.test(m[3]) });
  }
  return { list: out };
});
ipcMain.handle('rl-mcp-add', async (_e, projectPath, spec) => {
  spec = spec || {};
  const name = String(spec.name || '').trim();
  if (!/^[\w.-]{1,60}$/.test(name)) return { error: 'Name: use letters, numbers, dots and dashes.' };
  const scope = ['user', 'local', 'project'].includes(spec.scope) ? spec.scope : 'user';
  if (scope !== 'user' && !projectPath) return { error: 'Open a session in that folder first.' };
  const val = String(spec.value || '').trim(); if (!val) return { error: 'Type a command or a URL.' };
  let cfg;
  if (/^https?:\/\//i.test(val)) cfg = { type: spec.transport === 'sse' ? 'sse' : 'http', url: val };
  else {
    const parts = (val.match(/"[^"]*"|'[^']*'|\S+/g) || []).map((x) => x.replace(/^(["'])(.*)\1$/, '$2'));
    cfg = { type: 'stdio', command: parts[0], args: parts.slice(1) };
  }
  const env = {}; for (const ln of String(spec.env || '').split(/\r?\n|;/)) { const m = ln.match(/^\s*([A-Za-z_][\w]*)\s*=\s*(.*)$/); if (m) env[m[1]] = m[2]; }
  if (Object.keys(env).length) cfg.env = env;
  const r = await rlClaude(['mcp', 'add-json', name, JSON.stringify(cfg), '-s', scope], 60000, { cwd: projectPath, raw: [3] });
  return r.error ? { error: r.error } : { ok: true };
});
ipcMain.handle('rl-mcp-remove', async (_e, projectPath, name, scope) => {
  if (!/^[\w.-]{1,60}$/.test(String(name || ''))) return { error: 'This server cannot be removed here.' };
  const args = ['mcp', 'remove', name]; if (['user', 'local', 'project'].includes(scope)) args.push('-s', scope);
  const r = await rlClaude(args, 60000, { cwd: projectPath });
  return r.error ? { error: r.error } : { ok: true };
});
ipcMain.handle('rl-plugins', async () => {
  const r = await rlClaude(['plugin', 'list', '--json', '--available']);
  if (r.error) return { error: r.error };
  try { return JSON.parse(r.out); } catch { return { error: 'Could not read the plugin list.' }; }
});
ipcMain.handle('rl-plugin', async (_e, action, id) => {
  if (!['install', 'uninstall', 'enable', 'disable', 'update'].includes(action)) return { error: 'Unknown action.' };
  const r = await rlClaude(['plugin', action, String(id || '')]);
  return r.error ? { error: r.error } : { ok: true };
});
ipcMain.handle('rl-marketplace-add', async (_e, src) => {
  const r = await rlClaude(['plugin', 'marketplace', 'add', String(src || '').trim()]);
  return r.error ? { error: r.error } : { ok: true };
});
ipcMain.handle('rl-skills', async () => {
  const fs = require('fs'), path = require('path'), os = require('os');
  const out = [];
  const front = (file) => {
    try {
      const t = fs.readFileSync(file, 'utf8'); const m = t.match(/^---\r?\n([\s\S]*?)\r?\n---/);
      const get = (k) => { const x = m && m[1].match(new RegExp('^' + k + ':\\s*(.*)$', 'm')); return x ? x[1].trim().replace(/^["']|["']$/g, '') : ''; };
      return { name: get('name'), description: get('description') };
    } catch { return null; }
  };
  const scan = (dir, source, plugin) => {
    let names = []; try { names = fs.readdirSync(dir, { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => d.name); } catch { return; }
    for (const n of names) {
      const file = path.join(dir, n, 'SKILL.md'); if (!fs.existsSync(file)) continue;
      const f = front(file) || {};
      out.push({ name: f.name || n, description: f.description || '', file, dir: path.join(dir, n), source, plugin: plugin || null });
    }
  };
  scan(path.join(os.homedir(), '.claude', 'skills'), 'yours');
  try {
    const inst = JSON.parse(fs.readFileSync(path.join(os.homedir(), '.claude', 'plugins', 'installed_plugins.json'), 'utf8'));
    for (const [id, list] of Object.entries(inst.plugins || {})) for (const e of [].concat(list || [])) if (e && e.installPath) scan(path.join(e.installPath, 'skills'), 'plugin', id.split('@')[0]);
  } catch {}
  return out;
});
ipcMain.handle('rl-cmds', async (_e, projectPath) => {
  // custom slash commands and subagents: yours (~/.claude), this folder's (.claude/) and plugins'
  const fs = require('fs'), path = require('path'), os = require('os');
  const out = [];
  const front = (t) => { const m = t.match(/^---\r?\n([\s\S]*?)\r?\n---/); const get = (k) => { const x = m && m[1].match(new RegExp('^' + k + ':\\s*(.*)$', 'm')); return x ? x[1].trim().replace(/^["']|["']$/g, '') : ''; }; return { name: get('name'), description: get('description'), body: m ? t.slice(m[0].length) : t }; };
  const walk = (dir, kind, source, plugin, prefix) => {
    let ents = []; try { ents = fs.readdirSync(dir, { withFileTypes: true }); } catch { return; }
    for (const d of ents) {
      const f = path.join(dir, d.name);
      if (d.isDirectory()) { if (kind === 'command') walk(f, kind, source, plugin, (prefix ? prefix + ':' : '') + d.name); continue; }
      if (!/\.md$/i.test(d.name)) continue;
      let t = ''; try { t = fs.readFileSync(f, 'utf8'); } catch { continue; }
      const fm = front(t); const base = d.name.replace(/\.md$/i, '');
      let name = kind === 'agent' ? (fm.name || base) : (prefix ? prefix + ':' : '') + base;
      if (plugin) name = plugin + ':' + name;
      const firstLine = (fm.body.split(/\r?\n/).find((l) => l.trim() && !/^#/.test(l.trim())) || '').trim();
      out.push({ kind, name, description: fm.description || firstLine.slice(0, 160), file: f, source, plugin: plugin || null });
    }
  };
  const home = path.join(os.homedir(), '.claude');
  walk(path.join(home, 'commands'), 'command', 'yours'); walk(path.join(home, 'agents'), 'agent', 'yours');
  if (projectPath) { walk(path.join(projectPath, '.claude', 'commands'), 'command', 'folder'); walk(path.join(projectPath, '.claude', 'agents'), 'agent', 'folder'); }
  try {
    const inst = JSON.parse(fs.readFileSync(path.join(home, 'plugins', 'installed_plugins.json'), 'utf8'));
    for (const [id, list] of Object.entries(inst.plugins || {})) for (const e of [].concat(list || [])) if (e && e.installPath) { const pn = id.split('@')[0]; walk(path.join(e.installPath, 'commands'), 'command', 'plugin', pn); walk(path.join(e.installPath, 'agents'), 'agent', 'plugin', pn); }
  } catch {}
  return out;
});
ipcMain.handle('rl-cmd-new', async (_e, kind, name) => {
  const fs = require('fs'), path = require('path'), os = require('os');
  const n = String(name || '').trim().toLowerCase().replace(/\s+/g, '-');
  if (!/^[a-z0-9][a-z0-9-]{1,60}$/.test(n)) return { error: 'Use letters, numbers and dashes.' };
  if (kind !== 'command' && kind !== 'agent') return { error: 'Unknown kind' };
  const dir = path.join(os.homedir(), '.claude', kind === 'agent' ? 'agents' : 'commands'), file = path.join(dir, n + '.md');
  if (fs.existsSync(file)) return { error: 'One with that name already exists.' };
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(file, kind === 'agent'
    ? '---\nname: ' + n + '\ndescription: Say what this agent is for and when Claude should hand work to it.\n---\n\nYou are a specialist. Describe how this agent should work and what it should return.\n'
    : '---\ndescription: Say what this command does.\n---\n\nWrite the prompt this command sends. Use $ARGUMENTS for anything typed after /' + n + '.\n');
  return { file };
});
// ---- hooks: read/write ~/.claude/settings.json "hooks"; switched-off hooks wait in Relay's own folder
const rlHookPaths = () => {
  const path = require('path'), os = require('os');
  const dataDir = process.env.RELAY_DATA_DIR ? path.resolve(process.env.RELAY_DATA_DIR) : path.join(os.homedir(), '.relay-session-manager');
  return { settings: path.join(os.homedir(), '.claude', 'settings.json'), off: path.join(dataDir, 'hooks-off.json') };
};
ipcMain.handle('rl-hooks', async () => {
  const fs = require('fs'); const P = rlHookPaths();
  let st = {}; try { st = JSON.parse(fs.readFileSync(P.settings, 'utf8')); } catch (e) { if (fs.existsSync(P.settings)) return { error: 'Your settings.json could not be read: ' + e.message }; }
  let off = []; try { off = JSON.parse(fs.readFileSync(P.off, 'utf8')); } catch {}
  const list = [];
  for (const [event, groups] of Object.entries(st.hooks || {})) for (const g of [].concat(groups || [])) for (const h of [].concat((g && g.hooks) || [])) list.push({ event, matcher: g.matcher || '', hook: h, on: true });
  for (const x of [].concat(off || [])) if (x && x.event && x.hook) list.push({ event: x.event, matcher: x.matcher || '', hook: x.hook, on: false });
  return { list, allOff: !!st.disableAllHooks };
});
ipcMain.handle('rl-hooks-save', async (_e, list) => {
  const fs = require('fs'), path = require('path'); const P = rlHookPaths();
  if (!Array.isArray(list)) return { error: 'Bad list' };
  let raw = '{}'; try { raw = fs.readFileSync(P.settings, 'utf8'); } catch (e) { if (e.code !== 'ENOENT') return { error: 'Your settings.json could not be read, so nothing was changed: ' + e.message }; }
  let st; try { st = JSON.parse(raw); } catch (e) { return { error: 'Your settings.json could not be read, so nothing was changed: ' + e.message }; }
  const hooks = {}, off = [];
  for (const x of list) {
    if (!x || typeof x.event !== 'string' || !/^[A-Za-z]+$/.test(x.event) || !x.hook || typeof x.hook !== 'object') continue;
    const m = typeof x.matcher === 'string' ? x.matcher : '';
    if (!x.on) { off.push({ event: x.event, matcher: m, hook: x.hook }); continue; }
    const arr = hooks[x.event] || (hooks[x.event] = []);
    let g = arr.find((y) => (y.matcher || '') === m); if (!g) { g = m ? { matcher: m, hooks: [] } : { hooks: [] }; arr.push(g); }
    g.hooks.push(x.hook);
  }
  if (Object.keys(hooks).length) st.hooks = hooks; else delete st.hooks;
  try {
    if (fs.existsSync(P.settings)) fs.copyFileSync(P.settings, P.settings + '.relay-backup');
    // write next to the real file (settings.json may be a link into a dotfiles folder; keep the link)
    let real = P.settings; try { real = fs.realpathSync(P.settings); } catch {}
    const tmp = real + '.relay-tmp'; fs.writeFileSync(tmp, JSON.stringify(st, null, 2) + '\n'); JSON.parse(fs.readFileSync(tmp, 'utf8')); fs.renameSync(tmp, real);
    fs.mkdirSync(path.dirname(P.off), { recursive: true }); fs.writeFileSync(P.off, JSON.stringify(off, null, 2));
  } catch (e) { return { error: 'Could not save: ' + e.message }; }
  return { ok: true };
});
ipcMain.handle('rl-mcps', async (_e, projectPath) => {
  const fs = require('fs'), path = require('path'), os = require('os');
  const out = new Map();
  const add = (obj, scope) => { for (const [name, v] of Object.entries(obj || {})) if (!out.has(name)) out.set(name, { name, scope, type: (v && (v.type || (v.url ? 'http' : 'stdio'))) || 'stdio' }); };
  try {
    const j = JSON.parse(fs.readFileSync(path.join(os.homedir(), '.claude.json'), 'utf8'));
    if (projectPath && j.projects) { const k = Object.keys(j.projects).find((x) => x.replace(/\\/g, '/').toLowerCase() === String(projectPath).replace(/\\/g, '/').toLowerCase()); if (k) add(j.projects[k].mcpServers, 'local'); }
    add(j.mcpServers, 'user');
  } catch {}
  if (projectPath) { try { add(JSON.parse(fs.readFileSync(path.join(projectPath, '.mcp.json'), 'utf8')).mcpServers, 'project'); } catch {} }
  return [...out.values()];
});
ipcMain.handle('rl-skill-new', async (_e, name) => {
  const fs = require('fs'), path = require('path'), os = require('os');
  const n = String(name || '').trim().toLowerCase().replace(/\s+/g, '-');
  if (!/^[a-z0-9][a-z0-9-]{1,60}$/.test(n)) return { error: 'Use letters, numbers and dashes.' };
  const dir = path.join(os.homedir(), '.claude', 'skills', n), file = path.join(dir, 'SKILL.md');
  if (fs.existsSync(file)) return { error: 'A skill with that name already exists.' };
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(file, '---\nname: ' + n + '\ndescription: Say what this skill does and when Claude should use it.\n---\n\n# ' + n + '\n\nWrite the steps and rules Claude should follow here.\n');
  return { file, dir };
});

ipcMain.handle('cl-trash-sessions', async (_event, ids) => {
  const { shell } = require('electron');
  const pathx = require('path'), fsx = require('fs'), osx = require('os');
  const root = pathx.join(osx.homedir(), '.claude', 'projects');
  const want = new Set((Array.isArray(ids) ? ids : []).filter((x) => /^[0-9a-f-]{36}$/i.test(String(x))));
  if (!want.size) return { error: 'no sessions' };
  let trashed = 0;
  for (const dir of fsx.readdirSync(root, { withFileTypes: true })) {
    if (!dir.isDirectory()) continue;
    for (const id of want) {
      for (const p of [pathx.join(root, dir.name, id + '.jsonl'), pathx.join(root, dir.name, id)]) {
        if (!fsx.existsSync(p)) continue;
        try { await shell.trashItem(p); if (p.endsWith('.jsonl')) trashed++; } catch (e) { console.warn('[trash] ' + p + ': ' + e.message); }
      }
    }
  }
  // Sessions with no conversation file (never got a first message, or the file is already gone)
  // are only in Relay's index: take them out of it so they stop showing.
  for (const id of want) { try { deleteCachedSession(id); } catch {} }
  return { trashed: Math.max(trashed, want.size) };
});

// ---- Files panel: what Claude changed in a session ----
// Claude Code backs a file up before its first edit in a session (that's how rewind restores code).
// The transcript's file-history-snapshot records say which backup holds each file's original;
// a null backup means the file didn't exist yet. Edits made through other tools (a script, a shell
// command) aren't backed up; files Claude edited with Edit/Write are listed even without a backup.
const rlChangeCache = new Map();   // sessionId -> { key, files }
function rlSessionInfo(sessionId) {
  const row = getCachedSession(sessionId);
  if (!row) return null;
  let tp = null; if (!row.runtime || row.runtime === 'claude') { try { tp = getHarness('claude').transcriptPath(row); } catch {} }
  return { row, tp, cwd: row.projectPath || '', hist: require('path').join(require('os').homedir(), '.claude', 'file-history', sessionId) };
}
function rlLineDelta(a, b) {
  const count = (t) => { const m = new Map(); for (const l of t.split('\n')) m.set(l, (m.get(l) || 0) + 1); return m; };
  const A = count(a), B = count(b); let added = 0, removed = 0;
  for (const [l, n] of B) { const d = n - (A.get(l) || 0); if (d > 0) added += d; }
  for (const [l, n] of A) { const d = n - (B.get(l) || 0); if (d > 0) removed += d; }
  return { added, removed };
}
function rlReadSmall(p) { try { const st = fs.statSync(p); if (!st.isFile() || st.size > 3 * 1024 * 1024) return null; return fs.readFileSync(p, 'utf8'); } catch { return null; } }
// The change list reads the session's transcript. Long sessions reach hundreds of MB, so it
// only reads what was added since last time, in slices that let the app keep responding.
function rlChangeLine(c, line) {
  const pathx = require('path');
  const abs = (p) => pathx.isAbsolute(p) && !/^[\\/](?![\\/])/.test(p) ? pathx.normalize(p) : pathx.resolve(c.cwd || process.cwd(), p);
  const map = c.map;
  if (line.includes('"file-history-snapshot"')) {
    try {
      const o = JSON.parse(line); const tb = o && o.snapshot && o.snapshot.trackedFileBackups;
      if (tb) for (const [p, b] of Object.entries(tb)) { const k = abs(p); if (!map.has(k) || map.get(k).backup === undefined) map.set(k, { backup: b ? (b.backupFileName === undefined ? null : b.backupFileName) : null, version: b && b.version }); else { const cur = map.get(k); if (b && b.version && cur.version && b.version < cur.version) map.set(k, { backup: b.backupFileName, version: b.version }); } }
    } catch {}
  } else if (line.includes('"tool_use"') && /"name":"(Edit|Write|MultiEdit|NotebookEdit)"/.test(line)) {
    try {
      const o = JSON.parse(line); const ct = o && o.message && o.message.content;
      if (Array.isArray(ct)) for (const b of ct) if (b && b.type === 'tool_use' && /^(Edit|Write|MultiEdit|NotebookEdit)$/.test(b.name)) {
        c.edits++;
        const ip = b.input || {}; const f0 = ip.file_path || ip.notebook_path;
        const ns = typeof ip.new_string === 'string' ? ip.new_string : (Array.isArray(ip.edits) && ip.edits.length && typeof ip.edits[ip.edits.length - 1].new_string === 'string' ? ip.edits[ip.edits.length - 1].new_string : (typeof ip.content === 'string' ? ip.content : ''));
        if (f0) c.last = { path: abs(f0), n: c.edits, snip: (ns.split('\n').find((x) => x.trim().length > 2) || '').slice(0, 200) };
        if (f0) { const k = abs(f0); if (!map.has(k)) { map.set(k, { backup: undefined }); c.firstUse.set(b.id, k); } }
      }
    } catch {}
  } else if (c.firstUse.size && line.includes('"tool_result"') && line.includes('File created successfully')) {
    try {
      const o = JSON.parse(line); const ct = o && o.message && o.message.content;
      if (Array.isArray(ct)) for (const b of ct) if (b && b.type === 'tool_result' && c.firstUse.has(b.tool_use_id)) { const txt = typeof b.content === 'string' ? b.content : JSON.stringify(b.content || ''); if (/File created successfully/.test(txt)) c.created.add(c.firstUse.get(b.tool_use_id)); }
    } catch {}
  }
}
async function rlChangeScan(sessionId, info) {
  let st; try { st = fs.statSync(info.tp); } catch { return null; }
  let c = rlChangeCache.get(sessionId);
  if (!c || c.tp !== info.tp || st.size < c.offset) {
    c = { tp: info.tp, cwd: info.cwd, offset: 0, carry: Buffer.alloc(0), map: new Map(), firstUse: new Map(), created: new Set(), edits: 0, last: null, fileRes: new Map(), busy: null };
    rlChangeCache.set(sessionId, c);
  }
  if (c.busy) { await c.busy; return c; }
  if (st.size === c.offset) return c;
  c.busy = (async () => {
    const SLICE = 4 * 1024 * 1024;
    let fd; try { fd = fs.openSync(info.tp, 'r'); } catch { return; }
    try {
      while (c.offset < st.size) {
        const len = Math.min(SLICE, st.size - c.offset), buf = Buffer.alloc(len);
        const got = fs.readSync(fd, buf, 0, len, c.offset); if (got <= 0) break;
        c.offset += got;
        const all = c.carry.length ? Buffer.concat([c.carry, buf.subarray(0, got)]) : buf.subarray(0, got);
        const nl = all.lastIndexOf(10);
        if (nl < 0) { c.carry = Buffer.from(all); continue; }
        c.carry = Buffer.from(all.subarray(nl + 1));
        for (const line of all.subarray(0, nl).toString('utf8').split('\n')) if (line) rlChangeLine(c, line);
        if (c.offset < st.size) await new Promise((r) => setImmediate(r));   // let the app breathe between slices
      }
    } finally { try { fs.closeSync(fd); } catch {} }
  })();
  try { await c.busy; } finally { c.busy = null; }
  // Snapshot records are written a turn late; Claude Code names each backup after a hash of
  // the file's path, so look the backup up directly for files the records don't cover yet.
  let names = null;
  for (const [k, m] of c.map) {
    if (m.backup !== undefined) continue;
    if (!names) { try { names = fs.readdirSync(info.hist); } catch { names = []; } }
    const h = require('crypto').createHash('sha256').update(k).digest('hex').slice(0, 16) + '@v';
    const vs = names.filter((n) => n.startsWith(h)).map((n) => +n.slice(h.length)).filter((v) => v > 0).sort((x, y) => x - y);
    if (vs.length) m.backup = h + vs[0];
    else if (c.created.has(k)) m.backup = null;
  }
  return c;
}
async function rlChanges(sessionId) {
  const pathx = require('path');
  const info = rlSessionInfo(sessionId); if (!info) return { files: [] };
  if (!info.tp) return { files: [], cwd: info.cwd };
  const c = await rlChangeScan(sessionId, info); if (!c) return { files: [], cwd: info.cwd };
  const files = [];
  for (const [p, m] of c.map) {
    // the line counts only change when the file (or its backup) does: reuse them otherwise
    let fst = null; try { fst = fs.statSync(p); } catch {}
    const fkey = (fst ? fst.size + ':' + fst.mtimeMs : 'x') + '|' + m.backup;
    let res = c.fileRes.get(p);
    if (!res || res.key !== fkey) {
      const exists = !!fst;
      let item = null;
      if (!(m.backup === null && !exists)) {   // created and then removed: nothing changed
        const now = exists ? rlReadSmall(p) : '';
        const orig = m.backup ? rlReadSmall(pathx.join(info.hist, m.backup)) : (m.backup === null ? '' : null);
        const kind = m.backup === null ? 'new' : !exists ? 'deleted' : 'edited';
        const d = orig != null && now != null ? rlLineDelta(orig, now) : null;
        if (!(d && kind === 'edited' && !d.added && !d.removed)) {   // changed and changed back
          let rel = p; if (info.cwd) { const r = pathx.relative(info.cwd, p); if (r && !r.startsWith('..') && !pathx.isAbsolute(r)) rel = r; }
          item = { path: p, rel, kind, canUndo: orig != null, added: d ? d.added : null, removed: d ? d.removed : null };
        }
      }
      res = { key: fkey, item }; c.fileRes.set(p, res);
    }
    if (res.item) files.push(res.item);
  }
  const last = c.last;
  files.sort((x, y) => x.rel.localeCompare(y.rel));
  return { files, cwd: info.cwd, last };   // last: the file Claude edited most recently (n counts edits, so a repeat on the same file is new too)
}
ipcMain.handle('rl-session-changes', async (_e, sessionId) => { try { return await rlChanges(String(sessionId)); } catch (e) { return { files: [], error: e.message }; } });
ipcMain.handle('rl-change-original', async (_e, sessionId, filePath) => {
  try {
    await rlChanges(String(sessionId));
    const hit = rlChangeCache.get(String(sessionId)); const m = hit && hit.map.get(require('path').normalize(String(filePath)));
    const info = rlSessionInfo(String(sessionId));
    if (!m || !info) return { error: 'not changed in this session' };
    if (m.backup === null) return { text: '', isNew: true };
    if (!m.backup) return { error: 'no backup' };
    const t = rlReadSmall(require('path').join(info.hist, m.backup));
    return t == null ? { error: 'backup missing' } : { text: t };
  } catch (e) { return { error: e.message }; }
});
// open a file (or folder) in Cursor or VS Code if installed, else the default app
ipcMain.handle('rl-open-in-editor', async (_e, filePath) => {
  const { execFile, spawn } = require('child_process');
  const which = (cmd) => new Promise((res) => execFile(process.platform === 'win32' ? 'where' : 'which', [cmd], { windowsHide: true }, (err, out) => res(err ? null : String(out).split(/\r?\n/)[0].trim() || null)));
  for (const [cmd, name] of [['cursor', 'Cursor'], ['code', 'VS Code']]) {
    const bin = await which(cmd);
    if (bin) {
      try { const ch = spawn(bin, ['-g', String(filePath)], { detached: true, stdio: 'ignore', shell: /\.(cmd|bat)$/i.test(bin), windowsHide: true }); ch.unref(); return { ok: true, app: name }; } catch {}
    }
  }
  const { shell } = require('electron');
  const err = await shell.openPath(String(filePath));
  return err ? { error: err } : { ok: true, app: 'default app' };
});
// search text inside a project folder's files
ipcMain.handle('rl-grep', (_e, projectPath, query, opts) => {
  try {
    const pathx = require('path');
    const { resolveProjectEntry } = require('./project-files');
    const { root } = resolveProjectEntry(projectPath);
    const raw = String(query || ''); if (!raw.trim()) return { files: [] };
    const cs = !!(opts && opts.caseSensitive);
    const q = cs ? raw : raw.toLowerCase();
    const skip = new Set(['node_modules', '.git', 'dist', 'build', 'out', '.next', '.cache', '__pycache__', '.venv', 'venv', 'target', 'coverage']);
    const bin = /\.(png|jpe?g|gif|webp|ico|bmp|mp4|webm|mov|mp3|wav|ogg|zip|gz|7z|rar|pdf|exe|dll|so|dylib|bin|woff2?|ttf|otf|eot|psd|ai|sqlite|db|lock)$/i;
    const files = []; let hits = 0, scanned = 0, seen = 0, more = false;
    const stack = [''];
    while (stack.length && seen < 30000) {
      const rel = stack.pop(); let ents = [];
      try { ents = fs.readdirSync(pathx.join(root, rel), { withFileTypes: true }); } catch { continue; }
      ents.sort((x, y) => (x.name < y.name ? 1 : -1));
      for (const d of ents) {
        seen++;
        const r = rel ? rel + '/' + d.name : d.name;
        if (d.isDirectory()) { if (!skip.has(d.name) && !d.name.startsWith('.')) stack.push(r); continue; }
        if (!d.isFile() || bin.test(d.name)) continue;
        if (hits >= 400 || scanned >= 4000) { more = true; break; }
        const full = pathx.join(root, r);
        let st; try { st = fs.statSync(full); } catch { continue; }
        if (st.size > 1024 * 1024) continue;
        let text; try { text = fs.readFileSync(full, 'utf8'); } catch { continue; }
        scanned++;
        if (text.indexOf('\0') !== -1 && text.indexOf('\0') < 8000) continue;
        const hay = cs ? text : text.toLowerCase();
        if (hay.indexOf(q) === -1) continue;
        const lines = text.split(/\r?\n/), matches = [];
        for (let i = 0; i < lines.length && matches.length < 50; i++) {
          const L = cs ? lines[i] : lines[i].toLowerCase();
          const c = L.indexOf(q);
          if (c !== -1) { const from = Math.max(0, c - 40); matches.push({ line: i + 1, col: c, len: raw.length, pre: (from ? '…' : '') + lines[i].slice(from, c), hit: lines[i].slice(c, c + raw.length), post: lines[i].slice(c + raw.length, c + raw.length + 120) }); }
        }
        hits += matches.length;
        files.push({ rel: r, path: full, matches });
      }
      if (more) break;
    }
    files.sort((x, y) => x.rel.localeCompare(y.rel));
    return { files, more, hits };
  } catch (e) { return { files: [], error: e.message }; }
});
// what's on the clipboard, for the terminal's own Ctrl+V
ipcMain.handle('rl-clipboard-read', () => {
  try { const { clipboard } = require('electron'); const text = clipboard.readText(); const img = clipboard.readImage(); return { text, hasImage: !!(img && !img.isEmpty()), hasFiles: clipboard.has('FileNameW') || clipboard.has('CF_HDROP') }; } catch (e) { return { text: '', error: e.message }; }
});
// file or folder?
ipcMain.handle('rl-path-kind', (_e, p) => { try { const st = fs.statSync(String(p)); return { kind: st.isDirectory() ? 'dir' : 'file' }; } catch { return { kind: null }; } });
// git status of the repository a folder is in
const rlGitCache = new Map();
ipcMain.handle('rl-git-status', async (_e, projectPath) => {
  const key = String(projectPath || ''); const hit = rlGitCache.get(key);
  if (hit && Date.now() - hit.at < 1500) return hit.r;
  const { execFile } = require('child_process');
  const pathx = require('path');
  const run = (args) => new Promise((res) => execFile('git', ['-C', key, ...args], { timeout: 5000, windowsHide: true, maxBuffer: 8 * 1024 * 1024 }, (err, out) => res(err ? null : out)));
  let r = { repo: false };
  try {
    const top = await run(['rev-parse', '--show-toplevel']);
    if (top) {
      const topDir = top.trim();
      const out = await run(['status', '--porcelain=v1', '-z', '-b', '--untracked-files=all']);
      if (out != null) {
        const parts = out.split('\0'); const files = []; let branch = '';
        for (let i = 0; i < parts.length; i++) {
          const e = parts[i]; if (!e) continue;
          if (e.startsWith('## ')) { branch = e.slice(3).replace(/\.\.\..*$/, '').replace(/^No commits yet on /, '').replace(/^HEAD \(no branch\)$/, 'detached'); continue; }
          const xy = e.slice(0, 2), rel = e.slice(3);
          if (xy[0] === 'R' || xy[0] === 'C') i++;   // the old name follows
          let code = 'M';
          if (xy === '??') code = 'U'; else if (xy.includes('U') || xy === 'AA' || xy === 'DD') code = 'C';
          else if (xy.includes('D')) code = 'D'; else if (xy[0] === 'A') code = 'A'; else if (xy[0] === 'R') code = 'R';
          files.push({ path: pathx.join(topDir, rel), code });
        }
        r = { repo: true, branch, top: topDir, files };
      }
    }
  } catch {}
  rlGitCache.set(key, { at: Date.now(), r });
  return r;
});
// move a file or folder to the Recycle Bin without a system dialog (Relay asks in its own menu first)
ipcMain.handle('rl-trash-entry', async (_e, projectPath, relativePath) => {
  try {
    const { resolveManagedEntry } = require('./file-management');
    const { filePath } = resolveManagedEntry(projectPath, relativePath);
    await shell.trashItem(filePath);
    return { ok: true, path: filePath };
  } catch (e) { return { error: e.message }; }
});
// new file / folder inside a project folder (parentRel '' = the folder itself)
ipcMain.handle('rl-new-entry', (_e, projectPath, parentRel, name, kind) => {
  try {
    const pathx = require('path');
    const { resolveProjectEntry } = require('./project-files');
    if (typeof name !== 'string' || !name.trim() || name === '.' || name === '..' || /[\\/\0:*?"<>|]/.test(name)) return { error: 'Enter a name without / \\ : * ? " < > |' };
    const { root } = resolveProjectEntry(projectPath);
    const { resolved: parent } = parentRel ? resolveProjectEntry(root, String(parentRel)) : { resolved: root };
    if (!fs.statSync(parent).isDirectory()) return { error: 'Not a folder' };
    const target = pathx.join(parent, name.trim());
    if (fs.existsSync(target)) return { error: 'A file or folder with that name already exists' };
    if (kind === 'folder') fs.mkdirSync(target); else fs.writeFileSync(target, '', { flag: 'wx' });
    return { ok: true, path: target, rel: pathx.relative(root, target).split(pathx.sep).join('/') };
  } catch (e) { return { error: e.message }; }
});
// find files by name in a project folder (skips dependency and build folders)
ipcMain.handle('rl-find-files', (_e, projectPath, query) => {
  try {
    const pathx = require('path');
    const { resolveProjectEntry } = require('./project-files');
    const { root } = resolveProjectEntry(projectPath);
    const q = String(query || '').toLowerCase().trim(); if (!q) return { files: [] };
    const skip = new Set(['node_modules', '.git', 'dist', 'build', 'out', '.next', '.cache', '__pycache__', '.venv', 'venv', 'target']);
    const out = []; const stack = ['']; let seen = 0;
    while (stack.length && out.length < 200 && seen < 20000) {
      const rel = stack.pop(); let ents = [];
      try { ents = fs.readdirSync(pathx.join(root, rel), { withFileTypes: true }); } catch { continue; }
      for (const d of ents) {
        seen++;
        const r = rel ? rel + '/' + d.name : d.name;
        if (d.isDirectory()) { if (!skip.has(d.name) && !d.name.startsWith('.')) stack.push(r); }
        else if (d.isFile() && r.toLowerCase().includes(q)) { out.push(r); if (out.length >= 200) break; }
      }
    }
    out.sort((x, y) => { const a = pathx.basename(x).toLowerCase().startsWith(q), b = pathx.basename(y).toLowerCase().startsWith(q); return a === b ? x.length - y.length : a ? -1 : 1; });
    return { files: out };
  } catch (e) { return { files: [], error: e.message }; }
});
ipcMain.handle('rl-change-undo', async (_e, sessionId, filePath) => {
  try {
    const { shell } = require('electron'); const pathx = require('path');
    await rlChanges(String(sessionId));
    const hit = rlChangeCache.get(String(sessionId)); const p = pathx.normalize(String(filePath)); const m = hit && hit.map.get(p);
    const info = rlSessionInfo(String(sessionId));
    if (!m || !info) return { error: 'not changed in this session' };
    if (m.backup === null) { if (fs.existsSync(p)) await shell.trashItem(p); return { ok: true, trashed: true }; }   // Claude created it: undo = Recycle Bin
    if (!m.backup) return { error: 'no backup to restore from' };
    const t = rlReadSmall(pathx.join(info.hist, m.backup)); if (t == null) return { error: 'backup missing' };
    fs.mkdirSync(pathx.dirname(p), { recursive: true });
    fs.writeFileSync(p, t, 'utf8');
    return { ok: true };
  } catch (e) { return { error: e.message }; }
});

const clTxFiles = new Map();
/** A message you typed (not a tool result, meta note or subagent turn). */
function clIsPrompt(o) {
  return !!(o && o.type === 'user' && !o.isMeta && !o.isSidechain && o.message && (typeof o.message.content === 'string' || (Array.isArray(o.message.content) && o.message.content.some((b) => b && b.type === 'text'))));
}
function clSlim(o) { // keep only what the chat view draws; tool output and inputs are capped
  if (!o || o.isSidechain) return null;
  const cut = (v, n) => { v = String(v == null ? '' : v); return v.length > n ? v.slice(0, n) + '\n…' : v; };
  if (o.type === 'system' && o.subtype === 'turn_duration') return { k: 'dur', ms: o.durationMs || 0 };
  if (o.type === 'system' && o.subtype === 'compact_boundary') { const cm = o.compactMetadata || {}; return { k: 'compact', auto: cm.trigger === 'auto', pre: cm.preTokens || 0, post: cm.postTokens || 0 }; }
  // A message typed while Claude was working: Claude Code records it as a queued_command note
  // when it hands it over mid-task. Show it as your message like any other.
  if (o.type === 'attachment' && o.attachment && o.attachment.type === 'queued_command' && (!o.attachment.origin || o.attachment.origin.kind === 'human')) {
    const q = o.attachment.prompt, parts = [];
    if (typeof q === 'string') parts.push({ t: 'text', v: q });
    else if (Array.isArray(q)) for (const b of q) {
      if (b && b.type === 'text') parts.push({ t: 'text', v: b.text || '' });
      else if (b && b.type === 'image' && b.source && b.source.type === 'base64' && String(b.source.data || '').length < 5e6) parts.push({ t: 'img', src: 'data:' + b.source.media_type + ';base64,' + b.source.data });
    }
    return parts.length ? { k: 'user', parts, uuid: o.uuid || null, queued: true } : null;
  }
  if (o.type === 'user' && o.message && !o.isMeta && !o.isCompactSummary && !o.isVisibleInTranscriptOnly) {
    const c = o.message.content, parts = [];
    if (typeof c === 'string') parts.push({ t: 'text', v: c });
    else if (Array.isArray(c)) for (const b of c) {
      if (!b) continue;
      if (b.type === 'text') parts.push({ t: 'text', v: b.text || '' });
      else if (b.type === 'image' && b.source && b.source.type === 'base64' && String(b.source.data || '').length < 5e6) parts.push({ t: 'img', src: 'data:' + b.source.media_type + ';base64,' + b.source.data });
      else if (b.type === 'tool_result') {
        let v = b.content;
        if (Array.isArray(v)) v = v.map((x) => (x && x.type === 'text' ? x.text : '[' + (x && x.type) + ']')).join('\n');
        parts.push({ t: 'result', id: b.tool_use_id, v: cut(v, 6000), err: !!b.is_error });
      }
    }
    if (parts.length) return { k: 'user', parts, mode: o.permissionMode || null, uuid: o.uuid || null };
    return o.permissionMode ? { k: 'meta', mode: o.permissionMode } : null;
  }
  if (o.type === 'assistant' && o.message && Array.isArray(o.message.content)) {
    const parts = [];
    for (const b of o.message.content) {
      if (!b) continue;
      if (b.type === 'text' && b.text) parts.push({ t: 'text', v: b.text });
      else if (b.type === 'tool_use') {
        const input = {};
        for (const [k, v] of Object.entries(b.input || {})) input[k] = typeof v === 'string' ? cut(v, 4000) : (JSON.stringify(v) || '').length > (b.name === 'TodoWrite' ? 20000 : 4000) ? '[…]' : v;
        parts.push({ t: 'tool', id: b.id, name: b.name, input });
      }
    }
    const model = o.message.model && o.message.model !== '<synthetic>' ? o.message.model : null;
    const effort = o.perTurnEffort || o.effort || null;
    const u = !o.isSidechain && o.message.usage; const ctx = u ? (u.input_tokens || 0) + (u.cache_creation_input_tokens || 0) + (u.cache_read_input_tokens || 0) : 0;
    return parts.length || model ? { k: 'assistant', parts, model, effort, ctx } : null;
  }
  return null;
}
const clTxChain = new Map();
// older history for long sessions: the 8 MB before `end`, following the live branch backwards
ipcMain.handle('cl-transcript-before', (_event, sessionId, end) => {
  try {
    const id = String(sessionId || ''); const file = clTxFiles.get(id);
    if (!/^[0-9a-zA-Z_-]{8,80}$/.test(id) || !file || !fs.existsSync(file)) return { error: 'not found' };
    const stop = Math.min(Math.max(0, Number(end) || 0), fs.statSync(file).size); if (!stop) return { records: [], start: 0 };
    // Like the first read: grow past image-heavy stretches (~1 MB a line) until the
    // page holds at least one of your prompts, up to 48 MB.
    let start, cut, objs;
    for (let span = 8 * 1024 * 1024; ; span = Math.min(span * 2, 48 * 1024 * 1024)) {
      start = Math.max(0, stop - span); const buf = Buffer.alloc(stop - start);
      const fd = fs.openSync(file, 'r'); try { fs.readSync(fd, buf, 0, buf.length, start); } finally { fs.closeSync(fd); }
      let nl = 0; cut = start;
      if (start > 0) { nl = buf.indexOf(10) + 1; cut = start + nl; }
      objs = []; for (const l of buf.subarray(nl).toString('utf8').split('\n')) { if (!l) continue; try { objs.push(JSON.parse(l)); } catch {} }
      const prompt = objs.some(clIsPrompt);
      if (!start || prompt || span >= 48 * 1024 * 1024) break;
    }
    const inChain = (o) => o && o.uuid && !o.isSidechain;
    const chain = clTxChain.get(file) || {}; const byId = new Map(); objs.forEach((o, i) => { if (inChain(o)) byId.set(o.uuid, i); });
    const live = new Set(); let pid = chain.headParent, earliest = objs.length;
    for (let guard = 0; pid && byId.has(pid) && guard < 1e6; guard++) { const i = byId.get(pid), o = objs[i]; live.add(o.uuid); earliest = i; pid = o.parentUuid || o.logicalParentUuid; }
    const kept = live.size ? objs.filter((o, i) => inChain(o) ? live.has(o.uuid) : i >= earliest) : objs.filter((o) => !o.isSidechain);
    chain.headParent = pid || null; clTxChain.set(file, chain);
    const records = []; for (const o of kept) { const r = clSlim(o); if (r) records.push(r); }
    return { records, start: cut };
  } catch (err) { return { error: String(err && err.message || err) }; }
});
// Sessions of other agents (Codex, Gemini, ...): their module reads its own history
// format and converts it to Claude-style entries; the chat gets the slimmed list, and
// `offset` is how many records it already has, so new messages append without a redraw.
const clOtherCache = new Map();
function otherTranscript(row, offset) {
  const h = getHarness(row.runtime);
  let file = null; try { file = transcriptPath(row); } catch {}
  let sig; try { const st = file && harnessIo.statOf(file); sig = st.size + ':' + st.mtimeMs; } catch { return { missing: true, offset: 0, records: [] }; }
  let c = clOtherCache.get(row.sessionId);
  if (!c || c.sig !== sig) {
    const entries = h.readEntries ? h.readEntries(file, row) : harnessIo.readJsonl(file);
    const records = [];
    for (const o of h.toViewerEntries(entries)) { const r = clSlim(o); if (r) records.push(r); }
    c = { sig, records }; clOtherCache.set(row.sessionId, c);
  }
  const from = Math.max(0, Number(offset) || 0);
  if (from > c.records.length) { clOtherCache.delete(row.sessionId); return { reset: true }; }
  return { offset: c.records.length, records: c.records.slice(from), fresh: from === 0, runtime: row.runtime };
}
// Agents Claude started from a session (the Agent tool: subagents, forks). Claude Code keeps each
// one's transcript next to the session: <id>/subagents/agent-<agentId>.jsonl, with a .meta.json
// holding the tool call it came from, its description, type, model and whether it finished.
// Each transcript is read once and then only from where it was last read.
const clAgentScan = new Map(); // jsonl path -> { size, steps, last, firstAt, lastAt }
function clAgentProgress(file) {
  let st; try { st = fs.statSync(file); } catch { return null; }
  let c = clAgentScan.get(file);
  if (!c || st.size < c.size) c = { size: 0, steps: 0, last: null, firstAt: null, lastAt: null };
  if (st.size > c.size) {
    const fd = fs.openSync(file, 'r');
    try {
      const len = st.size - c.size, buf = Buffer.alloc(len);
      fs.readSync(fd, buf, 0, len, c.size);
      const end = buf.lastIndexOf(10);
      if (end >= 0) {
        for (const line of buf.subarray(0, end).toString('utf8').split('\n')) {
          if (!line) continue;
          const ts = (line.match(/"timestamp":"([^"]+)"/) || [])[1];
          if (ts) { if (!c.firstAt) c.firstAt = ts; c.lastAt = ts; }
          if (line.indexOf('"tool_use"') < 0) continue;
          let o; try { o = JSON.parse(line); } catch { continue; }
          if (!o || o.type !== 'assistant') continue;
          for (const b of (o.message && o.message.content) || []) {
            if (!b || b.type !== 'tool_use') continue;
            c.steps++;
            const inp = b.input || {};
            const what = inp.command || inp.file_path || inp.pattern || inp.url || inp.query || inp.description || inp.skill || '';
            c.last = { name: b.name, what: String(what).split('\n')[0].slice(0, 200) };
          }
        }
        c.size += end + 1;
      }
    } finally { fs.closeSync(fd); }
  }
  clAgentScan.set(file, c);
  return c;
}
ipcMain.handle('cl-agents', (_event, sessionId) => {
  try {
    const id = String(sessionId || '');
    if (!/^[0-9a-zA-Z_-]{8,80}$/.test(id)) return [];
    let file = clTxFiles.get(id);
    if (!file) {
      if (fs.existsSync(PROJECTS_DIR)) for (const d of fs.readdirSync(PROJECTS_DIR)) { const f = path.join(PROJECTS_DIR, d, id + '.jsonl'); if (fs.existsSync(f)) { file = f; break; } }
      if (!file) return [];
      clTxFiles.set(id, file);
    }
    const dir = path.join(file.replace(/\.jsonl$/, ''), 'subagents');
    let names; try { names = fs.readdirSync(dir); } catch { return []; }
    const out = [];
    for (const n of names) {
      const m = n.match(/^agent-(.+)\.meta\.json$/);
      if (!m) continue;
      let meta; try { meta = JSON.parse(fs.readFileSync(path.join(dir, n), 'utf8')); } catch { continue; }
      if (!meta || !meta.toolUseId) continue;
      const p = clAgentProgress(path.join(dir, 'agent-' + m[1] + '.jsonl')) || {};
      out.push({
        agentId: m[1], toolUseId: meta.toolUseId, type: meta.agentType || '', description: meta.description || '',
        model: meta.model || '', finished: !!meta.finished, depth: meta.spawnDepth || 1,
        steps: p.steps || 0, last: p.last || null, startedAt: p.firstAt || null, updatedAt: p.lastAt || null,
      });
    }
    return out;
  } catch (err) { log.warn('[cl-agents]', err.message); return []; }
});
ipcMain.handle('cl-transcript', (_event, sessionId, offset) => {
  try {
    const id = String(sessionId || '');
    if (!/^[0-9a-zA-Z_-]{8,80}$/.test(id)) return { missing: true };
    const other = getCachedSession(id);
    if (other && other.runtime && other.runtime !== DEFAULT_HARNESS) return otherTranscript(other, offset);
    let file = clTxFiles.get(id);
    if (!file || !fs.existsSync(file)) {
      file = null;
      if (fs.existsSync(PROJECTS_DIR)) for (const d of fs.readdirSync(PROJECTS_DIR)) { const f = path.join(PROJECTS_DIR, d, id + '.jsonl'); if (fs.existsSync(f)) { file = f; break; } }
      if (!file) return { missing: true, offset: 0, records: [] };
      clTxFiles.set(id, file);
    }
    const size = fs.statSync(file).size;
    let start = Math.max(0, Number(offset) || 0), truncated = false;
    if (start > size) start = 0;
    // Opening a long chat reads only its end. 8 MB is plenty for text, but image reads
    // (a screenshot or video frame is ~1 MB per line) can fill it with a single turn's
    // tool results, leaving none of your messages. So the window grows until it holds
    // a few of your prompts, up to 48 MB.
    const TAIL = 8 * 1024 * 1024, TAIL_MAX = 48 * 1024 * 1024, WANT_PROMPTS = 4;
    const readWindow = (from, len) => {
      const buf = Buffer.alloc(len);
      const fd = fs.openSync(file, 'r');
      try { fs.readSync(fd, buf, 0, len, from); } finally { fs.closeSync(fd); }
      return buf;
    };
    let buf, last, objs, base = start;   // base: file position of buf[0]
    if (start === 0 && size > TAIL) {
      truncated = true;
      for (let span = TAIL; ; span = Math.min(span * 2, TAIL_MAX, size)) {
        start = base = size - span;
        buf = readWindow(start, span); last = buf.lastIndexOf(10);
        if (last < 0) return { offset: start, records: [] };
        // begin at a whole line, and report that as the start: "Show earlier" reads up to it
        const nl = start > 0 ? buf.indexOf(10) + 1 : 0;
        const lines = buf.subarray(nl, last).toString('utf8').split('\n');
        if (start > 0) start += nl; else truncated = false;
        objs = [];
        for (const l of lines) { if (!l) continue; try { objs.push(JSON.parse(l)); } catch {} }
        if (!start || span >= TAIL_MAX || objs.filter(clIsPrompt).length >= WANT_PROMPTS) break;
      }
    } else {
      if (start >= size) return { offset: size, records: [] };
      base = start;
      buf = readWindow(start, Math.min(size - start, 16 * 1024 * 1024)); last = buf.lastIndexOf(10);
      if (last < 0) return { offset: start, records: [] };
      objs = [];
      for (const l of buf.subarray(0, last).toString('utf8').split('\n')) { if (!l) continue; try { objs.push(JSON.parse(l)); } catch {} }
    }
    // Rewinds: the transcript keeps the abandoned branch, and the next prompt points back to an
    // earlier message. Follow the parent links so only the live branch is shown.
    const inChain = (o) => o && o.uuid && !o.isSidechain;
    let chain = clTxChain.get(file);
    if (start === 0 || truncated || !chain) {
      chain = { last: null, known: new Set() };
      const byId = new Map(); objs.forEach((o, i) => { if (inChain(o)) byId.set(o.uuid, i); });
      let lastIdx = -1; for (let i = objs.length - 1; i >= 0; i--) if (inChain(objs[i])) { lastIdx = i; break; }
      const live = new Set(); let earliest = lastIdx;
      for (let i = lastIdx, guard = 0; i >= 0 && guard < 1e6; guard++) {
        const o = objs[i]; live.add(o.uuid); earliest = i;
        const pid = o.parentUuid || o.logicalParentUuid; if (!pid || !byId.has(pid)) break;
        i = byId.get(pid);
      }
      const kept = lastIdx < 0 ? objs : objs.filter((o, i) => !inChain(o) || i < earliest || live.has(o.uuid));
      for (const o of kept) if (inChain(o)) { chain.known.add(o.uuid); chain.last = o.uuid; }
      // where the live branch continues into the part of the file not loaded yet (for "Show earlier")
      const firstLive = kept.find((o) => inChain(o)); chain.headParent = firstLive ? (firstLive.parentUuid || firstLive.logicalParentUuid || null) : null;
      clTxChain.set(file, chain);
      const records = []; for (const o of kept) { const r = clSlim(o); if (r) records.push(r); }
      return { offset: base + last + 1, records, truncated, start: truncated ? start : 0, fresh: true };
    }
    const records = [];
    for (const o of objs) {
      if (inChain(o)) {
        // a prompt that does not continue the last message is a rewind: start over on the new branch
        // (a null parent is a rewind to the very first message)
        if (clIsPrompt(o) && chain.last && o.parentUuid !== chain.last && (!o.parentUuid || chain.known.has(o.parentUuid))) { clTxChain.delete(file); return { reset: true }; }
        chain.known.add(o.uuid); chain.last = o.uuid;
      }
      const r = clSlim(o); if (r) records.push(r);
    }
    return { offset: base + last + 1, records, truncated };
  } catch (err) { return { error: String(err && err.message || err) }; }
});
ipcMain.handle('cl-reveal', (_event, target) => {
  try { const t = String(target || ''); if (t && fs.existsSync(t)) { require('electron').shell.showItemInFolder(t); return true; } } catch {}
  return false;
});
ipcMain.handle('clipboard-write-text', (_event, text) => {
  if (typeof text === 'string') clipboard.writeText(text);
});

// --- IPC: MCP bridge ---
ipcMain.on('mcp-diff-response', (_event, sessionId, diffId, action, editedContent) => {
  resolvePendingDiff(sessionId, diffId, action, editedContent);
});

ipcMain.handle('resolve-terminal-files', (_event, references, context) => resolveTerminalFiles(references, context));

ipcMain.handle('open-file-externally', async (_event, filePath, projectRoot) => {
  try {
    return { ok: true, ...await openFileExternally(filePath, projectRoot, shell) };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});

ipcMain.handle('read-file-for-panel', async (_event, filePath) => {
  try {
    return { ok: true, ...readPreviewFile(filePath) };
  } catch (err) {
    return { ok: false, error: err.message, code: err.code };
  }
});

ipcMain.handle('list-project-directory', async (_event, projectPath, relativePath) => {
  try {
    return { ok: true, entries: listProjectDirectory(projectPath, relativePath) };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});

ipcMain.handle('manage-project-entry', async (_event, projectPath, relativePath, action, newName) => {
  try {
    const result = await manageProjectEntry(projectPath, relativePath, action, newName, {
      shell,
      confirmTrash: async (filePath, isDirectory) => {
        const destination = process.platform === 'win32' ? 'Recycle Bin' : 'Trash';
        const choice = await dialog.showMessageBox(mainWindow, {
          type: 'question',
          message: `Move "${path.basename(filePath)}" to the ${destination}?`,
          detail: `${isDirectory ? 'The folder and its contents' : 'The file'} can be restored from the ${destination}. Open previews of this item will close; unsaved edits will be discarded.`,
          buttons: ['Cancel', `Move to ${destination}`], defaultId: 0, cancelId: 0,
          noLink: true,
        });
        return choice.response === 1;
      },
    });
    return { ok: true, ...result };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});

ipcMain.handle('read-project-file', async (_event, projectPath, relativePath) => {
  try {
    return { ok: true, ...readProjectFile(projectPath, relativePath) };
  } catch (err) {
    return { ok: false, error: err.message, code: err.code };
  }
});

ipcMain.handle('save-file-for-panel', async (_event, filePath, content) => {
  try {
    const resolved = path.resolve(filePath);
    if (!fs.existsSync(resolved)) return { ok: false, error: 'File does not exist' };
    fs.writeFileSync(resolved, content, 'utf8');
    return { ok: true };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});

// ── File Watching (for viewer panels) ────────────────────────────────
const fileWatchers = new Map(); // filePath → FSWatcher

ipcMain.handle('watch-file', (_event, filePath) => {
  const resolved = path.resolve(filePath);
  if (fileWatchers.has(resolved)) return { ok: true };
  try {
    let debounce = null;
    const watcher = fs.watch(resolved, (eventType) => {
      if (eventType !== 'change') return;
      if (debounce) clearTimeout(debounce);
      debounce = setTimeout(() => {
        if (mainWindow && !mainWindow.isDestroyed()) {
          mainWindow.webContents.send('file-changed', resolved);
        }
      }, 300);
    });
    fileWatchers.set(resolved, watcher);
    return { ok: true };
  } catch (err) {
    return { ok: false, error: err.message };
  }
});

ipcMain.handle('unwatch-file', (_event, filePath) => {
  const resolved = path.resolve(filePath);
  const watcher = fileWatchers.get(resolved);
  if (watcher) {
    watcher.close();
    fileWatchers.delete(resolved);
  }
  return { ok: true };
});

ipcMain.handle('get-projects', (_event, showArchived) => {
  try {
    const needsPopulate = !sessionIndexer.initialComplete && (!isCachePopulated() || !isSearchIndexPopulated());

    if (needsPopulate) {
      populateCacheViaWorker();
      return [];
    }

    // Pick up folders changed while the app was closed, or never indexed by an
    // older build, so sessions/worktrees don't silently go missing. Stat-gated,
    // so it's cheap when nothing has changed.
    reconcileCacheFromFilesystem();
    // Backstop for a dropped fs.watch event: a session waiting for its
    // transcript would otherwise stay stuck under its temporary id. Only runs
    // while something is actually waiting.
    if (hasPendingLaunches()) sweepPendingLaunches();
    return buildProjectsFromCache(showArchived);
  } catch (err) {
    console.error('Error listing projects:', err);
    return [];
  }
});

// --- IPC: get-plans ---
ipcMain.handle('get-plans', () => {
  try {
    if (!fs.existsSync(PLANS_DIR)) return [];
    const files = fs.readdirSync(PLANS_DIR).filter(f => f.endsWith('.md'));
    const plans = [];
    for (const file of files) {
      const filePath = path.join(PLANS_DIR, file);
      try {
        const stat = fs.statSync(filePath);
        const content = fs.readFileSync(filePath, 'utf8');
        const firstLine = content.split('\n').find(l => l.trim());
        const title = firstLine && firstLine.startsWith('# ')
          ? firstLine.slice(2).trim()
          : file.replace(/\.md$/, '');
        plans.push({ filename: file, title, modified: stat.mtime.toISOString() });
      } catch {}
    }
    plans.sort((a, b) => new Date(b.modified) - new Date(a.modified));

    // Index plans for FTS
    try {
      deleteSearchType('plan');
      upsertSearchEntries(plans.map(p => ({
        id: p.filename, type: 'plan', folder: null,
        title: p.title,
        body: fs.readFileSync(path.join(PLANS_DIR, p.filename), 'utf8'),
      })));
    } catch {}

    return plans;
  } catch (err) {
    console.error('Error reading plans:', err);
    return [];
  }
});

// --- IPC: read-plan ---
ipcMain.handle('read-plan', (_event, filename) => {
  try {
    const filePath = path.join(PLANS_DIR, path.basename(filename));
    const content = fs.readFileSync(filePath, 'utf8');
    return { content, filePath };
  } catch (err) {
    console.error('Error reading plan:', err);
    return { content: '', filePath: '' };
  }
});

// --- IPC: save-plan ---
ipcMain.handle('save-plan', (_event, filePath, content) => {
  try {
    const resolved = path.resolve(filePath);
    if (!resolved.startsWith(PLANS_DIR)) {
      return { ok: false, error: 'path outside plans directory' };
    }
    fs.writeFileSync(resolved, content, 'utf8');
    return { ok: true };
  } catch (err) {
    console.error('Error saving plan:', err);
    return { ok: false, error: err.message };
  }
});

// --- IPC: get-stats ---
ipcMain.handle('get-stats', () => {
  if (!harnessEnabled(DEFAULT_HARNESS)) return null;
  try {
    if (!fs.existsSync(STATS_CACHE_PATH)) return null;
    const raw = fs.readFileSync(STATS_CACHE_PATH, 'utf8');
    return JSON.parse(raw);
  } catch (err) {
    console.error('Error reading stats cache:', err);
    return null;
  }
});

// --- IPC: refresh-stats ---
let statsRefreshInFlight = null;
ipcMain.handle('refresh-stats', async () => {
  if (!harnessEnabled(DEFAULT_HARNESS)) return { stats: null, usage: {} };
  if (statsRefreshInFlight) return statsRefreshInFlight;

  statsRefreshInFlight = (async () => {
    const usagePromise = fetchAndTransformUsage().catch(() => ({}));
    const result = await refreshStatsCache(STATS_CACHE_PATH, () => {
      const globalSettings = getSetting('global') || {};
      const profile = resolveShell(globalSettings.shellProfile || SETTING_DEFAULTS.shellProfile);
      return runStatsCommand({
        spawn: (...args) => pty.spawn(...args),
        shell: profile.path,
        args: shellArgs(profile.path, 'claude "/stats"', profile.args || []),
        options: {
          name: 'xterm-256color', cols: 120, rows: 40, cwd: os.homedir(),
          env: {
            ...cleanPtyEnv,
            TERM: 'xterm-256color', COLORTERM: 'truecolor',
            TERM_PROGRAM: 'iTerm.app', TERM_PROGRAM_VERSION: '3.6.6',
            FORCE_COLOR: '3', ITERM_SESSION_ID: '1',
          },
        },
      });
    });
    if (result.statsError) log.warn('Error refreshing stats:', result.statsError);
    return { ...result, usage: await usagePromise || {} };
  })();
  try { return await statsRefreshInFlight; }
  finally { statsRefreshInFlight = null; }
});

// Window buttons (Windows draws them over the title bar): follow the app's mode colours.
ipcMain.on('set-titlebar-colors', (e, c) => {
  try {
    const ok = (v) => typeof v === 'string' && /^#[0-9a-f]{6}$/i.test(v.trim());
    if (process.platform !== 'win32' || !mainWindow || mainWindow.isDestroyed() || !c || !ok(c.color) || !ok(c.symbolColor)) return;
    mainWindow.setTitleBarOverlay({ color: c.color.trim(), symbolColor: c.symbolColor.trim(), height: 46 });
  } catch (err) { log.warn('[titlebar] ' + (err?.message || err)); }
});

// --- IPC: get-usage (lightweight, API-only, no PTY) ---
// One request shared by every caller, and a good answer reused for 30 s, so the sidebar meters and
// the status bar asking at once don't double the calls and get rate-limited.
let usageInFlight = null, usageGood = null, usageGoodAt = 0;
ipcMain.handle('get-usage', async () => {
  if (!harnessEnabled(DEFAULT_HARNESS)) return {};
  if (usageGood && Date.now() - usageGoodAt < 30000) return usageGood;
  if (!usageInFlight) {
    usageInFlight = (async () => {
      try {
        const u = await fetchAndTransformUsage() || {};
        if (u && Array.isArray(u.limits) && u.limits.length) { usageGood = u; usageGoodAt = Date.now(); }
        return u;
      } catch (err) {
        log.error('Error fetching usage:', err);
        return {};
      } finally { usageInFlight = null; }
    })();
  }
  return usageInFlight;
});

// --- IPC: get-codex-usage --- (same idea for the codex account)
ipcMain.handle('get-codex-usage', async () => {
  // Nothing is fetched for a CLI the user switched off, or one that was never
  // signed in — no request, no error surfaced.
  if (!harnessEnabled('codex')) return {};
  try {
    return await codexAuth.fetchAndTransformUsage() || {};
  } catch (err) {
    log.error('Error fetching codex usage:', err);
    return {};
  }
});

// --- IPC: get-memories ---
function folderToShortPath(folder) {
  // Convert "-Users-me-dev-my-app" → "dev/my-app"
  const parts = folder.replace(/^-/, '').split('-');
  const meaningful = parts.filter(Boolean);
  return meaningful.slice(-2).join('/');
}

/** Scan a directory for .md files (non-recursive). Returns array of { filename, filePath, modified }. */
function scanMdFiles(dir) {
  const results = [];
  try {
    if (!fs.existsSync(dir)) return results;
    const entries = fs.readdirSync(dir, { withFileTypes: true });
    for (const e of entries) {
      if (e.isFile() && e.name.endsWith('.md')) {
        const fp = path.join(dir, e.name);
        const content = fs.readFileSync(fp, 'utf8').trim();
        if (content) {
          const stat = fs.statSync(fp);
          results.push({ filename: e.name, filePath: fp, modified: stat.mtime.toISOString() });
        }
      }
    }
  } catch {}
  return results;
}

ipcMain.handle('get-memories', () => {
  const global = getSetting('global') || {};
  const hiddenProjects = new Set(global.hiddenProjects || []);

  // --- Global files ---
  const globalFiles = scanMdFiles(CLAUDE_DIR).map(f => ({ ...f, displayPath: '~/.claude' }));

  // --- Per-project files ---
  const projects = [];
  try {
    if (fs.existsSync(PROJECTS_DIR)) {
      const folders = fs.readdirSync(PROJECTS_DIR, { withFileTypes: true })
        .filter(d => d.isDirectory() && d.name !== '.git')
        .map(d => d.name);

      for (const folder of folders) {
        const folderPath = path.join(PROJECTS_DIR, folder);
        const projectPath = deriveProjectPath(folderPath, folder);
        if (projectPath && hiddenProjects.has(projectPath)) continue;

        // Use same 2-deep short path as Sessions tab (e.g. "dev/my-app")
        // Splits on both separators — `cwd` is backslash-separated on Windows,
        // where splitting on '/' alone left the whole path as one segment.
        const shortName = projectPath
          ? projectPath.split(/[\\/]/).filter(Boolean).slice(-2).join('/')
          : folderToShortPath(folder);
        const files = [];
        const seenPaths = new Set();

        // 1. ~/.claude/projects/{folder}/ — claude-home .md files
        const claudeHomeFiles = scanMdFiles(folderPath);
        for (const f of claudeHomeFiles) {
          files.push({ ...f, displayPath: '~/.claude', source: 'claude-home' });
          seenPaths.add(f.filePath);
        }
        // memory/MEMORY.md
        const memoryDir = path.join(folderPath, 'memory');
        const memoryFiles = scanMdFiles(memoryDir);
        for (const f of memoryFiles) {
          files.push({ ...f, displayPath: '~/.claude', source: 'claude-home' });
          seenPaths.add(f.filePath);
        }

        // 2. {projectPath}/ — project root CLAUDE.md, agents.md
        if (projectPath) {
          for (const name of ['CLAUDE.md', 'GEMINI.md', 'agents.md']) {
            const fp = path.join(projectPath, name);
            try {
              if (fs.existsSync(fp)) {
                const content = fs.readFileSync(fp, 'utf8').trim();
                if (content && !seenPaths.has(fp)) {
                  const stat = fs.statSync(fp);
                  files.push({ filename: name, filePath: fp, modified: stat.mtime.toISOString(), displayPath: shortName + '/', source: 'project' });
                  seenPaths.add(fp);
                }
              }
            } catch {}
          }

          // 3. {projectPath}/.claude/ — commands/*.md and other .md files
          const dotClaudeDir = path.join(projectPath, '.claude');
          const dotClaudeFiles = scanMdFiles(dotClaudeDir);
          for (const f of dotClaudeFiles) {
            if (!seenPaths.has(f.filePath)) {
              files.push({ ...f, displayPath: shortName + '/.claude/', source: 'project' });
              seenPaths.add(f.filePath);
            }
          }
          // commands/*.md
          const commandsDir = path.join(dotClaudeDir, 'commands');
          const commandFiles = scanMdFiles(commandsDir);
          for (const f of commandFiles) {
            if (!seenPaths.has(f.filePath)) {
              files.push({ ...f, displayPath: shortName + '/.claude/commands/', source: 'project' });
              seenPaths.add(f.filePath);
            }
          }
        }

        if (files.length > 0) {
          projects.push({ folder, projectPath: projectPath || '', shortName, files });
        }
      }
    }
  } catch (err) {
    console.error('Error scanning memories:', err);
  }

  // Sort projects by most recent file modified date
  projects.sort((a, b) => {
    const aMax = Math.max(...a.files.map(f => new Date(f.modified).getTime()));
    const bMax = Math.max(...b.files.map(f => new Date(f.modified).getTime()));
    return bMax - aMax;
  });

  const result = { global: { files: globalFiles }, projects };

  // Index all files for FTS
  try {
    deleteSearchType('memory');
    const allFiles = [
      ...globalFiles.map(f => ({ ...f, label: 'Global' })),
      ...projects.flatMap(p => p.files.map(f => ({ ...f, label: p.shortName }))),
    ];
    upsertSearchEntries(allFiles.map(f => ({
      id: f.filePath, type: 'memory', folder: null,
      title: f.label + ' ' + f.filename,
      body: fs.readFileSync(f.filePath, 'utf8'),
    })));
  } catch {}

  return result;
});

// --- IPC: read-memory ---
// Same rules as read-memory, but says when the read failed so the editor never saves over a file it couldn't read.
ipcMain.handle('rl-read-md', (_event, filePath) => {
  try {
    const resolved = path.resolve(String(filePath || ''));
    if (!resolved.endsWith('.md')) return { error: 'Not a markdown file' };
    if (!fs.existsSync(resolved)) return { ok: true, text: '', missing: true };
    return { ok: true, text: fs.readFileSync(resolved, 'utf8') };
  } catch (err) { return { error: err.message }; }
});
ipcMain.handle('read-memory', (_event, filePath) => {
  try {
    const resolved = path.resolve(filePath);
    // Allow paths under ~/.claude/ or any .md file that exists
    if (!resolved.endsWith('.md')) return '';
    if (!resolved.startsWith(CLAUDE_DIR) && !fs.existsSync(resolved)) return '';
    return fs.readFileSync(resolved, 'utf8');
  } catch (err) {
    console.error('Error reading memory file:', err);
    return '';
  }
});

// --- IPC: save-memory ---
ipcMain.handle('save-memory', (_event, filePath, content) => {
  try {
    const resolved = path.resolve(filePath);
    if (!resolved.endsWith('.md')) return { ok: false, error: 'not a .md file' };
    if (!fs.existsSync(resolved)) return { ok: false, error: 'file does not exist' };
    fs.writeFileSync(resolved, content, 'utf8');
    return { ok: true };
  } catch (err) {
    console.error('Error saving memory file:', err);
    return { ok: false, error: err.message };
  }
});

// --- IPC: search ---
ipcMain.handle('search-session-ids', (_event, query, sessionIds) => {
  if (typeof query !== 'string' || !Array.isArray(sessionIds) || sessionIds.some(id => typeof id !== 'string')) return [];
  return dbModule.searchSessionIds(query, sessionIds);
});

ipcMain.handle('search', (_event, type, query, titleOnly) => {
  return searchByType(type, query, 50, !!titleOnly);
});

// --- IPC: settings ---
ipcMain.handle('get-setting', (_event, key) => {
  return getSetting(key);
});

ipcMain.handle('set-setting', (_event, key, value) => {
  const beforeSet = key === 'global' ? disabledHarnessIds() : null;
  const before = beforeSet ? [...beforeSet].sort().join(',') : null;

  if (key === 'global' && Array.isArray(value?.disabledHarnesses)) {
    // At least one CLI has to stay on, or the app has nothing to show and no
    // way to start anything. The settings panel already prevents this; this is
    // the guard for any other writer. The id that was just switched off is the
    // one refused, which is what the UI does too.
    const launchable = allHarnesses().filter(h => h.buildLaunchArgs).map(h => h.id);
    const disabled = new Set(value.disabledHarnesses);
    if (launchable.length && launchable.every(id => disabled.has(id))) {
      const justAdded = launchable.filter(id => disabled.has(id) && !beforeSet.has(id));
      const keep = justAdded[0] || launchable[0];
      log.warn(`[harness-toggle] refusing to disable every CLI; keeping ${keep} on`);
      value = { ...value, disabledHarnesses: value.disabledHarnesses.filter(id => id !== keep) };
    }
  }

  setSetting(key, value);
  if (key === 'global') applyUpdatePref();

  if (key === 'global') {
    const after = [...disabledHarnessIds()].sort().join(',');
    if (before !== after) {
      // Something was switched on or off. Watchers follow the new set, and a
      // reconcile picks up whatever a newly-enabled harness did while it was
      // being ignored — incremental, because its cached rows were kept and the
      // folder mtime gate re-reads only what actually changed.
      stopHarnessWatchers();
      startHarnessWatchers();
      try { projectsWatcher?.close(); } catch {}
      projectsWatcher = null;
      startProjectsWatcher();
      try { reconcileCacheFromFilesystem(); } catch (err) { log.error('[harness-toggle]', err.message); }
      notifyRendererProjectsChanged();
      // The status bar quota gauge only re-reads on a 5-minute timer, so
      // without this a switched-off CLI keeps its bars until the next tick.
      if (mainWindow && !mainWindow.isDestroyed()) {
        mainWindow.webContents.send('harnesses-changed');
      }
    }
  }
  return { ok: true };
});

const SETTING_DEFAULTS = {
  permissionMode: null,
  dangerouslySkipPermissions: false,
  worktree: false,
  worktreeName: '',
  chrome: false,
  preLaunchCmd: '',
  addDirs: '',
  // Claude's model and effort. Empty leaves the choice to claude.
  model: '',
  effort: '',
  // 'on' starts every Claude session with Remote Control, so it can be picked up from the Claude app on a phone
  remoteControl: '',
  visibleSessionCount: 5,
  sidebarWidth: 340,
  terminalTheme: 'relay',
  mcpEmulation: false,
  shellProfile: 'auto',
  // Codex equivalents of the permission settings above. Kept separate because
  // the vocabularies do not map: codex has no permission modes, and Claude has
  // no sandbox policy. An empty value means "leave it to codex's own config".
  // The app starts on workspace-write: a project's attached folders only reach
  // codex under that sandbox, and read-only sessions cannot do the work.
  codexSandbox: 'workspace-write',
  codexApproval: '',
  codexModel: '',
  codexEffort: '',
};

// --- Harness enablement ---
//
// A disabled harness is not scanned, not watched, not listed as something to
// start, and its sessions are hidden. Its cached rows are deliberately KEPT:
// re-enabling then costs an incremental reconcile rather than a full re-index,
// and nothing is lost if the toggle was a mistake.
function disabledHarnessIds() {
  const global = getSetting('global') || {};
  return new Set(global.disabledHarnesses || []);
}

function harnessEnabled(id) {
  return !disabledHarnessIds().has(id || DEFAULT_HARNESS);
}

// --- IPC: harnesses --- (which CLIs this machine has, and which are switched on)
ipcMain.handle('get-harnesses', () => {
  const disabled = disabledHarnessIds();
  return allHarnesses()
    .filter(h => h.buildLaunchArgs)
    .map(h => ({ id: h.id, label: h.label, enabled: !disabled.has(h.id), available: (() => { try { return !!h.available(); } catch { return false; } })() }));
});

// Codex's model catalog, for model suggestions and the per-model reasoning
// efforts in session settings.
ipcMain.handle('get-codex-models', () => getHarness('codex')?.readModelCatalog?.() || []);

ipcMain.handle('get-shell-profiles', () => {
  _shellProfiles = null; // refresh on each request
  return getShellProfiles();
});

function effectiveSettings(projectPath) {
  const global = getSetting('global') || {};
  const project = projectPath ? (getSetting('project:' + projectPath) || {}) : {};
  return resolveEffectiveSettings(SETTING_DEFAULTS, global, project);
}

ipcMain.handle('get-effective-settings', (_event, projectPath) => effectiveSettings(projectPath));

// --- IPC: get-active-sessions ---
ipcMain.handle('get-active-sessions', () => {
  const active = [];
  for (const [sessionId, session] of activeSessions) {
    if (!session.exited) active.push(sessionId);
  }
  return active;
});

// --- IPC: get-active-terminals --- (plain terminal sessions for renderer restore)
ipcMain.handle('get-active-terminals', () => {
  const terminals = [];
  for (const [sessionId, session] of activeSessions) {
    if (!session.exited && session.isPlainTerminal) {
      terminals.push({
        sessionId,
        projectPath: session.projectPath,
        projectId: session.projectId || null,
        trackId: session.trackId || null,
      });
    }
  }
  return terminals;
});

// --- IPC: stop-session ---
ipcMain.handle('stop-session', (_event, sessionId) => {
  const session = activeSessions.get(sessionId);
  if (!session || session.exited) return { ok: false, error: 'not running' };
  session.stopRequested = true;
  session.pty.kill();
  return { ok: true };
});

// --- IPC: toggle-star ---
ipcMain.handle('toggle-star', (_event, sessionId) => {
  const starred = toggleStar(sessionId);
  return { starred };
});

// --- IPC: rename-session ---
ipcMain.handle('rename-session', (_event, sessionId, name) => {
  setName(sessionId, name || null);
  // Update search index title to include the new name
  const cached = getCachedSession(sessionId);
  const summary = cached?.summary || '';
  updateSearchTitle(sessionId, 'session', (name ? name + ' ' : '') + summary);
  return { name: name || null };
});

function readSessionViewerEntries(row) {
  // The harness owns its transcript naming and its on-disk format. Normalize
  // here so neither transcript consumer needs runtime-specific branches.
  const jsonlPath = transcriptPath(row);
  const harness = getHarness(row.runtime);
  const entries = harness.readEntries ? harness.readEntries(jsonlPath, row) : harnessIo.readJsonl(jsonlPath);
  return harness.toViewerEntries(entries);
}

ipcMain.handle('read-session-jsonl', (_event, sessionId) => {
  const row = getCachedSession(sessionId);
  if (!row) return { error: 'Session not found in cache' };
  try {
    return { entries: readSessionViewerEntries(row) };
  } catch (err) {
    return { error: err.message };
  }
});

ipcMain.handle('get-session-last-message', (_event, sessionId) => {
  const row = getCachedSession(sessionId);
  if (!row) return { error: 'Session not found in cache' };
  try {
    const { text, truncated } = lastAssistantMessage(readSessionViewerEntries(row));
    return { text, truncated };
  } catch (err) {
    return { error: err.message };
  }
});

// --- IPC: archive-session ---

ipcMain.handle('archive-session', (_event, sessionId, archived) => {
  const val = archived ? 1 : 0;
  setArchived(sessionId, val);
  return { archived: val };
});

// --- IPC: open-terminal ---
/** The model and effort of a transcript's latest assistant turn, read from its tail. */
function lastModelAndEffort(tp) {
  const out = { model: null, effort: null };
  if (!tp) return out;
  let fd;
  try {
    fd = fs.openSync(tp, 'r');
    const size = fs.fstatSync(fd).size;
    // read backwards in 1 MB chunks; a line cut by a chunk edge is carried into the next
    // (earlier) chunk, so long lines are parsed whole
    let carry = Buffer.alloc(0);
    for (let end = size, tries = 0; end > 0 && tries < 16 && !out.model; tries++) {
      const len = Math.min(1024 * 1024, end), chunk = Buffer.alloc(len);
      fs.readSync(fd, chunk, 0, len, end - len);
      end -= len;
      const buf = Buffer.concat([chunk, carry]);
      const first = end > 0 ? buf.indexOf(10) : -1;   // bytes before it may belong to a longer line
      carry = first >= 0 ? buf.subarray(0, first) : Buffer.alloc(0);
      const lines = buf.subarray(first + 1).toString('utf8').split('\n');
      for (let i = lines.length - 1; i >= 0 && !out.model; i--) {
        const l = lines[i];
        if (!l.includes('"type":"assistant"')) continue;
        try {
          const o = JSON.parse(l);
          if (o.type !== 'assistant' || o.isSidechain) continue;
          const m = o.requestedModel || o.message?.model;
          if (!m || m === '<synthetic>') continue;
          out.model = String(m);
          const e = o.perTurnEffort || o.effort;
          if (e) out.effort = String(e);
        } catch {}
      }
      if (first < 0 && end > 0) carry = buf;   // no line break in this chunk at all: keep growing it
    }
  } catch {} finally { if (fd !== undefined) try { fs.closeSync(fd); } catch {} }
  return out;
}

ipcMain.handle('open-terminal', async (_event, sessionId, projectPath, isNew, sessionOptions) => {
  if (!mainWindow) return { ok: false, error: 'no window' };

  const isPlainTerminal = sessionOptions?.type === 'terminal';
  if (shouldBlockArchivedSession({
    isNew,
    isPlainTerminal,
    archived: getMeta(sessionId)?.archived,
  })) {
    return { ok: false, error: 'Session is archived. Unarchive it before resuming.' };
  }

  // Reattach to existing session
  if (activeSessions.has(sessionId)) {
    const session = activeSessions.get(sessionId);
    session.rendererAttached = true;
    session.firstResize = !session.isPlainTerminal;

    // If TUI is in alternate screen mode, send escape to switch into it
    if (session.altScreen && !session.isPlainTerminal) {
      mainWindow.webContents.send('terminal-data', sessionId, '\x1b[?1049h');
    }

    // Send buffered output for reattach
    for (const chunk of session.outputBuffer) {
      mainWindow.webContents.send('terminal-data', sessionId, chunk);
    }

    if (!session.isPlainTerminal) {
      // Hide cursor after buffer replay — the live PTY stream or resize nudge
      // will re-show it at the correct position, avoiding a stale cursor artifact
      mainWindow.webContents.send('terminal-data', sessionId, '\x1b[?25l');
    }

    return { ok: true, reattached: true, mcpActive: !!session.mcpServer };
  }

  // Spawn new PTY
  if (!fs.existsSync(projectPath)) {
    return { ok: false, error: `project directory no longer exists: ${projectPath}` };
  }

  // A session that never wrote a transcript cannot be resumed — the CLI has no
  // record of the id, and asking it to resume one produces an error the user
  // can do nothing about ("No saved session found with ID ..."). Start it
  // fresh instead, which is what re-opening a session that never got going
  // means in practice.
  const cachedSession = getCachedSession(sessionId);
  // a cached Claude row whose file has since gone counts as never written, too
  let transcriptGone = false;
  if (cachedSession && !isNew && !isPlainTerminal && (!cachedSession.runtime || cachedSession.runtime === 'claude')) {
    try { const tp = getHarness('claude').transcriptPath(cachedSession); transcriptGone = !!tp && !fs.existsSync(tp); } catch {}
  }
  const startFresh = shouldStartFresh({
    isNew,
    isPlainTerminal,
    hasCachedSession: !!cachedSession && !transcriptGone,
  });
  if (startFresh && !isNew && !isPlainTerminal) {
    log.info(`[open-terminal] ${sessionId} has no transcript; starting a new session instead of resuming`);
  }

  // A session that belongs to a project gets the project folder and every
  // attached folder as extra directories, so the brief loads wherever it
  // starts and the agent can edit the repos. New sessions say which project
  // in their options; resumed ones are looked up by their assignment.
  let projectEnv = {};
  // A fork of a project session belongs to the same project and track, even
  // when it is started from the Sessions tab where no project is in play.
  if (!isPlainTerminal && sessionOptions?.forkFrom && !sessionOptions.projectId) {
    const source = getMeta(sessionOptions.forkFrom);
    if (source?.projectId) sessionOptions = { ...sessionOptions, projectId: source.projectId, trackId: source.trackId || null };
  }
  if (!isPlainTerminal) {
    const launchProjectId = sessionOptions?.projectId || getMeta(sessionId)?.projectId || null;
    if (launchProjectId) {
      try {
        const ctx = projects.launchContext(launchProjectId, projectPath);
        if (ctx && ctx.addDirs.length) {
          sessionOptions = { ...(sessionOptions || {}), addDirs: projects.mergeAddDirs(sessionOptions?.addDirs, ctx.addDirs) };
          projectEnv = ctx.env;
        }
        // A project worktree is already the isolated checkout; asking Claude
        // for another one on top of it would nest worktrees.
        if (ctx?.worktree && sessionOptions?.worktree) {
          sessionOptions = { ...sessionOptions };
          delete sessionOptions.worktree;
          delete sessionOptions.worktreeName;
        }
      } catch (err) {
        log.error('[projects] launch context failed', err);
      }
    }
  }

  // Resuming (or forking) a Claude session keeps the model and effort it was
  // last using. Starting it on the default instead switches the model under
  // an existing conversation, which re-reads the whole chat without the
  // prompt cache — paid for, and never shown in the chat.
  if (!isPlainTerminal && (!startFresh || sessionOptions?.forkFrom)) {
    try {
      const fromId = sessionOptions?.forkFrom || sessionId;
      const row = getCachedSession(fromId);
      if (row && (!row.runtime || row.runtime === 'claude')) {
        const last = lastModelAndEffort(getHarness('claude').transcriptPath(row));
        const so = sessionOptions || {};
        // the default alias already names this model family ("opus" for claude-opus-…, maybe
        // with [1m]): keep it, so a 1M-context default is not narrowed to the bare id
        const family = (m) => (String(m || '').toLowerCase().match(/opus|sonnet|haiku|fable/) || [''])[0];
        const keepModel = so.explicitModel || !last.model || (so.model && family(so.model) && family(so.model) === family(last.model));
        const keepEffort = so.explicitEffort || !last.effort;
        if (!keepModel || !keepEffort) {
          sessionOptions = { ...so };
          if (!keepModel) sessionOptions.model = last.model;
          if (!keepEffort) sessionOptions.effort = last.effort;
          log.info(`[launch] ${fromId}: keeping model ${last.model || '-'} / effort ${last.effort || '-'}`);
        }
      }
    } catch (err) { log.warn('[launch] could not read the session model', err?.message || err); }
  }

  // Which CLI drives this session. The cached row is authoritative for anything
  // that already exists on disk; the caller only gets to say for a brand-new
  // session, which has no row yet.
  const runtimeId = isPlainTerminal
    ? null
    : (cachedSession?.runtime || sessionOptions?.runtime || DEFAULT_HARNESS);
  const harness = runtimeId ? getHarness(runtimeId) : null;
  const isClaudeSession = runtimeId === DEFAULT_HARNESS;

  if (harness && !harness.buildLaunchArgs) {
    return { ok: false, error: `${harness.label} sessions cannot be launched yet` };
  }

  // Resolve shell profile from effective settings
  const effectiveProfileId = (() => {
    const global = getSetting('global') || {};
    const project = projectPath ? (getSetting('project:' + projectPath) || {}) : {};
    let profileId = SETTING_DEFAULTS.shellProfile;
    if (global.shellProfile !== undefined && global.shellProfile !== null) profileId = global.shellProfile;
    if (project.shellProfile !== undefined && project.shellProfile !== null) profileId = project.shellProfile;
    return profileId;
  })();
  // WSL profiles only work for plain terminals — Claude CLI sessions need the
  // Windows shell because session data lives on the Windows filesystem.
  const requestedProfile = resolveShell(effectiveProfileId);
  const shellProfile = (isWslShell(requestedProfile.path) && !isPlainTerminal)
    ? resolveShell('auto')
    : requestedProfile;
  const shell = shellProfile.path;
  const shellExtraArgs = [...(shellProfile.args || [])];
  const isWsl = isWslShell(shell);
  // For WSL, convert Windows path to /mnt/ path and pass via --cd;
  // the spawn cwd must remain a valid Windows path for wsl.exe itself.
  if (isWsl) {
    const wslCwd = windowsToWslPath(projectPath);
    shellExtraArgs.unshift('--cd', wslCwd);
  }
  log.info(`[shell] profile=${shellProfile.id} shell=${shell} args=${JSON.stringify(shellExtraArgs)}`);

  let knownJsonlFiles = new Set();
  let sessionSlug = null;
  let projectFolder = null;

  if (isClaudeSession) {
    // Snapshot existing .jsonl files before spawning (for new session + fork/plan detection)
    projectFolder = encodeProjectPath(projectPath);
    const claudeProjectDir = path.join(PROJECTS_DIR, projectFolder);
    if (fs.existsSync(claudeProjectDir)) {
      try {
        knownJsonlFiles = new Set(
          fs.readdirSync(claudeProjectDir).filter(f => f.endsWith('.jsonl'))
        );
      } catch {}
    }

    // Read slug from the session's jsonl file (for plan-accept detection)
    if (!startFresh) {
      try {
        const jsonlPath = path.join(claudeProjectDir, sessionId + '.jsonl');
        const head = readHead(jsonlPath, 8192);
        const firstLines = head.split('\n').filter(Boolean);
        for (const line of firstLines) {
          const entry = JSON.parse(line);
          if (entry.slug) { sessionSlug = entry.slug; break; }
        }
      } catch {}
    }
  }

  let ptyProcess;
  let mcpServer = null;
  try {
    if (isPlainTerminal) {
      // Plain terminal: interactive login shell, no claude command
      // Do not inherit Claude Code's nested-session marker if Relay was
      // itself launched from Claude; this is the user's shell and `claude`
      // should resolve normally from their profile/PATH.
      const terminalEnv = {
        ...cleanPtyEnv,
        TERM: 'xterm-256color', COLORTERM: 'truecolor', TERM_PROGRAM: 'iTerm.app', TERM_PROGRAM_VERSION: '3.6.6', FORCE_COLOR: '3', ITERM_SESSION_ID: '1',
      };
      delete terminalEnv.CLAUDECODE;
      ptyProcess = pty.spawn(shell, shellArgs(shell, undefined, shellExtraArgs), {
        name: 'xterm-256color',
        cols: 120,
        rows: 30,
        cwd: isWsl ? os.homedir() : projectPath,
        env: terminalEnv,
      });
    } else {
      // Argv is built by the harness and quoted here, so a value can never be
      // spliced into the command line as shell syntax.
      const cliArgs = harness.buildLaunchArgs({
        sessionId, isNew: startFresh, options: sessionOptions,
      });

      let claudeCmd = harness.launchBinary ? harness.launchBinary() : harness.binary;
      if (cliArgs.length) claudeCmd += ' ' + quoteArgvForShell(shell, cliArgs);

      // customArgs is raw shell too, like preLaunchCmd below: the user's shell
      // does the quoting, e.g. --settings '{"outputStyle": "Learning"}'
      if (sessionOptions?.customArgs) {
        const custom = String(sessionOptions.customArgs);
        if (/[\r\n]/.test(custom)) {
          return { ok: false, error: 'customArgs must not contain newlines' };
        }
        claudeCmd += ' ' + custom;
      }

      // preLaunchCmd is raw shell by design (e.g. "aws-vault exec profile --") — block newlines only
      if (sessionOptions?.preLaunchCmd) {
        const pre = String(sessionOptions.preLaunchCmd);
        if (/[\r\n]/.test(pre)) {
          return { ok: false, error: 'preLaunchCmd must not contain newlines' };
        }
        claudeCmd = pre + ' ' + claudeCmd;
      }

      // IDE emulation (Claude sends diffs/file opens to the old file panel) is
      // off unless a launch explicitly asks for it: Relay answers edits in chat.
      if (isClaudeSession && sessionOptions?.mcpEmulation === true) {
        try {
          mcpServer = await startMcpServer(sessionId, [projectPath], mainWindow, log);
          claudeCmd += ' --ide';
        } catch (err) {
          log.error(`[mcp] Failed to start MCP server for ${sessionId}: ${err.message}`);
        }
      }

      const ptyEnv = {
        ...cleanPtyEnv,
        TERM: 'xterm-256color', COLORTERM: 'truecolor',
        TERM_PROGRAM: 'iTerm.app', TERM_PROGRAM_VERSION: '3.6.6', FORCE_COLOR: '3', ITERM_SESSION_ID: '1',
        ...projectEnv,
      };
      // A harness that cannot be told its session id up front gets to stamp the
      // environment instead, so its transcript can be recognised afterwards.
      if (startFresh && harness.launchEnv) Object.assign(ptyEnv, harness.launchEnv(sessionId));
      try { // clClassicScreen
        const clKeep = require('path').join(require('os').homedir(), '.relay-session-manager', 'keep-fullscreen');
        if (!('CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN' in ptyEnv) && !require('fs').existsSync(clKeep)) ptyEnv.CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN = '1';
      } catch {}
      if (mcpServer) {
        ptyEnv.CLAUDE_CODE_SSE_PORT = String(mcpServer.port);
      }

      log.info(`[launch] ${runtimeId}: ${claudeCmd}`);
      ptyProcess = pty.spawn(shell, shellArgs(shell, claudeCmd, shellExtraArgs), {
        name: 'xterm-256color',
        cols: 120,
        rows: 30,
        cwd: isWsl ? os.homedir() : projectPath,
        // TERM_PROGRAM=iTerm.app: Claude Code checks this to decide whether to emit
        // OSC 9 notifications (e.g. "needs your attention"). Without it, the packaged
        // app's minimal Electron environment won't trigger those sequences.
        env: ptyEnv,
      });

    }
  } catch (err) {
    return { ok: false, error: `Error spawning PTY: ${err.message}` };
  }

  const session = {
    pty: ptyProcess, rendererAttached: true, exited: false,
    outputBuffer: [], outputBufferSize: 0, altScreen: false,
    projectPath, firstResize: true,
    projectFolder, knownJsonlFiles, sessionSlug,
    isPlainTerminal, runtime: runtimeId, forkFrom: sessionOptions?.forkFrom || null,
    // A plain terminal has no CLI to report a busy state, so one is derived
    // from the shell's own OSC 133 prompt marks, or from the PTY's foreground
    // process when the shell sends none. A harness session already has the
    // OSC 0 / OSC 9;4 handlers below.
    activity: isPlainTerminal ? createTerminalActivity({
      shellName: path.basename(shell),
      // On Windows `pty.process` is the console title, not a process name.
      canPollProcess: process.platform !== 'win32',
    }) : null,
    // Plain terminals have no transcript row to carry their project filing.
    // Keep the launch context on the live PTY so renderer reloads can put a
    // terminal started in an attached folder back into the same project/track.
    projectId: sessionOptions?.projectId || null,
    trackId: sessionOptions?.trackId || null,
    // Set for a harness whose real session id only appears once its transcript
    // does; cleared by resolvePendingLaunches when the transcript is matched.
    pendingLaunch: (harness?.needsIdDetection?.({ isNew: startFresh, options: sessionOptions })) ? {
      tag: harness.originatorTag ? harness.originatorTag(sessionId) : null,
      // A fork is identified by its parent, not by our env tag — codex copies
      // the originator from the thread being forked.
      forkFrom: sessionOptions?.forkFrom || null,
      projectPath,
      spawnedAt: Date.now(),
    } : null,
    mcpServer, _openedAt: Date.now(),
  };
  activeSessions.set(sessionId, session);
  if (session.activity) startTerminalActivitySweep();

  // A session launched from a project is filed there. Recorded under whatever
  // id the session has right now; resolvePendingLaunches moves it to the real
  // id for a harness that only learns its id from the transcript.
  if (startFresh && !isPlainTerminal && sessionOptions?.projectId) {
    try {
      const assignment = projects.recordLaunchAssignment(sessionId, sessionOptions);
      if (assignment) {
        session.projectId = assignment.projectId;
        session.trackId = assignment.trackId;
        // Started from a phase or a todo on the project page.
        const item = sessionOptions.planItem;
        if (item?.itemText) projects.recordPlanLink(assignment.projectId, item.file, item.itemText, sessionId, 'started');
      }
    } catch (err) {
      log.error('[projects] could not record launch assignment', err);
    }
  }
  // A resumed project session is a project session too, for the plan watcher.
  if (!isPlainTerminal && !session.projectId) {
    const meta = getMeta(session.realSessionId || sessionId);
    if (meta?.projectId) { session.projectId = meta.projectId; session.trackId = meta.trackId || null; }
  }

  ptyProcess.onData(data => {
    const currentId = session.realSessionId || sessionId;

    // Prompt marks for a plain terminal. Cheap on every chunk: the parse
    // returns immediately unless the chunk actually contains an OSC 133.
    if (session.activity) {
      const busy = session.activity.feedData(data);
      if (busy !== null) sendTerminalBusy(session, currentId, busy);
    }

    // Parse OSC sequences (title changes, progress, notifications, etc.)
    if (data.includes('\x1b]')) {
      const oscMatches = data.matchAll(/\x1b\](\d+);([^\x07\x1b]*)(?:\x07|\x1b\\)/g);
      for (const m of oscMatches) {
        const code = m[1];
        const payload = m[2].slice(0, 120);
        // Detect Claude CLI busy state from OSC 0 title (spinner chars = busy, ✳ = idle)
        if (code === '0' && harness) {
          // What a title means is the harness's business: Claude marks idle with
          // ✳, codex drops the spinner prefix and says "Action Required" when
          // it is blocked on the user.
          const titleState = harness.parseTitleState(payload);
          // Remembered for the OSC 9;4 handler below, which trusts the title
          // over a progress report from any process in the PTY.
          if (titleState) session._titleBusy = titleState === 'busy';
          const isBusy = titleState === 'busy';
          const isIdle = titleState === 'idle' || titleState === 'attention';
          log.debug(`[OSC 0] session=${currentId} state=${titleState || 'none'} wasBusy=${!!session._cliBusy}`);

          // A blocked session is announced by OSC 9 too, but only when the CLI's
          // notifications are on — which a session started before Relay
          // began forcing them is not. The title is the signal that is always
          // there, so it raises attention on its own. Latched, because the title
          // is rewritten on every repaint.
          if (titleState === 'attention') {
            if (!session._titleAttention) {
              session._titleAttention = true;
              log.info(`[OSC 0] session=${currentId} → ATTENTION "${payload}"`);
              if (mainWindow && !mainWindow.isDestroyed()) {
                mainWindow.webContents.send('terminal-notification', currentId, payload, 'attention');
              }
            }
          } else if (titleState) {
            session._titleAttention = false;
          }

          if (isBusy && !session._cliBusy) {
            session._cliBusy = true;
            session._oscIdle = false;
            log.debug(`[OSC 0] session=${currentId} → BUSY`);
            if (mainWindow && !mainWindow.isDestroyed()) {
              mainWindow.webContents.send('cli-busy-state', currentId, true);
            }
          } else if (isIdle && session._cliBusy) {
            session._cliBusy = false;
            session._oscIdle = true;
            log.debug(`[OSC 0] session=${currentId} → IDLE`);
            if (mainWindow && !mainWindow.isDestroyed()) {
              mainWindow.webContents.send('cli-busy-state', currentId, false);
            }
          }
        }
      }
      // Parse iTerm2 OSC 9 sequences (terminated by BEL \x07 or ST \x1b\\)
      const osc9Matches = data.matchAll(/\x1b\]9;([^\x07\x1b]*)(?:\x07|\x1b\\)/g);
      for (const osc9 of osc9Matches) {
        const payload = osc9[1];
        // OSC 9;4 progress: 4;0; = clear/done, 4;1;N = running at N%, 4;2;N = error, 4;3; = indeterminate
        if (payload.startsWith('4;')) {
          const level = payload.split(';')[1];
          const progressState = progressBusyState({ level, titleBusy: !!session._titleBusy });
          log.debug(`[OSC 9;4] session=${currentId} level=${level} payload="${payload}" state=${progressState || 'none'} titleBusy=${!!session._titleBusy} wasBusy=${!!session._cliBusy}`);
          if (progressState === 'busy' && !session._cliBusy) {
            session._cliBusy = true;
            session._oscIdle = false;
            log.debug(`[OSC 9;4] session=${currentId} → BUSY`);
            if (mainWindow && !mainWindow.isDestroyed()) {
              mainWindow.webContents.send('cli-busy-state', currentId, true);
            }
          } else if (progressState === 'idle' && session._cliBusy) {
            // The end of the progress run. Without acting on this, a busy state
            // raised by 9;4 could only be cleared by a spinner-to-idle title
            // change, which does not come for a slash command — the session sat
            // spinning until Claude's "waiting for your input" notice a full
            // minute later.
            session._cliBusy = false;
            session._oscIdle = true;
            log.debug(`[OSC 9;4] session=${currentId} → IDLE`);
            if (mainWindow && !mainWindow.isDestroyed()) {
              mainWindow.webContents.send('cli-busy-state', currentId, false);
            }
          }
        } else {
          // Regular notification (attention, permission, etc.). The harness
          // decides what its own wording means — codex says "Approval
          // requested: …" where Claude says "needs your permission…" — so the
          // renderer is handed a kind rather than re-deriving one from text.
          const kind = harness ? harness.classifyNotification(payload) : null;
          log.info(`[OSC 9] session=${currentId} kind=${kind || 'none'} message="${payload}"`);
          if (mainWindow && !mainWindow.isDestroyed()) {
            mainWindow.webContents.send('terminal-notification', currentId, payload, kind);
          }
        }
      }
    }

    // Standalone BEL (not part of an OSC sequence)
    if (data.includes('\x07') && !data.includes('\x1b]')) {
      log.info(`[BEL] session=${currentId}`);
    }

    // Track alternate screen mode (only if data contains the marker)
    if (data.includes('\x1b[?')) {
      if (data.includes('\x1b[?1049h') || data.includes('\x1b[?47h')) {
        session.altScreen = true;
        log.info(`[altscreen] session=${currentId} ON`);
      }
      if (data.includes('\x1b[?1049l') || data.includes('\x1b[?47l')) {
        session.altScreen = false;
        log.info(`[altscreen] session=${currentId} OFF`);
      }
    }

    // Buffer output (skip resize-triggered redraws for plain terminals)
    if (!session._suppressBuffer) {
      session.outputBuffer.push(data);
      session.outputBufferSize += data.length;
      while (session.outputBufferSize > MAX_BUFFER_SIZE && session.outputBuffer.length > 1) {
        session.outputBufferSize -= session.outputBuffer.shift().length;
      }
    }

    if (mainWindow && !mainWindow.isDestroyed()) {
      mainWindow.webContents.send('terminal-data', currentId, data);
    }
  });

  ptyProcess.onExit(({ exitCode, signal }) => {
    session.exited = true;
    // Clean up MCP server
    const mcpId = session.realSessionId || sessionId;
    shutdownMcpServer(mcpId);
    session.mcpServer = null;

    const realId = session.realSessionId || sessionId;
    // The renderer needs to tell "the user ended this" from "this died" to
    // decide whether to tear the terminal down or leave it up with a banner.
    // A signal kill reports exitCode 0, so pass the signal and the
    // stop-session flag along rather than making it guess from the code.
    const stopRequested = !!session.stopRequested;
    if (!appIsQuitting && mainWindow && !mainWindow.isDestroyed()) {
      mainWindow.webContents.send('process-exited', realId, exitCode, signal, stopRequested);
      // If a fork/plan-accept transition re-keyed this session under realId
      // but the PTY exited before transition detection ran, also notify the
      // renderer for the original sessionId so it doesn't stay stuck as "Running".
      if (realId !== sessionId && activeSessions.has(sessionId)) {
        mainWindow.webContents.send('process-exited', sessionId, exitCode, signal, stopRequested);
      }
    }
    activeSessions.delete(realId);
    // Clean up the original key too in case transition detection hasn't run yet
    activeSessions.delete(sessionId);
  });

  if (sessionOptions?.forkFrom) {
    log.info(`[fork-spawn] tempId=${sessionId} forkFrom=${sessionOptions.forkFrom} folder=${projectFolder} knownFiles=${knownJsonlFiles.size}`);
  }

  return { ok: true, reattached: false, mcpActive: !!mcpServer };
});

// --- IPC: terminal-input (fire-and-forget) ---
ipcMain.on('terminal-input', (_event, sessionId, data) => {
  const session = activeSessions.get(sessionId);
  if (session && !session.exited) {
    session.pty.write(data);
  }
});

// --- IPC: terminal-resize (fire-and-forget) ---
ipcMain.on('terminal-resize', (_event, sessionId, cols, rows) => {
  const session = activeSessions.get(sessionId);
  if (!session) log.info(`[resize] dropped ${cols}x${rows} for ${String(sessionId).slice(0, 8)}: no running session with that id yet`);
  if (session && !session.exited) {
    // For plain terminals, suppress buffering during resize to avoid
    // accumulating prompt redraws that pollute reattach replay
    if (session.isPlainTerminal) session._suppressBuffer = true;

    session.pty.resize(cols, rows);

    if (session.isPlainTerminal) {
      setTimeout(() => { session._suppressBuffer = false; }, 200);
    }

    // First resize: nudge to force TUI redraw on reattach (skip for plain terminals — causes duplicate prompts)
    if (session.firstResize && !session.isPlainTerminal) {
      session.firstResize = false;
      setTimeout(() => {
        try {
          session.pty.resize(cols + 1, rows);
          setTimeout(() => {
            try { session.pty.resize(cols, rows); } catch {}
          }, 50);
        } catch {}
      }, 50);
    }
  }
});

// --- IPC: close-terminal ---
ipcMain.on('close-terminal', (_event, sessionId) => {
  const session = activeSessions.get(sessionId);
  if (session) {
    session.rendererAttached = false;
    if (session.exited) {
      activeSessions.delete(sessionId);
    }
  }
});

// --- Plain-terminal activity: working, or waiting at the prompt? ---

/** One place to tell the renderer a terminal started or stopped working. */
function sendTerminalBusy(session, sessionId, busy) {
  session._cliBusy = busy;
  log.debug(`[terminal-activity] session=${sessionId} → ${busy ? 'BUSY' : 'IDLE'} ${JSON.stringify(session.activity.state())}`);
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('cli-busy-state', sessionId, busy);
  }
}

// One sweep for every tracked terminal rather than a timer each. Reading
// `pty.process` costs ~18us, and only a shell that sends no prompt marks is
// read at all, so 50 terminals stay well under a millisecond per sweep.
const TERMINAL_ACTIVITY_INTERVAL_MS = 500;
let terminalActivityTimer = null;

function sweepTerminalActivity() {
  let tracked = 0;
  for (const [sessionId, session] of activeSessions) {
    if (!session.activity || session.exited) continue;
    tracked++;
    let busy = null;
    if (session.activity.needsPoll()) {
      // A PTY that has just exited throws here rather than returning a name.
      let name = null;
      try { name = session.pty.process; } catch {}
      busy = session.activity.feedProcess(name);
    }
    // Ticked either way: a silent command crosses the busy threshold with no
    // output to settle on.
    if (busy === null) busy = session.activity.tick();
    if (busy !== null) sendTerminalBusy(session, sessionId, busy);
  }
  if (tracked === 0) {
    clearInterval(terminalActivityTimer);
    terminalActivityTimer = null;
  }
}

/** Started when the first terminal appears, stopped when the last one goes. */
function startTerminalActivitySweep() {
  if (terminalActivityTimer) return;
  terminalActivityTimer = setInterval(sweepTerminalActivity, TERMINAL_ACTIVITY_INTERVAL_MS);
  terminalActivityTimer.unref?.();
}

// Session transitions → session-transitions.js
const sessionTransitions = require('./session-transitions');
sessionTransitions.init({ PROJECTS_DIR, activeSessions, getMainWindow: () => mainWindow, log, rekeyMcpServer, copySessionAssignment });
const { detectSessionTransitions } = sessionTransitions;

// --- fs.watch on projects directory ---
let projectsWatcher = null;

function startProjectsWatcher() {
  if (!fs.existsSync(PROJECTS_DIR)) return;
  if (!harnessEnabled(DEFAULT_HARNESS)) return;

  const pendingFolders = new Set();
  let debounceTimer = null;

  function flushChanges() {
    debounceTimer = null;
    const folders = new Set(pendingFolders);
    pendingFolders.clear();

    // Claim a fork's transcript before indexing it, so the renderer learns the
    // real id in the same beat the row appears. A Claude fork mints its own id
    // (--fork-session ignores --session-id), so it needs this exactly as codex
    // sessions do.
    if (hasPendingLaunches()) {
      const candidates = [];
      for (const folder of folders) {
        try { candidates.push(...claudeHarness.listTranscripts(path.join(PROJECTS_DIR, folder))); } catch {}
      }
      resolvePendingLaunches(candidates);
    }

    let changed = false;
    for (const folder of folders) {
      const folderPath = path.join(PROJECTS_DIR, folder);
      if (fs.existsSync(folderPath)) {
        detectSessionTransitions(folder);
        refreshFolder(folder);
      } else refreshFolder(folder);
      changed = true;
    }

    if (changed) {
      // A transcript folder moved: sessions only, not the projects themselves.
      notifyRendererProjectsChanged('sessions');
    }
  }

  try {
    projectsWatcher = fs.watch(PROJECTS_DIR, { recursive: true }, (_eventType, filename) => {
      if (!filename) return;

      // filename is relative, e.g. "folder-name/sessions-index.json" or "folder-name/abc.jsonl"
      const parts = filename.split(path.sep);
      const folder = parts[0];
      if (!folder || folder === '.git') return;

      // Only care about .jsonl changes or top-level folder add/remove
      const basename = parts[parts.length - 1];
      if (parts.length === 1) {
        pendingFolders.add(folder);
      } else if (basename.endsWith('.jsonl')) {
        pendingFolders.add(folder);
      } else {
        return;
      }

      if (debounceTimer) clearTimeout(debounceTimer);
      debounceTimer = setTimeout(flushChanges, 500);
    });

    projectsWatcher.on('error', (err) => {
      console.error('Projects watcher error:', err);
    });
  } catch (err) {
    console.error('Failed to start projects watcher:', err);
  }
}

/**
 * Adopt a just-written transcript as the real identity of a pending session.
 *
 * A harness that cannot be told its session id up front (codex) is launched
 * under a temporary uuid. When its transcript appears, the session is re-keyed
 * onto the real id — everything downstream (terminal data, exit, the renderer's
 * sidebar row) follows session.realSessionId, exactly as fork detection does.
 */
function resolvePendingLaunches(candidatePaths) {
  for (const [tempId, session] of [...activeSessions]) {
    if (session.exited || !session.pendingLaunch || session.realSessionId) continue;
    const harness = getHarness(session.runtime);
    if (!harness.matchesLaunch) continue;

    for (const filePath of candidatePaths) {
      const signals = harness.readLaunchSignals(filePath);
      if (!harness.matchesLaunch(signals, session.pendingLaunch)) continue;
      // Another live session already owns this transcript.
      if (activeSessions.has(signals.sessionId)) continue;

      const realId = signals.sessionId;
      log.info(`[launch-detect] ${tempId} → ${realId} (originator=${signals.originator || 'none'})`);
      session.realSessionId = realId;
      session.pendingLaunch = null;
      activeSessions.delete(tempId);
      activeSessions.set(realId, session);
      if (session.projectId) {
        try {
          moveSessionAssignment(tempId, realId);
          rekeyPlanLinks(tempId, realId);
        } catch (err) { log.error('[projects] assignment move failed', err); }
      }
      if (mainWindow && !mainWindow.isDestroyed()) {
        mainWindow.webContents.send('session-detected', tempId, realId);
      }
      break;
    }
  }
}

/**
 * Look through every folder a pending session could have landed in.
 *
 * Only the folders that changed since the launch are worth reading, which in
 * practice is today's date directory.
 */
function sweepPendingLaunches() {
  const roots = new Map(); // harness → earliest spawn time still waiting
  for (const session of activeSessions.values()) {
    if (session.exited || !session.pendingLaunch || session.realSessionId) continue;
    const h = getHarness(session.runtime);
    if (!h.matchesLaunch) continue;
    const at = session.pendingLaunch.spawnedAt;
    roots.set(h, Math.min(roots.get(h) ?? at, at));
  }

  for (const [h, since] of roots) {
    const candidates = [];
    // Claude's folders live under the injected PROJECTS_DIR, not its own root.
    const dirs = h.folderPrefix
      ? h.listFolders().map(f => h.folderPath(f.slice(h.folderPrefix.length)))
      : h.listFolders().map(f => path.join(PROJECTS_DIR, f));
    for (const dir of dirs) {
      for (const filePath of h.listTranscripts(dir)) {
        try {
          if (harnessIo.statOf(filePath).mtimeMs >= since - 60000) candidates.push(filePath);
        } catch {}
      }
    }
    resolvePendingLaunches(candidates);
  }
}

/** Is any session still waiting for its transcript to appear? */
function hasPendingLaunches() {
  for (const session of activeSessions.values()) {
    if (!session.exited && session.pendingLaunch && !session.realSessionId) return true;
  }
  return false;
}

// --- fs.watch on each non-Claude harness's sessions directory ---
//
// Separate from startProjectsWatcher because the path shape is different: a
// Claude event names <project-folder>/<file>, a codex event names
// <YYYY>/<MM>/<DD>/<file>. Both end up calling refreshFolder with a folder key.
const harnessWatchers = [];

function resolveHarnessFolderPath(folder) {
  const h = getHarnessForFolder(folder);
  return h.folderPath(h.folderPrefix ? folder.slice(h.folderPrefix.length) : folder);
}

function stopHarnessWatchers() {
  while (harnessWatchers.length) {
    try { harnessWatchers.pop().close(); } catch {}
  }
}

function startHarnessWatchers() {
  for (const h of availableHarnesses()) {
    if (!h.folderPrefix) continue; // Claude's root is startProjectsWatcher's job
    if (!harnessEnabled(h.id)) continue;
    const root = h.sessionsRoot();
    if (!fs.existsSync(root)) continue;

    const pendingFolders = new Set();
    let debounceTimer = null;

    function flush() {
      debounceTimer = null;
      const folders = new Set(pendingFolders);
      pendingFolders.clear();

      // Claim transcripts before indexing them, so the renderer learns the real
      // session id in the same beat the row appears.
      if (hasPendingLaunches()) {
        const candidates = [];
        for (const folder of folders) {
          try { candidates.push(...h.listTranscripts(resolveHarnessFolderPath(folder))); } catch {}
        }
        resolvePendingLaunches(candidates);
      }

      for (const folder of folders) {
        try { refreshFolder(folder); } catch (err) { log.error('[harness-watch]', folder, err.message); }
      }
      const titlesChanged = refreshHarnessTitles(h);
      if (folders.size || titlesChanged) notifyRendererProjectsChanged('sessions');
    }

    try {
      const watcher = fs.watch(root, { recursive: true }, (_eventType, filename) => {
        if (!filename) return;
        const parts = filename.split(path.sep);
        // Each agent maps a changed file to its folder key; the default is codex's
        // <YYYY>/<MM>/<DD>/<file>. Anything shallower is a directory being
        // created, which the next file event will cover.
        let key = null;
        if (h.folderForWatchPath) key = h.folderForWatchPath(parts);
        else if (parts.length >= 4 && /\.jsonl(\.zst)?$/.test(parts[parts.length - 1])) key = h.folderPrefix + parts.slice(0, 3).join('/');
        if (!key) return;
        pendingFolders.add(key);
        if (debounceTimer) clearTimeout(debounceTimer);
        debounceTimer = setTimeout(flush, 500);
      });
      watcher.on('error', (err) => log.error(`[harness-watch] ${h.id}:`, err.message));
      harnessWatchers.push(watcher);
      log.info(`[harness-watch] watching ${h.id} at ${root}`);
    } catch (err) {
      log.error(`[harness-watch] failed to watch ${h.id}:`, err.message);
    }

    // Codex names live next to sessions/, not underneath it, so the recursive
    // transcript watcher above can never observe an auto-title or `/rename`.
    // Watch the containing directory so atomic replacement of the index is
    // handled as well as ordinary appends.
    if (h.titleIndexPath && h.readSessionTitles) {
      const indexPath = h.titleIndexPath();
      const indexDir = path.dirname(indexPath);
      const indexName = path.basename(indexPath);
      let titleTimer = null;
      try {
        const titleWatcher = fs.watch(indexDir, (_eventType, filename) => {
          if (filename && String(filename) !== indexName) return;
          if (titleTimer) clearTimeout(titleTimer);
          titleTimer = setTimeout(() => {
            titleTimer = null;
            if (refreshHarnessTitles(h)) notifyRendererProjectsChanged('sessions');
          }, 300);
        });
        titleWatcher.on('error', (err) => log.error(`[harness-title-watch] ${h.id}:`, err.message));
        harnessWatchers.push(titleWatcher);
        log.info(`[harness-title-watch] watching ${h.id} at ${indexPath}`);
      } catch (err) {
        log.error(`[harness-title-watch] failed to watch ${h.id}:`, err.message);
      }
    }
  }
}

// --- IPC: app version ---
ipcMain.handle('get-app-version', () => app.getVersion());

// --- IPC: auto-updater ---
// Settings → Updates: "Automatic" (the default) checks every few hours, downloads in
// the background and installs when Relay closes. "Manual" never checks by itself and
// installs only from the Restart and update button; Check for updates still works.
function autoUpdateOn() {
  try { return (getSetting('global') || {}).autoUpdate !== 'off'; } catch { return true; }
}
function applyUpdatePref() {
  if (autoUpdater) autoUpdater.autoInstallOnAppQuit = autoUpdateOn();
}
ipcMain.handle('updater-check', () => {
  if (!autoUpdater) return { available: false, dev: true };
  return autoUpdater.checkForUpdates();
});
ipcMain.handle('updater-install', () => {
  if (!autoUpdater) return;
  autoUpdater.quitAndInstall();
});

// --- App lifecycle ---
// Prevent a second Electron instance from killing active PTY sessions.
// This happens when the user replaces the AppImage while Relay is running:
// the OS spawns the new binary, which would otherwise initialise a second process
// and leave the first one's node-pty sessions orphaned or killed.
// requestSingleInstanceLock ensures only one instance runs at a time. The second
// launch quits immediately; the first brings its window to the front.
const gotSingleInstanceLock = app.requestSingleInstanceLock();
if (!gotSingleInstanceLock) {
  app.quit();
} else {
  // Focus the existing window when a second launch is attempted.
  app.on('second-instance', () => {
    if (mainWindow) {
      if (mainWindow.isMinimized()) mainWindow.restore();
      mainWindow.focus();
    }
  });

  app.whenReady().then(() => {
    protocol.handle(PREVIEW_SCHEME, handlePreviewAssetRequest);
    buildMenu();
    initializeHiddenProjectTimestamps();
    createWindow();
    startProjectsWatcher();
    startHarnessWatchers();

    // Re-index search if FTS table was recreated (e.g. tokenizer config change)
    if (searchFtsRecreated) populateCacheViaWorker();

    // Check for updates after launch
    if (autoUpdater) {
      applyUpdatePref();
      const autoCheck = () => { if (autoUpdateOn()) autoUpdater.checkForUpdates().catch(e => log.error('[updater] check failed:', e?.message || String(e))); };
      setTimeout(autoCheck, 5000);
      // Re-check every 4 hours for long-running sessions
      setInterval(autoCheck, 4 * 60 * 60 * 1000);
    }

    app.on('activate', () => {
      if (BrowserWindow.getAllWindows().length === 0) createWindow();
    });
  }); // end app.whenReady
} // end gotSingleInstanceLock else-branch

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') app.quit();
});

app.on('before-quit', () => {
  // The renderer persists raw-terminal descriptors and scrollback during its
  // unload. Do not report the shutdown kills as user-initiated terminal exits,
  // or that renderer cleanup would delete the descriptors before restart.
  appIsQuitting = true;
  // Shut down all MCP servers
  shutdownAllMcp();

  // Close filesystem watcher
  if (projectsWatcher) {
    projectsWatcher.close();
    projectsWatcher = null;
  }

  // Kill all PTY processes on quit
  for (const [, session] of activeSessions) {
    if (!session.exited) {
      try { session.pty.kill(); } catch {}
    }
  }
});

// Close SQLite after all windows are closed to avoid "connection is not open" errors
app.on('will-quit', () => {
  closeDb();
});
