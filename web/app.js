// Aspic in the browser: drop PDFs, convert them in a Web Worker, download.
import { verify } from './licence.js';

const FREE_PAGES = 10;
const $ = (s) => document.querySelector(s);
const drop = $('#drop');
const fileInput = $('#file');
const results = $('#results');
const licbox = $('#licbox');
let invoice = null;
let pro = null; // verified licence payload
let nextId = 1;
const pending = new Map();
const worker = new Worker('/convert-worker.js', { type: 'module' });
worker.onmessage = (e) => {
  const p = pending.get(e.data.id);
  if (p) {
    pending.delete(e.data.id);
    p(e.data);
  }
};

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
const kb = (n) => (n > 1048576 ? `${(n / 1048576).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);

async function loadLicence() {
  const k = localStorage.getItem('aspic-licence');
  if (!k) return;
  const r = await verify(k);
  if (r.valid) {
    try {
      const rv = await fetch('/api/licence/revoked').then((x) => (x.ok ? x.json() : { revoked: [] }));
      if ((rv.revoked || []).includes(r.payload.id)) {
        localStorage.removeItem('aspic-licence');
        return;
      }
    } catch {
      /* offline: the key stands */
    }
    pro = r.payload;
    showPro();
  }
}

function showPro() {
  licbox.className = 'licbox show';
  licbox.innerHTML = `<b>Aspic ${pro.k === 'commercial' ? 'Commercial' : 'Pro'}</b> is active in this browser: unlimited pages, batches and e-invoices. <a href="#" id="forget">Remove key</a>`;
  $('#forget').onclick = (e) => {
    e.preventDefault();
    localStorage.removeItem('aspic-licence');
    pro = null;
    licbox.className = 'licbox';
  };
}

function askKey() {
  licbox.className = 'licbox show';
  licbox.innerHTML = `<label for="keyin">Paste your licence key (it starts with ASP1.)</label>
    <div style="display:flex;gap:8px;margin-top:6px"><input type="text" id="keyin" spellcheck="false" placeholder="ASP1.…"><button class="btn" id="keyok" type="button">Use key</button></div>
    <div class="note" id="keymsg"></div>`;
  $('#keyin').focus();
  $('#keyok').onclick = async () => {
    const r = await verify($('#keyin').value);
    if (!r.valid) {
      $('#keymsg').textContent = r.reason;
      return;
    }
    localStorage.setItem('aspic-licence', r.key);
    pro = r.payload;
    showPro();
  };
}

function card(name, size) {
  const el = document.createElement('div');
  el.className = 'specimen';
  el.innerHTML = `<div class="stamp wait">Preserving</div><div class="name">${esc(name)}</div><div class="meta">${kb(size)} · converting…</div>`;
  results.prepend(el);
  return el;
}

function summarise(report) {
  const f = report.fixes || {};
  const items = Object.entries(f)
    .filter(([k]) => !['wrote XMP metadata', 'added sRGB output intent'].includes(k))
    .sort((a, b) => b[1] - a[1]);
  const top = items.slice(0, 5).map(([k, v]) => `<li>${esc(k)}${v > 1 ? ` <span class="note">×${v}</span>` : ''}</li>`);
  if (items.length > 5) top.push(`<li class="note">and ${items.length - 5} more kinds of fix</li>`);
  const warn = (report.warnings || []).slice(0, 3).map((w) => `<li class="note">${esc(w)}</li>`);
  return `<ul>${top.join('')}${warn.join('')}</ul>`;
}

function upsell(el, why) {
  el.querySelector('.actions')?.remove();
  const a = document.createElement('div');
  a.className = 'actions';
  a.innerHTML = `<span class="note">${esc(why)}</span><a class="btn amber" href="/buy/pro">Get Pro, £79 once</a><a href="#" class="note" data-key>I have a key</a><span class="note">Offline key · ALGD LTD receipt · 14-day refund</span>`;
  a.querySelector('[data-key]').onclick = (e) => {
    e.preventDefault();
    askKey();
  };
  el.appendChild(a);
}

async function convertOne(file) {
  const el = card(file.name, file.size);
  const [p, l] = [Number($('#level').value[0]), $('#level').value[1]];
  const useInvoice = invoice && pro;
  const data = await file.arrayBuffer();
  const id = nextId++;
  const res = await new Promise((resolve) => {
    pending.set(id, resolve);
    worker.postMessage({ id, data, part: useInvoice ? 3 : p, level: l, password: $('#pw').value, invoice: useInvoice ? invoice.slice(0) : null }, [data]);
  });
  const stamp = el.querySelector('.stamp');
  if (!res.ok) {
    stamp.className = 'stamp bad';
    stamp.textContent = 'Not converted';
    el.querySelector('.meta').textContent = res.error;
    return;
  }
  const rep = res.report;
  const part = useInvoice ? 3 : p;
  const lvl = part === 1 ? 'b' : l;
  stamp.className = 'stamp';
  stamp.textContent = `PDF/A-${part}${lvl}`;
  const outName = file.name.replace(/\.pdf$/i, '') + `-pdfa${part}${lvl}.pdf`;
  el.querySelector('.meta').textContent = `${rep.pages} page${rep.pages === 1 ? '' : 's'} · ${kb(file.size)} → ${kb(res.pdf.length)}${useInvoice ? ' · e-invoice embedded' : ''}`;
  el.insertAdjacentHTML('beforeend', summarise(rep));
  if (!pro && rep.pages > FREE_PAGES) {
    upsell(el, `This file has ${rep.pages} pages. Free conversions cover up to ${FREE_PAGES}; Pro removes the limit.`);
    return;
  }
  const url = URL.createObjectURL(new Blob([res.pdf], { type: 'application/pdf' }));
  const a = document.createElement('div');
  a.className = 'actions';
  a.innerHTML = `<a class="btn" href="${url}" download="${esc(outName)}">Download ${esc(outName)}</a><span class="note">Converted locally — verify with veraPDF.</span>`;
  el.appendChild(a);
}

async function handle(files) {
  const pdfs = [...files].filter((f) => /\.pdf$/i.test(f.name) || f.type === 'application/pdf');
  if (!pdfs.length) return;
  if (invoice && !pro) {
    const el = card(pdfs[0].name, pdfs[0].size);
    el.querySelector('.stamp').textContent = 'Pro';
    el.querySelector('.meta').textContent = 'E-invoices (Factur-X / ZUGFeRD) are part of Pro.';
    upsell(el, 'Remove the XML to convert for free, or get Pro.');
    return;
  }
  const take = pro ? pdfs : pdfs.slice(0, 1);
  for (const f of take) await convertOne(f);
  if (!pro && pdfs.length > 1) {
    const el = card(`${pdfs.length - 1} more file${pdfs.length > 2 ? 's' : ''}`, pdfs.slice(1).reduce((s, f) => s + f.size, 0));
    el.querySelector('.stamp').textContent = 'Batch';
    el.querySelector('.meta').textContent = 'The free version converts one file at a time.';
    upsell(el, 'Drop them one by one, or convert them all at once with Pro.');
  }
}

drop.onclick = () => fileInput.click();
if ($('#sampleBtn')) {
  $('#sampleBtn').onclick = async () => {
    const btn = $('#sampleBtn');
    btn.disabled = true;
    try {
      const r = await fetch('/samples/sample-invoice.pdf');
      const blob = await r.blob();
      const f = new File([blob], 'sample-invoice.pdf', { type: 'application/pdf' });
      await convertOne(f);
    } finally {
      btn.disabled = false;
    }
  };
}
drop.onkeydown = (e) => {
  if (e.key === 'Enter' || e.key === ' ') fileInput.click();
};
fileInput.onchange = () => handle(fileInput.files);
['dragenter', 'dragover'].forEach((t) =>
  drop.addEventListener(t, (e) => {
    e.preventDefault();
    drop.classList.add('over');
  }),
);
['dragleave', 'drop'].forEach((t) => drop.addEventListener(t, () => drop.classList.remove('over')));
drop.addEventListener('drop', (e) => {
  e.preventDefault();
  handle(e.dataTransfer.files);
});
$('#pickxml').onclick = () => $('#xml').click();
$('#xml').onchange = async () => {
  const f = $('#xml').files[0];
  if (!f) return;
  invoice = new Uint8Array(await f.arrayBuffer());
  $('#xmlname').innerHTML = `${esc(f.name)} will be embedded (PDF/A-3b) · <a href="#" id="dropxml">remove</a>`;
  $('#dropxml').onclick = (e) => {
    e.preventDefault();
    invoice = null;
    $('#xml').value = '';
    $('#xmlname').textContent = '';
  };
};
$('#enterkey').onclick = (e) => {
  e.preventDefault();
  document.getElementById('app').scrollIntoView({ behavior: 'smooth' });
  askKey();
};
// a key handed over from the claim page
const hashKey = new URLSearchParams(location.hash.slice(1)).get('key');
if (hashKey) {
  verify(hashKey).then((r) => {
    if (r.valid) {
      localStorage.setItem('aspic-licence', r.key);
      history.replaceState(null, '', location.pathname);
    }
    loadLicence();
  });
} else {
  loadLicence();
}
