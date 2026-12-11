<script>
  // The Versions tab: corrections are saved as you work (in this review's own database); a
  // version writes a label set with them as a new file, kept with the review. Each version
  // can be saved anywhere on this computer or uploaded beside the original in its bucket,
  // never replacing a file. Also the history of changes and CSV / catalog exports.
  import Save from '@lucide/svelte/icons/save';
  import Download from '@lucide/svelte/icons/download';
  import CloudUpload from '@lucide/svelte/icons/cloud-upload';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import History from '@lucide/svelte/icons/history';
  import FileSpreadsheet from '@lucide/svelte/icons/file-spreadsheet';
  import FileJson from '@lucide/svelte/icons/file-braces';
  import { untrack } from 'svelte';
  import { defaultQuery, session } from '../../lib/review.svelte.js';
  import { cancelCloudOp, newOpId, pickFolderFor, pickSavePath, review, reviewTracked, revealPath } from '../../lib/platform.js';
  import { app } from '../../lib/state.svelte.js';
  import { FORMAT_NAMES, n, plural } from '../../lib/review.js';
  import { relativeTime, dateTime } from '../../lib/format.js';

  const WRITABLE = ['coco', 'kwcoco', 'coco_results', 'yolo', 'viame_csv'];

  let sets = $derived(session.sets.map((s, i) => ({ ...s, i })));
  let set = $state(0);
  let format = $state('coco');
  let yoloTask = $state(null);
  let dropExcluded = $state(true);
  let minScore = $state('');
  let note = $state('');
  let saving = $state(false);
  let versions = $state([]);
  let history = $state([]);
  let historyMore = $state(false);
  let uploading = $state(null);
  let uploadTo = $state({});
  let showUpload = $state(null);

  let chosen = $derived(sets[set] || null);

  // A new set's own format by default.
  $effect(() => {
    const s = chosen;
    untrack(() => {
      if (s) format = WRITABLE.includes(s.format) ? s.format : 'coco';
    });
  });

  async function load() {
    if (!session.id) return;
    try {
      versions = await review('versions', { id: session.id });
      const h = await review('history', { id: session.id, offset: 0, limit: 100 });
      history = h;
      historyMore = h.length === 100;
    } catch (err) {
      app.toast(String(err?.message || err), 'error');
    }
  }

  $effect(() => {
    session.id;
    session.version;
    untrack(load);
  });

  async function moreHistory() {
    const h = await review('history', { id: session.id, offset: history.length, limit: 200 });
    history = [...history, ...h];
    historyMore = h.length === 200;
  }

  async function saveVersion() {
    if (!chosen) return;
    saving = true;
    try {
      const v = await review('save_version', {
        id: session.id,
        request: { set, format, yolo_task: format === 'yolo' ? yoloTask : null, drop_excluded: dropExcluded, min_score: minScore === '' ? null : Number(minScore), note: note.trim() || null },
      });
      note = '';
      app.toast(`Saved ${fileName(v.path)}: ${plural(v.images, 'image')}, ${plural(v.labels, 'label')}.`, 'success', { action: { label: 'Show', run: () => review('reveal', { id: session.id, version: v.path }) } });
      await load();
    } catch (err) {
      app.toast(String(err?.message || err), 'error');
    } finally {
      saving = false;
    }
  }

  const fileName = (p) => p.replace(/[\\/]+$/, '').split(/[\\/]/).pop();
  const isFolder = (v) => v.format === 'yolo';

  async function saveAs(v) {
    const dest = isFolder(v) ? await pickFolderFor('Choose a folder for the YOLO labels') : await pickSavePath(fileName(v.path), [{ name: 'JSON', extensions: ['json'] }], 'Save the version as');
    if (!dest) return;
    try {
      const where = await review('export_version', { id: session.id, version: v.id, dest });
      app.toast(`Saved to ${where}`, 'success', { action: { label: 'Show', run: () => revealPath(where) } });
    } catch (err) {
      app.toast(String(err?.message || err), 'error');
    }
  }

  async function upload(v) {
    const dest = (uploadTo[v.id] ?? v.upload_to ?? '').trim();
    if (!dest) return;
    const opId = newOpId();
    uploading = { id: v.id, opId, tick: null };
    showUpload = null;
    try {
      const uri = await reviewTracked('upload_version', opId, { id: session.id, version: v.id, dest }, (tick) => (uploading = { ...uploading, tick }));
      app.toast(`Uploaded to ${uri}`, 'success', { action: { label: 'Copy path', run: () => navigator.clipboard?.writeText(uri) } });
      await load();
    } catch (err) {
      if (!/stopped/.test(String(err))) app.toast(String(err?.message || err), 'error', { timeout: 10000 });
    } finally {
      uploading = null;
    }
  }

  async function exportFile(kind) {
    const name = (session.opened?.info?.name || 'review').replace(/[^\w.-]+/g, '_');
    const spec = {
      edits: [`${name}.edits.csv`, 'CSV', 'csv', 'export_edits'],
      images: [`${name}.images.csv`, 'CSV', 'csv', 'export_images'],
      catalog: [`${name}.catalog.json`, 'JSON', 'json', 'export_catalog'],
    }[kind];
    const dest = await pickSavePath(spec[0], [{ name: spec[1], extensions: [spec[2]] }], 'Save as');
    if (!dest) return;
    try {
      const args = kind === 'edits' ? { id: session.id, dest } : { id: session.id, query: session.fullQuery({ max_anns: 0 }), dest };
      const where = await review(spec[3], args);
      app.toast(`Saved ${fileName(where)}`, 'success', { action: { label: 'Show', run: () => revealPath(where) } });
    } catch (err) {
      app.toast(String(err?.message || err), 'error');
    }
  }

  const FILTER_KEYS = ['search', 'categories', 'group', 'site', 'status', 'tag', 'labels', 'issue', 'kind', 'images', 'cell'];
  let filtered = $derived.by(() => {
    const blank = defaultQuery();
    return FILTER_KEYS.some((k) => JSON.stringify(session.query[k] ?? null) !== JSON.stringify(blank[k] ?? null));
  });
</script>

<div class="card form">
  <h2><Save size={16} />Save a version</h2>
  <p class="hint">Your corrections are kept as you work ({plural(session.edits, 'change')} so far). A version writes a label set with them as a new file. The original files are never changed.</p>
  {#if !sets.length}
    <p class="hint">There are no label sets to save.</p>
  {:else}
    <div class="row">
      <label>Label set
        <select class="input" bind:value={set}>{#each sets as s (s.i)}<option value={s.i}>{s.name}</option>{/each}</select>
      </label>
      <label>Format
        <select class="input" bind:value={format}>
          {#each WRITABLE as f (f)}<option value={f}>{FORMAT_NAMES[f]}</option>{/each}
        </select>
      </label>
      {#if format === 'yolo'}
        <label>YOLO labels as
          <select class="input" bind:value={yoloTask}>
            <option value={null}>Boxes, or outlines where there are any</option>
            <option value="detect">Boxes</option>
            <option value="segment">Outlines</option>
          </select>
        </label>
      {/if}
      {#if chosen?.role === 'predictions'}
        <label>Drop below confidence
          <input class="input narrow" type="number" min="0" max="1" step="0.05" placeholder="keep all" bind:value={minScore} />
        </label>
      {/if}
    </div>
    <div class="row">
      <label class="check"><input type="checkbox" bind:checked={dropExcluded} /> Leave out excluded images</label>
      <input class="input grow" placeholder="Note (what changed, for whom)" bind:value={note} aria-label="Note" />
      <button class="btn primary" disabled={saving} onclick={saveVersion}><Save size={15} />{saving ? 'Saving…' : 'Save version'}</button>
    </div>
    {#if format === 'yolo'}<p class="hint">YOLO uses 0–1 coordinates, so each image's size must be known (Overview › Read sizes). Writes a folder of .txt files and data.yaml.</p>{/if}
    {#if format === 'viame_csv'}<p class="hint">One CSV row per box, as VIAME and DIVE read them: tracks keep their ids, video frames their times, and other species, lengths and attributes are written back as they were.</p>{/if}
    {#if format === 'coco_results'}<p class="hint">COCO results list predictions by image id; the image list stays in the COCO file they came with.</p>{/if}
  {/if}
</div>

<h2 class="title">Versions</h2>
{#if versions.length}
  <div class="card tablewrap">
    <table>
      <thead>
        <tr><th>Version</th><th>Label set</th><th class="num">Images</th><th class="num">Labels</th><th class="num">Changes</th><th>Saved</th><th></th></tr>
      </thead>
      <tbody>
        {#each versions as v (v.id)}
          <tr class:gone={!v.exists}>
            <td>
              <div class="mono vname" title={v.path}>{fileName(v.path)}</div>
              <div class="sub">
                <span class="pill">{FORMAT_NAMES[v.format] || v.format}</span>
                {#if v.note}<span class="muted">{v.note}</span>{/if}
                {#if v.uploaded}<button class="link mono small" title="Copy" onclick={() => navigator.clipboard?.writeText(v.uploaded)}>{v.uploaded}</button>{/if}
                {#if !v.exists}<span class="bad small">The file was removed</span>{/if}
              </div>
            </td>
            <td>{v.set_name}</td>
            <td class="num">{n(v.images)}</td>
            <td class="num">{n(v.labels)}</td>
            <td class="num">{n(v.edits)}</td>
            <td title={dateTime(v.at)}>{relativeTime(v.at)}</td>
            <td class="acts">
              {#if uploading?.id === v.id}
                <span class="muted small">{uploading.tick?.total ? `${Math.round((100 * uploading.tick.done) / uploading.tick.total)}%` : 'Uploading…'}</span>
                <button class="btn sm" onclick={() => cancelCloudOp(uploading.opId)}>Stop</button>
              {:else}
                <button class="btn sm icon ghost" disabled={!v.exists} onclick={() => saveAs(v)} title="Save a copy on this computer"><Download size={15} /></button>
                <button class="btn sm icon ghost" disabled={!v.exists || !!uploading} onclick={() => (showUpload = showUpload === v.id ? null : v.id)} title="Upload to a bucket"><CloudUpload size={15} /></button>
                <button class="btn sm icon ghost" disabled={!v.exists} onclick={() => review('reveal', { id: session.id, version: v.path })} title="Show in folder"><FolderOpen size={15} /></button>
              {/if}
            </td>
          </tr>
          {#if showUpload === v.id}
            <tr class="uprow">
              <td colspan="7">
                <form class="row" onsubmit={(e) => { e.preventDefault(); upload(v); }}>
                  <input class="input mono grow" placeholder="gs://bucket/folder/" value={uploadTo[v.id] ?? v.upload_to ?? ''} oninput={(e) => (uploadTo[v.id] = e.currentTarget.value)} aria-label="Upload to" />
                  <button class="btn sm primary" type="submit" disabled={!(uploadTo[v.id] ?? v.upload_to ?? '').trim()}>Upload</button>
                  <button class="btn sm ghost" type="button" onclick={() => (showUpload = null)}>Cancel</button>
                </form>
                <p class="hint">A folder (ending in /) keeps the version's name. Nothing in the bucket is replaced: if the name is taken, the upload stops.</p>
              </td>
            </tr>
          {/if}
        {/each}
      </tbody>
    </table>
  </div>
{:else}
  <p class="hint">No versions yet.</p>
{/if}

<div class="duo">
  <div class="card pad">
    <h2><History size={16} />Changes</h2>
    {#if history.length}
      <ol class="history">
        {#each history as h (h.seq)}
          <li class:undone={h.undone}><span class="when" title={dateTime(h.at)}>{relativeTime(h.at)}</span><span>{h.label}</span>{#if h.undone}<span class="muted small">undone</span>{/if}</li>
        {/each}
      </ol>
      {#if historyMore}<button class="btn sm ghost" onclick={moreHistory}>Show more</button>{/if}
    {:else}
      <p class="hint">No changes yet.</p>
    {/if}
  </div>
  <div class="card pad">
    <h2>Export</h2>
    <div class="exports">
      <button class="btn" onclick={() => exportFile('edits')}><FileSpreadsheet size={15} />Changes (CSV)</button>
      <button class="btn" onclick={() => exportFile('images')}><FileSpreadsheet size={15} />Image list (CSV)</button>
      <button class="btn" onclick={() => exportFile('catalog')}><FileJson size={15} />Image catalog (JSON)</button>
    </div>
    <p class="hint">
      The image list has each image's review state, tags, note, problems and label counts. The catalog is an OASIS JSON of the images' gs:// paths by group.
      {filtered ? 'Both follow the filters set in Browse.' : 'Both cover every image (set filters in Browse to narrow them).'}
    </p>
  </div>
</div>

<style>
  h2 {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 15px;
    margin: 0 0 6px;
  }
  .title {
    margin: 26px 0 10px;
  }
  .form {
    padding: 14px 16px;
  }
  .form .hint {
    margin: 0 0 10px;
  }
  .row {
    display: flex;
    align-items: flex-end;
    gap: 12px;
    flex-wrap: wrap;
    margin-bottom: 10px;
  }
  .row label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12.5px;
    color: var(--text-2);
  }
  .row select,
  .row input:not([type='checkbox']) {
    min-height: 32px;
    padding: 3px 8px;
    font-size: 13px;
  }
  .row select {
    min-width: 160px;
  }
  .narrow {
    width: 110px;
  }
  .grow {
    flex: 1;
    min-width: 180px;
  }
  label.check {
    flex-direction: row;
    align-items: center;
    gap: 6px;
    align-self: center;
  }
  .tablewrap {
    overflow-x: auto;
    padding: 4px 0;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    font-size: 13px;
  }
  th,
  td {
    padding: 8px 14px;
    text-align: left;
    border-bottom: 1px solid var(--border);
    vertical-align: top;
  }
  th {
    font-size: 11.5px;
    color: var(--muted);
    font-weight: 600;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .vname {
    font-size: 12.5px;
  }
  .sub {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    margin-top: 4px;
  }
  .gone {
    opacity: 0.6;
  }
  .acts {
    white-space: nowrap;
    text-align: right;
  }
  .uprow td {
    background: var(--surface-2);
  }
  .uprow .row {
    margin: 0 0 4px;
    align-items: center;
  }
  .uprow .hint {
    margin: 0;
  }
  .link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    cursor: pointer;
    text-align: left;
    overflow-wrap: anywhere;
  }
  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 12px;
  }
  .bad {
    color: var(--danger);
  }
  .duo {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(320px, 1fr));
    gap: 12px;
    margin-top: 26px;
  }
  .pad {
    padding: 14px 16px;
  }
  .history {
    list-style: none;
    margin: 6px 0;
    padding: 0;
    max-height: 340px;
    overflow-y: auto;
    font-size: 13px;
  }
  .history li {
    display: flex;
    gap: 10px;
    padding: 4px 0;
    border-bottom: 1px solid var(--border);
  }
  .history li.undone span:not(.when) {
    text-decoration: line-through;
    color: var(--muted);
  }
  .when {
    color: var(--muted);
    min-width: 76px;
    font-size: 12px;
  }
  .exports {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin: 8px 0;
  }
</style>
