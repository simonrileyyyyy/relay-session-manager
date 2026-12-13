// Runs in an opaque sandbox without the app's preload or file access.
// Only the selected document's bytes are transferred in by the viewer.
const statusEl = document.getElementById('status');
const noteEl = document.getElementById('note');
const rootEl = document.getElementById('root');
const tabsEl = document.getElementById('tabs');
const MAX_ROWS = 5000;
let loaded = false;

function fail(message) {
  statusEl.textContent = message;
  statusEl.className = 'error';
  statusEl.hidden = false;
}

async function renderDocx(buffer) {
  document.body.classList.add('kind-docx');
  await window.docx.renderAsync(buffer, rootEl, null, {
    className: 'docx', inWrapper: true, breakPages: true,
    ignoreLastRenderedPageBreak: true, useBase64URL: true, renderHeaders: true, renderFooters: true,
  });
}

function renderSheet(buffer) {
  document.body.classList.add('kind-sheet');
  const book = window.XLSX.read(new Uint8Array(buffer), { type: 'array', cellDates: true, sheetRows: MAX_ROWS });
  if (!book.SheetNames.length) throw new Error('empty workbook');
  const show = (name) => {
    for (const button of tabsEl.children) button.setAttribute('aria-selected', String(button.textContent === name));
    const sheet = book.Sheets[name];
    const template = document.createElement('template');
    template.innerHTML = sheet['!ref'] ? window.XLSX.utils.sheet_to_html(sheet, { header: '', footer: '' }) : '';
    const table = template.content.querySelector('table');
    rootEl.replaceChildren();
    if (!table) { noteEl.textContent = 'This sheet is empty.'; noteEl.hidden = false; return; }
    let n = 0;
    for (const row of table.rows) {
      const cell = row.insertCell(0);
      cell.className = 'cl-rownum';
      cell.textContent = String(++n);
    }
    const truncated = sheet['!fullref'] && sheet['!fullref'] !== sheet['!ref'];
    noteEl.textContent = truncated ? `Showing the first ${MAX_ROWS.toLocaleString()} rows.` : '';
    noteEl.hidden = !truncated;
    rootEl.appendChild(table);
    rootEl.scrollTo(0, 0);
  };
  for (const name of book.SheetNames) {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = name;
    button.addEventListener('click', () => show(name));
    tabsEl.appendChild(button);
  }
  tabsEl.hidden = book.SheetNames.length < 2;
  show(book.SheetNames[0]);
}

window.addEventListener('message', async (event) => {
  const data = event.data;
  if (loaded || event.source !== window.parent || !data || data.type !== 'relay-doc' || !(data.buffer instanceof ArrayBuffer)) return;
  loaded = true;
  try {
    if (data.kind === 'docx') await renderDocx(data.buffer);
    else renderSheet(data.buffer);
    statusEl.hidden = true;
  } catch {
    fail('This document could not be displayed. The file may be damaged or use an unsupported format.');
  }
});
