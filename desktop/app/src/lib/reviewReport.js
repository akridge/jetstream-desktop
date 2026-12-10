// A dataset review's report: one self-contained HTML page (no scripts, no outside files) with
// what's in the dataset, review progress, label sets, classes, problems, how the files matched
// and the latest model evaluation. Saved from Overview › Report.

import { bytes } from './format.js';
import { pickSavePath, review } from './platform.js';
import { session } from './review.svelte.js';
import { app } from './state.svelte.js';
import { FORMAT_NAMES } from './review.js';

const esc = (value) =>
  String(value ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const num = (v) => (v ?? 0).toLocaleString();
const pct = (part, whole) => (whole ? `${Math.round((part / whole) * 100)}%` : '–');
const fixed = (v, d = 3) => (v == null || v < 0 ? '–' : v.toFixed(d));

function bars(bins) {
  const rows = (bins || []).filter((b) => b.count > 0);
  if (!rows.length) return '';
  const max = Math.max(...rows.map((b) => b.count));
  return `<table class="bars">${rows.map((b) => `<tr><td>${esc(b.label)}</td><td class="n">${num(b.count)}</td><td><span class="bar"><b style="width:${((b.count / max) * 100).toFixed(1)}%"></b></span></td></tr>`).join('')}</table>`;
}

function table(head, rows, numeric = []) {
  if (!rows.length) return '';
  const th = head.map((h, i) => `<th${numeric.includes(i) ? ' class="n"' : ''}>${esc(h)}</th>`).join('');
  const body = rows.map((r) => `<tr>${r.map((c, i) => `<td${numeric.includes(i) ? ' class="n"' : ''}>${c}</td>`).join('')}</tr>`).join('');
  return `<table><thead><tr>${th}</tr></thead><tbody>${body}</tbody></table>`;
}

/** The report page. `r`: { name, sources, created, overview, issues, evaluation, versions }. */
export function reviewReportHtml(r) {
  const o = r.overview;
  const labels = o.sets.reduce((a, s) => a + s.anns, 0);
  const kpis = [
    [num(o.images - o.frames), o.videos ? `${num(o.stills)} pictures, ${num(o.videos)} videos` : 'images'],
    [num(labels), `labels in ${o.sets.length} set${o.sets.length === 1 ? '' : 's'}`],
    [num(o.categories.length), 'classes'],
    [pct(o.states.reviewed + o.states.excluded, o.images), 'reviewed'],
    [bytes(o.bytes), o.missing ? `${num(o.missing)} not in storage` : 'in storage'],
  ];
  if (o.sites) kpis.push([num(o.sites), `sites, ${num(o.sites_linked)} images linked`]);

  const sets = o.sets
    .map(
      (s) => `<section class="card">
        <h3>${esc(s.name)} <small>${s.role === 'predictions' ? 'Predictions' : 'Ground truth'} · ${esc(FORMAT_NAMES[s.format] || s.format)}</small></h3>
        <p class="muted mono">${esc(s.source)}</p>
        <p>${num(s.anns)} labels on ${num(s.images_with_anns)} images · ${num(s.negatives)} listed empty${s.outlines ? ` · ${num(s.outlines)} outlines` : ''}${s.tracks ? ` · ${num(s.tracks)} tracks` : ''}${s.edited || s.deleted ? ` · ${num(s.edited)} changed, ${num(s.deleted)} deleted in this review` : ''}</p>
        ${s.warnings.map((w) => `<p class="warn">${esc(w)}</p>`).join('')}
        <div class="grid">
          ${s.per_image.some((b) => b.count) ? `<div><h4>Labels per image</h4>${bars(s.per_image)}</div>` : ''}
          ${s.size_bands.some((b) => b.count) ? `<div><h4>Object size</h4>${bars(s.size_bands)}</div>` : ''}
          ${s.scores.some((b) => b.count) ? `<div><h4>Confidence</h4>${bars(s.scores)}</div>` : ''}
        </div>
      </section>`,
    )
    .join('');

  const classes = table(
    ['Class', ...o.sets.map((s) => s.name)],
    [...o.categories]
      .sort((a, b) => b.counts.reduce((x, y) => x + y, 0) - a.counts.reduce((x, y) => x + y, 0))
      .map((c) => [esc(c.name) + (c.supercategory ? ` <small>${esc(c.supercategory)}</small>` : ''), ...o.sets.map((_, i) => (c.counts[i] ? `${num(c.counts[i])} <small>(${num(c.images[i])})</small>` : '–'))]),
    o.sets.map((_, i) => i + 1),
  );

  const issues = (r.issues || []).filter((i) => i.count > 0);
  const issueRows = issues.map((i) => [`<span class="sev ${esc(i.severity)}">${esc(i.severity)}</span> ${esc(i.title)}<br><small>${esc(i.text)}${i.classes?.length ? ` (${esc(i.classes.slice(0, 20).join(', '))}${i.classes.length > 20 ? '…' : ''})` : ''}</small>`, num(i.count), num(i.images)]);

  const join = table(
    ['Label set', 'Records', 'Exact', 'Path end', 'Name', 'Stem', 'Frames', 'Not found', 'Unclear', 'Repeated'],
    o.join.sets.map((j) => [esc(j.name), num(j.records), num(j.exact), num(j.suffix), num(j.basename), num(j.stem), num(j.frames), num(j.missing), num(j.ambiguous), num(j.duplicates)]),
    [1, 2, 3, 4, 5, 6, 7, 8, 9],
  );

  const groups = table(
    ['Group', 'Images', 'Reviewed', ...o.sets.map((s) => s.name)],
    o.groups.slice(0, 200).map((g) => [esc(g.key || '(top folder)'), num(g.images), pct(g.reviewed, g.images), ...g.anns.map(num)]),
    [1, 2, ...o.sets.map((_, i) => i + 3)],
  );

  let evaluation = '';
  const e = r.evaluation;
  if (e) {
    const gt = o.sets[e.params.gt]?.name;
    const pred = o.sets[e.params.pred]?.name;
    evaluation = `<section><h2>Model evaluation</h2>
      <p class="muted">${esc(pred)} against ${esc(gt)} · overlap (IoU) ${e.params.iou} · confidence ${Math.round(e.params.score * 100)}%</p>
      <div class="kpis">
        <div><b>${fixed(e.map50)}</b><span>mAP@0.5</span></div>
        <div><b>${fixed(e.map)}</b><span>mAP@0.5:0.95</span></div>
        <div><b>${pct(e.precision, 1)}</b><span>precision</span></div>
        <div><b>${pct(e.recall, 1)}</b><span>recall</span></div>
        <div><b>${fixed(e.f1, 2)}</b><span>F1</span></div>
      </div>
      ${table(
        ['Class', 'Truth', 'Predicted', 'AP@0.5', 'AP', 'Precision', 'Recall', 'False alarms', 'Missed'],
        e.classes.filter((c) => c.gt || c.preds).sort((a, b) => b.gt - a.gt).map((c) => [esc(c.name), num(c.gt), num(c.preds), fixed(c.ap50), fixed(c.ap), pct(c.precision, 1), pct(c.recall, 1), num(c.fp), num(c.fn)]),
        [1, 2, 3, 4, 5, 6, 7, 8],
      )}
    </section>`;
  }

  const versions = (r.versions || []).length
    ? `<section><h2>Versions</h2>${table(
        ['File', 'Label set', 'Format', 'Images', 'Labels', 'Saved', 'Uploaded to'],
        r.versions.map((v) => [`<span class="mono">${esc(v.path.split(/[\\/]/).pop())}</span>${v.note ? `<br><small>${esc(v.note)}</small>` : ''}`, esc(v.set_name), esc(FORMAT_NAMES[v.format] || v.format), num(v.images), num(v.labels), esc(new Date(v.at).toLocaleString()), v.uploaded ? `<span class="mono">${esc(v.uploaded)}</span>` : '–']),
        [3, 4],
      )}</section>`
    : '';

  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>${esc(r.name)} · dataset review</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
  body{font:14px/1.5 system-ui,-apple-system,"Segoe UI",sans-serif;color:#1b2430;margin:0;background:#f5f7fa}
  main{max-width:1040px;margin:0 auto;padding:32px 28px 60px}
  h1{font-size:24px;margin:0}h2{font-size:17px;margin:30px 0 10px}h3{font-size:15px;margin:0 0 4px}h4{font-size:12px;color:#6b7889;margin:10px 0 4px}
  small,.muted{color:#6b7889}.mono{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:12px;overflow-wrap:anywhere}
  .kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:10px;margin:18px 0}
  .kpis div{background:#fff;border:1px solid #e3e8ef;border-radius:10px;padding:12px 14px;display:flex;flex-direction:column}
  .kpis b{font-size:21px}.kpis span{font-size:12px;color:#6b7889}
  .card{background:#fff;border:1px solid #e3e8ef;border-radius:10px;padding:14px 16px;margin-bottom:10px}
  .grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(240px,1fr));gap:4px 24px}
  table{width:100%;border-collapse:collapse;background:#fff;font-size:13px}
  section>table{border:1px solid #e3e8ef;border-radius:10px;overflow:hidden}
  th,td{padding:6px 10px;border-bottom:1px solid #eef1f5;text-align:left;vertical-align:top}
  th{font-size:11.5px;color:#6b7889;font-weight:600}.n{text-align:right;font-variant-numeric:tabular-nums}
  table.bars{background:none}table.bars td{padding:2px 6px;border:none}
  .bar{display:block;width:140px;height:8px;background:#eef1f5;border-radius:4px;overflow:hidden}.bar b{display:block;height:100%;background:#0b63c5}
  .progress{display:flex;height:10px;border-radius:5px;overflow:hidden;background:#e3e8ef;margin:8px 0}
  .progress i{display:block}.warn{color:#a35a00}
  .sev{display:inline-block;font-size:11px;text-transform:uppercase;letter-spacing:.04em;padding:0 6px;border-radius:4px;margin-right:4px}
  .sev.error{background:#fde8e8;color:#c0262d}.sev.warning{background:#fff3df;color:#a35a00}.sev.info{background:#e6f0fb;color:#0b63c5}
  footer{margin-top:40px;color:#6b7889;font-size:12px}
</style></head><body><main>
<h1>${esc(r.name)}</h1>
<p class="muted">${esc(r.sources)} · report of ${esc(new Date().toLocaleString())}</p>
<div class="kpis">${kpis.map(([v, l]) => `<div><b>${esc(v)}</b><span>${esc(l)}</span></div>`).join('')}</div>
<section><h2>Review progress</h2>
  <div class="progress"><i style="width:${pct(o.states.reviewed, o.images)};background:#0f7b55"></i><i style="width:${pct(o.states.flagged, o.images)};background:#a35a00"></i><i style="width:${pct(o.states.excluded, o.images)};background:#c0262d"></i></div>
  <p>${num(o.states.reviewed)} reviewed · ${num(o.states.flagged)} flagged · ${num(o.states.excluded)} excluded · ${num(o.states.unreviewed)} not reviewed</p>
</section>
${o.warnings.length ? `<section>${o.warnings.map((w) => `<p class="warn">${esc(w)}</p>`).join('')}</section>` : ''}
<h2>Label sets</h2>${sets || '<p class="muted">No label files.</p>'}
${classes ? `<section><h2>Classes</h2>${classes}<p class="muted">Labels, with the number of images in brackets.</p></section>` : ''}
${issueRows.length ? `<section><h2>Problems found</h2>${table(['Problem', 'Found', 'Images'], issueRows, [1, 2])}</section>` : '<section><h2>Problems found</h2><p>None.</p></section>'}
${evaluation}
<section><h2>How the files matched</h2><p>${num(o.join.storage_images)} pictures${o.join.storage_videos ? ` and ${num(o.join.storage_videos)} videos` : ''} in storage${o.join.unlabeled && o.sets.length ? `; ${num(o.join.unlabeled)} not in the ground truth` : ''}.</p>${join}</section>
${groups ? `<section><h2>Groups</h2>${groups}${o.groups.length > 200 ? `<p class="muted">First 200 of ${num(o.groups.length)}.</p>` : ''}</section>` : ''}
${versions}
<footer>Made with JetStream Desktop's dataset review.</footer>
</main></body></html>`;
}

/** Ask where, write the report and open it. */
export async function saveReport() {
  if (!session.id || !session.overview) return;
  const name = session.opened?.info?.name || 'Dataset review';
  const dest = await pickSavePath(`${name.replace(/[^\w.-]+/g, '_')}.report.html`, [{ name: 'Web page', extensions: ['html'] }], 'Save the report');
  if (!dest) return;
  try {
    const [issues, versions] = await Promise.all([review('issues', { id: session.id }).catch(() => []), review('versions', { id: session.id }).catch(() => [])]);
    const html = reviewReportHtml({ name, sources: session.opened?.info?.sources || '', overview: session.overview, issues, evaluation: session.evaluation, versions });
    await review('write_report', { dest, html, open: true });
  } catch (err) {
    app.toast(`Couldn't save the report: ${err?.message || err}`, 'error');
  }
}
