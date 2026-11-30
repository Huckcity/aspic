// Runs the Aspic WebAssembly engine off the main thread.
import init, { convert, version } from './pkg/aspic.js';

const ready = init();

self.onmessage = async (e) => {
  const { id, data, part, level, password, invoice } = e.data;
  try {
    await ready;
    const r = convert(new Uint8Array(data), part, level, password || '', invoice ? new Uint8Array(invoice) : undefined);
    const pdf = r.pdf;
    self.postMessage({ id, ok: true, pdf, report: JSON.parse(r.report), version: version() }, [pdf.buffer]);
  } catch (err) {
    self.postMessage({ id, ok: false, error: String(err && err.message ? err.message : err) });
  }
};
