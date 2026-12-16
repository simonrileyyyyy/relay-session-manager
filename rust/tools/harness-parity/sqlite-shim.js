// The part of better-sqlite3 the harness modules use, on node:sqlite (read-only use only).
'use strict';
const fs = require('fs');
const { DatabaseSync } = require('node:sqlite');

class Database {
  constructor(file, opts = {}) {
    if (opts.fileMustExist && !fs.existsSync(file)) throw new Error('unable to open database file');
    this.db = new DatabaseSync(file, { readOnly: !!opts.readonly });
  }
  prepare(sql) {
    const st = this.db.prepare(sql);
    const plain = (r) => (r ? { ...r } : r);
    return { all: (...a) => st.all(...a).map(plain), get: (...a) => plain(st.get(...a)), run: (...a) => st.run(...a) };
  }
  exec(sql) { this.db.exec(sql); }
  close() { this.db.close(); }
}
module.exports = Database;
