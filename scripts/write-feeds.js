// Writes latest.yml, latest-mac.yml and latest-linux.yml for a release folder, in electron-builder's
// format (sha512 as base64), so both older Relay versions (electron-updater) and Relay's own
// updater (rust/src/m_updater.rs) find the right file.  Usage: node scripts/write-feeds.js dist 0.2.0
const fs = require('fs');
const path = require('path');
const crypto = require('crypto');

const [dir, version] = process.argv.slice(2);
if (!dir || !version) { console.error('usage: write-feeds.js <dir> <version>'); process.exit(2); }
const date = new Date().toISOString();
const entry = (name) => {
  const buf = fs.readFileSync(path.join(dir, name));
  return { url: name, sha512: crypto.createHash('sha512').update(buf).digest('base64'), size: buf.length };
};
const yml = (files) => {
  const main = files[0];
  return 'version: ' + version + '\nfiles:\n'
    + files.map((f) => '  - url: ' + f.url + '\n    sha512: ' + f.sha512 + '\n    size: ' + f.size + '\n').join('')
    + 'path: ' + main.url + '\nsha512: ' + main.sha512 + "\nreleaseDate: '" + date + "'\n";
};
const names = fs.readdirSync(dir);
const pick = (re) => names.filter((n) => re.test(n)).sort();
const feeds = {
  'latest.yml': pick(/^Relay-Windows-Setup-.*\.exe$/),
  // zips first: they are what updates install; arm64 before x64
  'latest-mac.yml': [...pick(/^Relay-Mac-arm64-.*\.zip$/), ...pick(/^Relay-Mac-x64-.*\.zip$/), ...pick(/^Relay-Mac-.*\.dmg$/)],
  'latest-linux.yml': pick(/^Relay-Linux-.*\.AppImage$/),
};
for (const [file, list] of Object.entries(feeds)) {
  if (!list.length) { console.log('skip', file, '(no files)'); continue; }
  fs.writeFileSync(path.join(dir, file), yml(list.map(entry)));
  console.log('wrote', file, list.join(', '));
}
