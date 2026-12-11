<script>
  // Choose what to review: where the images are (a bucket folder, a catalog, a Catalogs listing,
  // or only the label files' own paths), the label files (ground truth and model predictions:
  // COCO, kwcoco, COCO results, YOLO, VIAME CSV), and an optional site table for the map. Files are
  // recognised as they're added. The same images and label files resume the same review.
  import ScanSearch from '@lucide/svelte/icons/scan-search';
  import FilePlus from '@lucide/svelte/icons/file-plus';
  import FolderPlus from '@lucide/svelte/icons/folder-plus';
  import Search from '@lucide/svelte/icons/search';
  import Trash from '@lucide/svelte/icons/trash-2';
  import MapPin from '@lucide/svelte/icons/map-pin';
  import { untrack } from 'svelte';
  import Square from '@lucide/svelte/icons/square';
  import Sheet from '../Sheet.svelte';
  import ProgressBar from '../ProgressBar.svelte';
  import { session } from '../../lib/review.svelte.js';
  import { catalogDiscard, pickLabelFiles, reviewDiscover, reviewSniff } from '../../lib/platform.js';
  import { FORMAT_NAMES, setFromPath, splitGs, toGs } from '../../lib/review.js';
  import { bytes } from '../../lib/format.js';

  /** `initial`: a spec (or part of one) to start from; `id`: the open review whose sources change. */
  /** `failure`: why these sources didn't open last time (opened in the background). */
  let { initial = null, id = null, catalogOp = null, failure = '', onclose } = $props();

  const start = untrack(() => initial) || {};
  const startImages = start.images || { kind: 'prefix', gcs_prefix: '' };

  let name = $state(start.name || '');
  let kind = $state(startImages.kind === 'uris' ? 'uris' : startImages.kind);
  let prefix = $state(startImages.kind === 'prefix' ? startImages.gcs_prefix : startImages.kind === 'listing' ? startImages.request.gcs_prefix : '');
  let catalogPath = $state(startImages.kind === 'catalog' ? startImages.path : '');
  const listing = startImages.kind === 'listing' ? startImages.request : null;
  const uris = startImages.kind === 'uris' ? startImages : null;
  /** Label sets: spec entries plus what sniffing said ({ detail, sniffing, error }). */
  let sets = $state((start.sets || []).map((s) => ({ ...s, detail: '', sniffing: false, error: '' })));
  let sitesPath = $state(start.sites?.path || '');
  let link = $state(start.sites?.link?.mode || 'auto');
  let folderIndex = $state(start.sites?.link?.index ?? 0);
  let regex = $state(start.sites?.link?.pattern || '');
  let regexGroup = $state(start.sites?.link?.group ?? 1);
  let siteKey = $state(start.sites?.key || '');
  let siteLat = $state(start.sites?.lat || '');
  let siteLon = $state(start.sites?.lon || '');
  let ignoreCase = $state(start.join?.ignore_case ?? true);
  let stripPrefix = $state(start.join?.strip_prefix || '');
  let root = $state(start.join?.root || '');
  let gsPath = $state('');
  let error = $state(untrack(() => failure));
  let found = $state(null);
  let finding = $state(false);

  /** A bucket path as gs://: pasted links work too, and a bare bucket/path. */
  const gs = (p) => toGs(p) || `gs://${p.trim().replace(/^\/+/, '')}`;
  /** A file on this computer as is, a bucket link as gs://. */
  const fileOrGs = (p) => toGs(p) || p.trim();

  async function addPath(path, folder = false) {
    path = fileOrGs(path);
    if (!path || sets.some((s) => s.path === path)) return;
    let sniffed = null;
    try {
      sniffed = await reviewSniff(path);
    } catch (err) {
      sniffed = { format: folder ? 'yolo' : 'unknown', detail: '', error: String(err?.message || err) };
    }
    if (folder && sniffed.format === 'unknown') sniffed = { format: 'yolo', detail: 'Folder of YOLO label files' };
    if (sniffed.format === 'oasis' && (kind !== 'catalog' || !catalogPath)) {
      kind = 'catalog';
      catalogPath = path;
      return;
    }
    if (sniffed.format === 'sites') {
      sitesPath = path;
      return;
    }
    const entry = setFromPath(path, sniffed, sets.length);
    let unique = entry.name;
    for (let k = 2; sets.some((s) => s.name === unique); k++) unique = `${entry.name} ${k}`;
    sets.push({ ...entry, name: unique, yolo_task: null, yolo_yaml: null, pair_with: null, detail: sniffed.detail || '', error: sniffed.error || (sniffed.format === 'unknown' ? "Not recognised: choose its format" : '') });
    if (!name.trim()) name = unique;
  }

  async function addFiles(folder = false) {
    const picked = await pickLabelFiles({ folder });
    for (const p of picked || []) await addPath(p, folder);
  }

  async function addGs() {
    const p = gs(gsPath);
    gsPath = '';
    await addPath(p, p.endsWith('/'));
  }

  async function discover() {
    const where = splitGs(gs(prefix));
    if (!where?.bucket) return;
    finding = true;
    found = null;
    try {
      found = (await reviewDiscover(where.bucket, where.path)).map((f) => ({ ...f, add: f.format !== 'oasis' || kind !== 'prefix' }));
    } catch (err) {
      error = String(err?.message || err);
    } finally {
      finding = false;
    }
  }

  async function addFound() {
    for (const f of found.filter((x) => x.add)) {
      if (f.format === 'sites') sitesPath = f.path;
      else if (f.format === 'oasis') {
        kind = 'catalog';
        catalogPath = f.path;
      } else if (!sets.some((s) => s.path === f.path)) {
        const entry = setFromPath(f.path, f, sets.length);
        sets.push({ ...entry, role: f.role, yolo_task: null, yolo_yaml: f.yaml || null, pair_with: null, detail: f.detail, error: '' });
      }
    }
    found = null;
  }

  /** A list of files (JSON, text or CSV) typed in where the folder goes. */
  let prefixIsList = $derived(kind === 'prefix' && /\.(json|jsonl|txt|csv|tsv)\/?$/i.test(gs(prefix)));

  function spec() {
    let images;
    if (prefixIsList) images = { kind: 'catalog', path: gs(prefix).replace(/\/+$/, '') };
    else if (kind === 'prefix') images = { kind: 'prefix', gcs_prefix: gs(prefix).replace(/\/?$/, '/') };
    else if (kind === 'listing') images = { kind: 'listing', request: listing };
    else if (kind === 'catalog') images = { kind: 'catalog', path: fileOrGs(catalogPath) };
    else if (kind === 'uris') images = uris;
    else images = { kind: 'none' };
    const linkSpec = link === 'folder' ? { mode: 'folder', index: Number(folderIndex) || 0 } : link === 'regex' ? { mode: 'regex', pattern: regex, group: Number(regexGroup) || 0 } : { mode: link };
    return {
      name: name.trim() || defaultName(),
      images,
      sets: sets.map((s) => ({ name: s.name.trim() || 'labels', role: s.role, path: s.path, format: s.format || null, yolo_task: s.format === 'yolo' ? s.yolo_task || null : null, yolo_yaml: s.yolo_yaml || null, pair_with: s.format === 'coco_results' && s.pair_with != null && s.pair_with !== '' ? Number(s.pair_with) : null, label_space: s.label_space || 'auto' })),
      sites: sitesPath.trim() ? { path: fileOrGs(sitesPath), key: siteKey.trim() || null, lat: siteLat.trim() || null, lon: siteLon.trim() || null, link: linkSpec } : null,
      join: { ignore_case: ignoreCase, strip_prefix: stripPrefix.trim(), root: root.trim() ? gs(root).replace(/\/?$/, '/') : '' },
    };
  }

  function defaultName() {
    const from = kind === 'prefix' || kind === 'listing' ? prefix : kind === 'catalog' ? catalogPath : sets[0]?.path || 'Dataset';
    return from.replace(/[\\/]+$/, '').split(/[\\/]/).pop().replace(/\.json$/i, '') || 'Dataset';
  }

  let problem = $derived.by(() => {
    if (kind === 'prefix' && !splitGs(gs(prefix || ''))?.bucket) return 'Enter the gs:// folder with the images.';
    if (kind === 'catalog' && !catalogPath.trim()) return 'Choose the catalog file.';
    if (kind === 'none' && !sets.length) return 'Add label files (or choose where the images are).';
    if (sets.some((s) => !s.format)) return 'Choose the format of each label file.';
    if (sets.some((s) => !s.name.trim())) return 'Name each label set.';
    if (new Set(sets.map((s) => s.name.trim())).size !== sets.length) return 'Give each label set a different name.';
    return '';
  });

  /** Opening: the sheet stays up with its progress, and with the reason if it fails. Closed
   * meanwhile, the opening goes on in the background (the review page shows its progress). */
  let busy = $state(false);
  let hidden = false;
  const STAGES = { 1: 'Listing the files', 2: 'Reading the label files', 3: 'Matching names to files' };
  let tick = $derived(busy ? session.opening?.tick : null);
  let fraction = $derived(tick?.total ? tick.done / tick.total : null);
  const count = (v) => Number(v || 0).toLocaleString();

  async function submit() {
    if (problem || busy) return;
    error = '';
    busy = true;
    const useListing = kind === 'listing';
    // Read now: the sheet may be closed (and its props gone) before the review is open.
    const handed = catalogOp;
    let result;
    try {
      result = await session.open({ spec: spec(), id, catalogOp: useListing ? handed : null, quiet: true });
    } finally {
      busy = false;
    }
    // A Catalogs listing not used is let go (session.open lets go of one it used).
    if (result.ok && handed && !useListing) catalogDiscard(handed);
    if (hidden) return;
    if (result.ok) onclose?.({ submitted: true });
    else if (!result.stopped) error = result.error;
  }

  /** Closed while opening: carry on in the background. */
  function close(result) {
    if (busy) {
      hidden = true;
      session.toBackground();
      onclose?.({ submitted: true });
    } else {
      onclose?.(result);
    }
  }

  const ROLE_NAMES = { ground_truth: 'Ground truth', predictions: 'Predictions' };
</script>

<Sheet title={id ? 'Change sources' : 'New dataset review'} width={760} onclose={close}>
  {#snippet icon()}<ScanSearch size={20} />{/snippet}

  <div class="field">
    <label class="label" for="rv-name">Name</label>
    <input id="rv-name" class="input" placeholder={defaultName()} bind:value={name} />
  </div>

  <fieldset>
    <legend class="label">Files to review</legend>
    <div class="seg" role="radiogroup">
      <label><input type="radio" bind:group={kind} value="prefix" /> Bucket folder</label>
      <label><input type="radio" bind:group={kind} value="catalog" /> List of files</label>
      {#if listing}<label><input type="radio" bind:group={kind} value="listing" /> From Catalogs</label>{/if}
      {#if uris}<label><input type="radio" bind:group={kind} value="uris" /> Saved list</label>{/if}
      <label><input type="radio" bind:group={kind} value="none" /> Named by the labels</label>
    </div>
    {#if kind === 'prefix'}
      <div class="row">
        <input class="input mono" placeholder="gs://bucket/folder/" bind:value={prefix} aria-label="Folder of images and videos" />
        <button class="btn" type="button" onclick={discover} disabled={finding || !prefix.trim()} title="Look for label files, catalogs and site tables in this folder"><Search size={15} />{finding ? 'Looking…' : 'Find label files here'}</button>
      </div>
      <p class="hint">{prefixIsList ? 'That’s a file: it’s read as a list of files (gs:// paths of images and videos).' : 'Every image and video under this folder (and its subfolders).'}</p>
    {:else if kind === 'catalog'}
      <div class="row">
        <input class="input mono" placeholder="gs://bucket/files.json or a file on this computer" bind:value={catalogPath} aria-label="List of files" />
        <button class="btn" type="button" onclick={async () => { const p = await pickLabelFiles({ multiple: false }); if (p?.[0]) catalogPath = p[0]; }}>Choose…</button>
      </div>
      <p class="hint">A list of the images and videos to review, in a bucket: JSON with gs:// paths (a plain list, objects with a path field, or an OASIS catalog grouped by site), or a text or CSV file with gs:// paths.</p>
    {:else if kind === 'listing'}
      <p class="hint">The listing built in Catalogs: <span class="mono">{listing.gcs_prefix}</span>. Opened again later, the folder is listed afresh.</p>
    {:else if kind === 'uris'}
      <p class="hint">{uris.uris.length.toLocaleString()} files from a saved catalog.</p>
    {:else}
      <div class="row">
        <input class="input mono" placeholder="gs://bucket/images/ (optional)" bind:value={root} aria-label="Folder the label paths are in" />
      </div>
      <p class="hint">Images are where the label files say. If they give paths relative to a folder, enter it.</p>
    {/if}
  </fieldset>

  {#if found}
    <div class="found card">
      {#if !found.length}
        <p class="hint">No label files, catalogs or site tables found there.</p>
      {:else}
        <ul>
          {#each found as f (f.path)}
            <li>
              <label>
                <input type="checkbox" bind:checked={f.add} />
                <span class="mono truncate" title={f.path}>{f.path.replace(gs(prefix).replace(/\/?$/, '/'), '')}</span>
                <span class="pill">{FORMAT_NAMES[f.format] || f.format}</span>
                {#if f.size}<span class="muted">{bytes(f.size)}</span>{/if}
              </label>
              {#if f.detail}<span class="muted small">{f.detail}</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
      <div class="row end">
        <button class="btn sm ghost" onclick={() => (found = null)}>Cancel</button>
        {#if found.length}<button class="btn sm primary" onclick={addFound} disabled={!found.some((f) => f.add)}>Add {found.filter((f) => f.add).length}</button>{/if}
      </div>
    </div>
  {/if}

  <fieldset>
    <legend class="label">Labels and predictions</legend>
    {#if sets.length}
      <div class="sets">
        {#each sets as s, i (s.path)}
          <div class="set card">
            <div class="row">
              <input class="input setname" bind:value={s.name} aria-label="Label set name" />
              <select class="input" bind:value={s.role} aria-label="What it is">
                {#each Object.entries(ROLE_NAMES) as [v, label] (v)}<option value={v}>{label}</option>{/each}
              </select>
              <select class="input" bind:value={s.format} aria-label="Format">
                <option value={null}>Format…</option>
                {#each ['coco', 'kwcoco', 'coco_results', 'yolo', 'viame_csv'] as f (f)}<option value={f}>{FORMAT_NAMES[f]}</option>{/each}
              </select>
              <button class="btn sm icon ghost" onclick={() => sets.splice(i, 1)} title="Remove" aria-label="Remove"><Trash size={15} /></button>
            </div>
            <div class="path mono truncate" title={s.path}>{s.path}</div>
            {#if s.error}<div class="err small">{s.error}</div>{:else if s.detail}<div class="muted small">{s.detail}</div>{/if}
            <details>
              <summary class="small">More</summary>
              <div class="grid">
                {#if s.format === 'yolo'}
                  <label class="small">Task
                    <select class="input" bind:value={s.yolo_task}>
                      <option value={null}>Detect from the files</option>
                      <option value="detect">Boxes</option>
                      <option value="segment">Outlines</option>
                      <option value="obb">Rotated boxes</option>
                      <option value="pose">Keypoints</option>
                    </select>
                  </label>
                  <label class="small">Class names (data.yaml or classes.txt)
                    <input class="input mono" placeholder="next to the labels" bind:value={s.yolo_yaml} />
                  </label>
                {/if}
                {#if s.format === 'coco_results'}
                  <label class="small">Image ids from
                    <select class="input" bind:value={s.pair_with}>
                      <option value={null}>The first COCO file, else by file name</option>
                      {#each sets as o, k (o.path)}{#if k !== i && (o.format === 'coco' || o.format === 'kwcoco')}<option value={k}>{o.name}</option>{/if}{/each}
                    </select>
                  </label>
                {/if}
                <label class="small" title="Phone and camera pictures can be stored sideways with a turn flag (EXIF). Labels may have been drawn on the picture as shown, or on the stored pixels.">Drawn on
                  <select class="input" bind:value={s.label_space}>
                    <option value="auto">Decide per image (by its size)</option>
                    <option value="upright">The picture as shown</option>
                    <option value="raw">The stored pixels</option>
                  </select>
                </label>
              </div>
            </details>
          </div>
        {/each}
      </div>
    {:else}
      <p class="hint">Add COCO, kwcoco, YOLO or VIAME CSV labels, or a model's predictions (COCO results, VIAME CSV, or boxes listed with their file names). Files are matched by name: full path, then the end of the path, then the file name, then the name without its extension or the image number; VIAME rows that give a time go with the video the CSV is named after.</p>
    {/if}
    <div class="row">
      <button class="btn sm" onclick={() => addFiles(false)}><FilePlus size={15} />Files…</button>
      <button class="btn sm" onclick={() => addFiles(true)}><FolderPlus size={15} />YOLO folder…</button>
      <form class="row grow" onsubmit={(e) => { e.preventDefault(); addGs(); }}>
        <input class="input mono sm-input" placeholder="gs://bucket/labels.json" bind:value={gsPath} aria-label="Label file in a bucket" />
        <button class="btn sm" type="submit" disabled={!gsPath.trim()}>Add</button>
      </form>
    </div>
  </fieldset>

  <fieldset>
    <legend class="label"><MapPin size={13} /> Sites (optional)</legend>
    <div class="row">
      <input class="input mono" placeholder="Site table: CSV or JSON with latitude and longitude" bind:value={sitesPath} aria-label="Site table" />
      <button class="btn" type="button" onclick={async () => { const p = await pickLabelFiles({ multiple: false }); if (p?.[0]) sitesPath = p[0]; }}>Choose…</button>
    </div>
    {#if sitesPath.trim()}
      <div class="row">
        <label class="small">Match images to sites by
          <select class="input" bind:value={link}>
            <option value="auto">Whatever matches most</option>
            <option value="group">Catalog group</option>
            <option value="folder">A folder in the path</option>
            <option value="name">Part of the file name</option>
            <option value="regex">A pattern on the file name</option>
            <option value="field">A site field in the labels</option>
          </select>
        </label>
        {#if link === 'folder'}<label class="small">Folder (0 is the first)<input class="input narrow" type="number" min="0" bind:value={folderIndex} /></label>{/if}
        {#if link === 'regex'}
          <label class="small grow">Pattern<input class="input mono" placeholder="^(\w+?)_\d+" bind:value={regex} /></label>
          <label class="small">Group<input class="input narrow" type="number" min="0" bind:value={regexGroup} /></label>
        {/if}
      </div>
      <details>
        <summary class="small">Columns (found automatically)</summary>
        <div class="grid three">
          <label class="small">Site<input class="input mono" placeholder="site" bind:value={siteKey} /></label>
          <label class="small">Latitude<input class="input mono" placeholder="lat" bind:value={siteLat} /></label>
          <label class="small">Longitude<input class="input mono" placeholder="lon" bind:value={siteLon} /></label>
        </div>
      </details>
    {/if}
  </fieldset>

  <details class="advanced">
    <summary class="small">Matching names</summary>
    <label class="check small"><input type="checkbox" bind:checked={ignoreCase} /> Ignore upper and lower case</label>
    <label class="small">Remove from the start of label paths
      <input class="input mono" placeholder="/data/coco/" bind:value={stripPrefix} />
    </label>
    {#if kind !== 'none'}
      <label class="small">Folder the label paths are relative to (for images not in the image source)
        <input class="input mono" placeholder="gs://bucket/images/" bind:value={root} />
      </label>
    {/if}
  </details>

  {#if error}
    <div class="failed" role="alert">
      <strong>Couldn't open the review</strong>
      <p class="why">{error}</p>
      <p class="muted small">Change the sources above and try again.</p>
    </div>
  {/if}

  {#snippet footer()}
    {#if busy}
      <div class="progress grow" aria-live="polite">
        <span class="small">{STAGES[tick?.stage] || 'Starting'}{tick?.done ? ` · ${count(tick.done)}${tick.total ? ` of ${count(tick.total)}` : ''}` : ''}…</span>
        <ProgressBar value={fraction == null ? 0 : fraction * 100} indeterminate={fraction == null} />
      </div>
      <button class="btn" onclick={() => session.stopOpening()}><Square size={14} />Stop</button>
      <button class="btn primary" onclick={() => close()} title="Close this and keep opening: the review page shows how far it got">Continue in background</button>
    {:else}
      {#if problem}<span class="hint grow">{problem}</span>{:else}<span class="grow"></span>{/if}
      <button class="btn ghost" onclick={() => close()}>Cancel</button>
      <button class="btn primary" disabled={!!problem} onclick={submit}>{error ? 'Try again' : id ? 'Reopen' : 'Open review'}</button>
    {/if}
  {/snippet}
</Sheet>

<style>
  fieldset {
    border: none;
    padding: 0;
    margin: 16px 0 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  legend {
    display: flex;
    align-items: center;
    gap: 5px;
    margin-bottom: 6px;
  }
  .seg {
    display: flex;
    flex-wrap: wrap;
    gap: 14px;
    font-size: 13.5px;
  }
  .seg label {
    display: flex;
    align-items: center;
    gap: 5px;
    cursor: pointer;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .row > .input {
    flex: 1;
    min-width: 200px;
  }
  .row.end {
    justify-content: flex-end;
  }
  .grow {
    flex: 1;
  }
  form.row {
    flex-wrap: nowrap;
  }
  .sm-input {
    min-height: 30px;
    padding: 3px 8px;
  }
  .hint {
    margin: 0;
  }
  .sets {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .set {
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .set select {
    min-height: 32px;
    padding: 3px 8px;
    width: auto;
  }
  .setname {
    flex: 1;
    min-width: 140px;
    min-height: 32px;
    padding: 3px 8px;
  }
  .path {
    font-size: 12px;
    color: var(--text-2);
  }
  .small {
    font-size: 12.5px;
  }
  .muted {
    color: var(--muted);
  }
  .err {
    color: var(--danger);
  }
  .failed {
    margin-top: 16px;
    padding: 10px 12px;
    border: 1px solid var(--danger);
    border-radius: 8px;
    background: color-mix(in srgb, var(--danger) 8%, transparent);
  }
  .failed .why {
    margin: 4px 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .progress {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  details summary {
    cursor: pointer;
    color: var(--muted);
    margin: 2px 0;
  }
  .grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
    margin-top: 6px;
  }
  .grid.three {
    grid-template-columns: 1fr 1fr 1fr;
  }
  .grid label,
  .row label,
  .advanced label {
    display: flex;
    flex-direction: column;
    gap: 3px;
    color: var(--text-2);
  }
  .grid select,
  .grid input,
  .row label select,
  .row label input,
  .advanced input:not([type='checkbox']) {
    min-height: 30px;
    padding: 3px 8px;
    font-size: 13px;
  }
  .narrow {
    width: 90px;
  }
  .found {
    margin-top: 10px;
    padding: 10px 12px;
  }
  .found ul {
    list-style: none;
    margin: 0 0 8px;
    padding: 0;
    max-height: 220px;
    overflow-y: auto;
  }
  .found li {
    padding: 3px 0;
  }
  .found li label {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 13px;
  }
  .found .truncate {
    flex: 1;
  }
  .advanced {
    margin-top: 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .advanced[open] > :not(summary) {
    margin-top: 8px;
  }
  label.check {
    flex-direction: row !important;
    align-items: center;
    gap: 6px !important;
  }
</style>
