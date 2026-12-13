// Shared transcript readers for harnesses.
//
// Newer CLIs compress finished transcripts (codex writes rollout-*.jsonl.zst),
// so every reader goes through these instead of fs directly.

const fs = require('fs');
const zlib = require('zlib');

const MAX_TEXT = 256 * 1024 * 1024;

/** Whole file as text; transparently zstd-decompresses *.zst. */
function readText(file) {
  const buf = fs.readFileSync(file);
  if (/\.zst$/i.test(file)) {
    if (typeof zlib.zstdDecompressSync !== 'function') throw new Error('zstd not supported by this Node');
    return zlib.zstdDecompressSync(buf, { maxOutputLength: MAX_TEXT }).toString('utf8');
  }
  return buf.toString('utf8');
}

/** The first `bytes` of a file as text (decompressing *.zst first). */
function readHead(file, bytes = 65536) {
  if (/\.zst$/i.test(file)) return readText(file).slice(0, bytes);
  const fd = fs.openSync(file, 'r');
  try {
    const buf = Buffer.alloc(bytes);
    const n = fs.readSync(fd, buf, 0, bytes, 0);
    return buf.toString('utf8', 0, n);
  } finally { fs.closeSync(fd); }
}

/** Every JSON line of a .jsonl / .jsonl.zst file, bad lines skipped. */
function readJsonl(file) {
  const out = [];
  for (const line of readText(file).split('\n')) {
    if (!line.trim()) continue;
    try { out.push(JSON.parse(line)); } catch {}
  }
  return out;
}

/** Parse a whole .json file, or null. */
function readJson(file) {
  try { return JSON.parse(readText(file)); } catch { return null; }
}

module.exports = { readText, readHead, readJsonl, readJson };

/**
 * Best-effort: is one of these programs on PATH (or in npm's global bin)? Only
 * used to offer an agent before it has ever been run; a miss is not conclusive
 * (see codex.available()).
 */
function onPath(names) {
  const path = require('path'), os = require('os');
  const dirs = String(process.env.PATH || '').split(path.delimiter).filter(Boolean);
  if (process.platform === 'win32' && process.env.APPDATA) dirs.push(path.join(process.env.APPDATA, 'npm'));
  dirs.push(path.join(os.homedir(), '.local', 'bin'), '/usr/local/bin', '/opt/homebrew/bin');
  const exts = process.platform === 'win32' ? ['.cmd', '.exe', '.ps1', ''] : [''];
  for (const d of dirs) for (const n of names) for (const e of exts) {
    try { if (fs.statSync(path.join(d, n + e)).isFile()) return true; } catch {}
  }
  return false;
}
module.exports.onPath = onPath;

// Agents whose sessions are not one file each (OpenCode keeps them in SQLite)
// hand out virtual transcript paths and register how to stat them, so the
// indexer's mtime checks work unchanged.
const virtuals = [];
function registerVirtual(handler) { virtuals.push(handler); }
/** fs.statSync for a transcript path, real or virtual. Throws when missing. */
function statOf(file) {
  for (const v of virtuals) if (v.match(file)) { const st = v.stat(file); if (!st) { const e = new Error('ENOENT: ' + file); e.code = 'ENOENT'; throw e; } return st; }
  return fs.statSync(file);
}
/** Index stamp for a folder that belongs to a virtual agent, else null. */
function folderMtime(folderPath) {
  for (const v of virtuals) if (v.folderMtime && v.matchFolder && v.matchFolder(folderPath)) return v.folderMtime(folderPath);
  return null;
}
Object.assign(module.exports, { registerVirtual, statOf, folderMtime });
