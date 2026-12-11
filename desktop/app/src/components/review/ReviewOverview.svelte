<script>
  // The Overview tab: what's in the dataset and how the files matched up: counts, review
  // progress, each label set's statistics, classes (rename, merge, add), groups, storage and
  // the name-matching report. Clicking a class or group opens Browse filtered to it.
  import Images from '@lucide/svelte/icons/images';
  import Tags from '@lucide/svelte/icons/tags';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import MapPin from '@lucide/svelte/icons/map-pin';
  import Ruler from '@lucide/svelte/icons/ruler';
  import FileText from '@lucide/svelte/icons/file-text';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import Pencil from '@lucide/svelte/icons/pencil';
  import Merge from '@lucide/svelte/icons/merge';
  import Plus from '@lucide/svelte/icons/plus';
  import BarList from '../BarList.svelte';
  import { session } from '../../lib/review.svelte.js';
  import { newOpId, reviewTracked, cancelCloudOp } from '../../lib/platform.js';
  import { app } from '../../lib/state.svelte.js';
  import { FORMAT_NAMES, classColor, n, pct, plural } from '../../lib/review.js';
  import { bytes, relativeTime } from '../../lib/format.js';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import { saveReport } from '../../lib/reviewReport.js';

  let { ongo } = $props();

  let o = $derived(session.overview);
  let probing = $state(null);
  let classSort = $state('count');
  let classFilter = $state('');
  let merging = $state(null);
  let mergeInto = $state('');
  let groupsShown = $state(20);

  let totalLabels = $derived(o ? o.sets.reduce((a, s) => a + s.anns, 0) : 0);
  let gtIndex = $derived(o ? o.sets.findIndex((s) => s.role === 'ground_truth') : -1);
  let classes = $derived.by(() => {
    if (!o) return [];
    const q = classFilter.trim().toLowerCase();
    const rows = o.categories.filter((c) => !q || c.name.toLowerCase().includes(q) || (c.supercategory || '').toLowerCase().includes(q));
    const total = (c) => c.counts.reduce((a, b) => a + b, 0);
    if (classSort === 'name') return rows.sort((a, b) => a.name.localeCompare(b.name));
    if (classSort === 'rare') return rows.sort((a, b) => total(a) - total(b));
    return rows.sort((a, b) => total(b) - total(a));
  });
  let reviewedShare = $derived(o ? (o.states.reviewed + o.states.excluded) / Math.max(1, o.images) : 0);

  /** Matching that went badly: label sets whose records mostly found no image, or no images at all. */
  let poor = $derived.by(() => {
    if (!o) return null;
    const matched = (j) => j.exact + j.suffix + j.basename + j.stem + j.frames;
    const sets = o.join.sets.map((j, i) => ({ ...j, i, matched: matched(j) })).filter((j) => j.records && j.matched < j.records / 2);
    const noImages = !o.join.storage_images && !o.join.storage_videos && o.missing > 0;
    if (!sets.length && !noImages) return null;
    const unmatched = o.join.unmatched || [];
    const sameName = unmatched.filter((u) => u.nearest && baseName(u.nearest).toLowerCase() === baseName(u.record).toLowerCase());
    return { sets, noImages, unmatched, examples: o.join.examples || [], sameName: sameName.length > 0 };
  });
  const baseName = (p) => String(p).split(/[\\/]/).pop();

  /** Storage since the files were listed (checked in the background on reopening). */
  let listedAt = $derived(session.opened?.listing?.listed_at ? new Date(session.opened.listing.listed_at * 1000).toISOString() : null);
  let storageChanges = $derived(session.storage?.changes && session.storage.changes.added + session.storage.changes.removed + session.storage.changes.changed > 0 ? session.storage.changes : null);
  function changeWords(c) {
    return [c.added && `${n(c.added)} new`, c.removed && `${n(c.removed)} gone`, c.changed && `${n(c.changed)} changed`].filter(Boolean).join(', ');
  }

  function browse(patch) {
    session.query = { ...session.query, ...patch };
    ongo?.('browse');
  }

  async function rename(c) {
    const name = prompt(`New name for “${c.name}”`, c.name);
    if (!name?.trim() || name.trim() === c.name) return;
    if (await session.edit({ op: 'rename_category', category: c.index, name: name.trim() })) session.reloadOverview();
  }

  async function merge() {
    if (merging == null || mergeInto === '') return;
    const from = merging;
    merging = null;
    if (await session.edit({ op: 'merge_category', from, into: Number(mergeInto) }, { quiet: false })) session.reloadOverview();
  }

  async function addClass() {
    const name = prompt('Name of the new class');
    if (name?.trim() && (await session.edit({ op: 'add_category', name: name.trim() }))) session.reloadOverview();
  }

  async function probe(all = false) {
    const opId = newOpId();
    probing = { opId, tick: null };
    try {
      const read = await reviewTracked('probe', opId, { id: session.id, all, allowCold: false }, (tick) => (probing = { opId, tick }));
      app.toast(`Read the size of ${plural(read, 'image')}.`, 'success');
      session.version++;
      await session.reloadOverview();
    } catch (err) {
      if (!/stopped/.test(String(err))) app.toast(String(err?.message || err), 'error');
    } finally {
      probing = null;
    }
  }

  const binCount = (b) => b.count;
  const binLabel = (b) => b.label;
  const any = (bins) => bins?.some((b) => b.count > 0);
  const heatMax = (h) => Math.max(1, ...h.flat());
</script>

{#if o}
  {#if poor}
    <div class="card matching" role="status">
      <h3><TriangleAlert size={16} />{poor.noImages ? 'No images were found' : "Most labels didn't find their image"}</h3>
      {#each poor.sets as j (j.i)}
        <p>{j.name}: {n(j.matched)} of {plural(j.records, 'record')} matched an image{j.ambiguous ? `, ${n(j.ambiguous)} match several` : ''}.</p>
      {/each}
      {#if poor.unmatched.length}
        <p class="small">The label files name images like this; the closest name in storage is on the right:</p>
        <ul class="mono small">
          {#each poor.unmatched.slice(0, 6) as u, i (i)}
            <li><span class="truncate" title={u.record}>{u.record}</span><span class="muted">→ {u.nearest || 'nothing similar'}</span></li>
          {/each}
        </ul>
      {/if}
      {#if poor.examples.length}
        <p class="small">Images in storage look like this:</p>
        <ul class="mono small">{#each poor.examples.slice(0, 4) as e (e)}<li class="truncate" title={e}>{e}</li>{/each}</ul>
      {/if}
      <ul class="small tips">
        {#if poor.noImages || !poor.examples.length}<li>No pictures were found where JetStream looked. In Sources, choose the bucket folder (or list of files) that holds them.</li>{/if}
        {#if poor.sameName}<li>The names are the same file in another folder: check the image folder in Sources is the one these labels were made from, or set the folder the label paths are relative to (Sources › Matching names).</li>{/if}
        {#if poor.unmatched.length && !poor.sameName}<li>Names are matched by path, then file name, then the name without its extension, then the image number (12 matches 000012.jpg). Images renamed since labelling can't be matched by name.</li>{/if}
        {#if poor.sets.some((j) => j.ambiguous)}<li>Records that match several files: set “Remove from the start of label paths” so more of the path is compared.</li>{/if}
      </ul>
      <button class="btn sm" onclick={() => (session.sources = { spec: session.opened.spec, id: session.id })}>Change sources…</button>
    </div>
  {/if}

  {#if storageChanges}
    <div class="card changed" role="status">
      <RefreshCw size={16} />
      <span class="grow">Storage has changed since these files were listed: {changeWords(storageChanges)}.</span>
      <button class="btn sm primary" onclick={() => session.update()}>Update the review</button>
    </div>
  {/if}

  <div class="kpis">
    <div class="kpi card">
      <Images size={18} />
      <div><strong>{n(o.images - o.frames)}</strong><span>{o.videos ? `${n(o.stills)} pictures · ${n(o.videos)} videos${o.frames ? ` (${n(o.frames)} labelled frames)` : ''}` : 'images'}</span></div>
    </div>
    <div class="kpi card">
      <Tags size={18} />
      <div><strong>{n(totalLabels)}</strong><span>labels in {plural(o.sets.length, 'set')} · {plural(o.categories.length, 'class', 'classes')}</span></div>
    </div>
    <div class="kpi card">
      <CircleCheck size={18} />
      <div><strong>{pct(o.states.reviewed + o.states.excluded, o.images)}</strong><span>reviewed{o.states.flagged ? ` · ${n(o.states.flagged)} flagged` : ''}</span></div>
    </div>
    <div class="kpi card">
      <HardDrive size={18} />
      <div><strong>{bytes(o.bytes)}</strong><span>{o.missing ? `${n(o.missing)} not found in storage` : 'all found in storage'}</span></div>
    </div>
    {#if o.sites || o.located}
      <div class="kpi card">
        <MapPin size={18} />
        <div><strong>{n(o.located)}</strong><span>placed on the map{o.sites ? ` · ${plural(o.sites, 'site')}, ${n(o.sites_linked)} images linked` : ''}</span></div>
      </div>
    {/if}
  </div>

  <div class="progress card">
    <div class="bar" title="Review progress">
      <span class="seg ok" style:width={pct(o.states.reviewed, o.images)}></span>
      <span class="seg flag" style:width={pct(o.states.flagged, o.images)}></span>
      <span class="seg out" style:width={pct(o.states.excluded, o.images)}></span>
    </div>
    <div class="legend">
      <button onclick={() => browse({ status: 'unreviewed' })}><i class="dot"></i>{n(o.states.unreviewed)} to review</button>
      <button onclick={() => browse({ status: 'reviewed' })}><i class="dot ok"></i>{n(o.states.reviewed)} reviewed</button>
      <button onclick={() => browse({ status: 'flagged' })}><i class="dot flag"></i>{n(o.states.flagged)} flagged</button>
      <button onclick={() => browse({ status: 'excluded' })}><i class="dot out"></i>{n(o.states.excluded)} excluded</button>
      <span class="grow"></span>
      {#if reviewedShare < 1 && o.states.unreviewed}<button class="btn sm primary" onclick={() => browse({ status: 'unreviewed', sort: 'path' })}>Start reviewing</button>{/if}
      <button class="btn sm" onclick={() => saveReport()}><FileText size={14} />Report…</button>
    </div>
  </div>

  {#if o.warnings.length}
    <div class="warnings card">
      {#each o.warnings as w, i (i)}<p><TriangleAlert size={14} />{w}</p>{/each}
    </div>
  {/if}

  {#if o.sizes_known < o.stills - o.missing}
    <div class="note card">
      <Ruler size={16} />
      <div class="grow">
        <strong>{n(o.stills - o.missing - o.sizes_known)} pictures have no known size.</strong>
        <span>Their header is needed to draw normalized (YOLO) labels, check boxes against the edge, and turn sideways phone pictures upright. Only the first few kilobytes of each file are read.</span>
      </div>
      {#if probing}
        <span class="muted">{probing.tick?.total ? `${n(probing.tick.done)} of ${n(probing.tick.total)}` : 'Starting…'}</span>
        <button class="btn sm" onclick={() => cancelCloudOp(probing.opId)}>Stop</button>
      {:else}
        <button class="btn sm primary" onclick={() => probe(false)}>Read sizes</button>
      {/if}
    </div>
  {/if}

  <h2>Label sets</h2>
  <div class="sets">
    {#each o.sets as s, i (i)}
      <div class="set card">
        <div class="sethead">
          <span class="line" class:pred={s.role === 'predictions'}></span>
          <h3 class="truncate">{s.name}</h3>
          <span class="pill" class:accent={s.role === 'predictions'}>{s.role === 'predictions' ? 'Predictions' : 'Ground truth'}</span>
          <span class="pill">{FORMAT_NAMES[s.format] || s.format}</span>
        </div>
        <p class="mono src truncate" title={s.source}>{s.source}</p>
        <div class="facts">
          <div><strong>{n(s.anns)}</strong><span>labels</span></div>
          <div><strong>{n(s.images_with_anns)}</strong><span>images with labels</span></div>
          <div><strong>{n(s.negatives)}</strong><span>listed empty</span></div>
          {#if s.outlines}<div><strong>{n(s.outlines)}</strong><span>outlines</span></div>{/if}
          {#if s.tracks}<div><strong>{n(s.tracks)}</strong><span>tracks</span></div>{/if}
          {#if s.edited || s.deleted}<div><strong>{n(s.edited)} / {n(s.deleted)}</strong><span>changed / deleted</span></div>{/if}
        </div>
        {#if s.warnings.length}
          <div class="setwarn">{#each s.warnings as w, k (k)}<p><TriangleAlert size={13} />{w}</p>{/each}</div>
        {/if}
        <div class="charts">
          {#if any(s.per_image)}<div><h4>Labels per image</h4><BarList items={s.per_image} value={binCount} label={binLabel} format={n} /></div>{/if}
          {#if any(s.size_bands)}<div><h4>Object size</h4><BarList items={s.size_bands} value={binCount} label={binLabel} format={n} /></div>{/if}
          {#if any(s.aspect)}<div><h4>Shape (width ÷ height)</h4><BarList items={s.aspect} value={binCount} label={binLabel} format={n} /></div>{/if}
          {#if any(s.scores)}<div><h4>Confidence</h4><BarList items={s.scores} value={binCount} label={binLabel} format={n} /></div>{/if}
          {#if s.heatmap?.length && s.heatmap.flat().some(Boolean)}
            {@const max = heatMax(s.heatmap)}
            <div>
              <h4>Where objects are</h4>
              <div class="heat" role="img" aria-label="Where box centers fall in the picture">
                {#each s.heatmap as row, r (r)}{#each row as c, k (k)}<span style:opacity={0.06 + (0.94 * c) / max} title="{n(c)} labels"></span>{/each}{/each}
              </div>
            </div>
          {/if}
        </div>
      </div>
    {/each}
    {#if !o.sets.length}<p class="hint">No label files: add them in Sources to compare and correct labels. Images can still be marked, tagged and exported.</p>{/if}
  </div>

  <div class="head2">
    <h2>Classes</h2>
    <span class="grow"></span>
    <input class="input filter" placeholder="Find a class" bind:value={classFilter} />
    <select class="input filter" bind:value={classSort} aria-label="Order">
      <option value="count">Most labels</option>
      <option value="rare">Fewest labels</option>
      <option value="name">Name</option>
    </select>
    <button class="btn sm" onclick={addClass}><Plus size={14} />Add a class</button>
  </div>
  {#if o.categories.length}
    <div class="card tablewrap">
      <table>
        <thead>
          <tr>
            <th>Class</th>
            {#each o.sets as s, i (i)}<th class="num" title="Labels (images)">{s.name}</th>{/each}
            <th></th>
          </tr>
        </thead>
        <tbody>
          {#each classes as c (c.index)}
            <tr>
              <td>
                <button class="link" onclick={() => browse({ categories: [c.index] })} title="Browse images with this class">
                  <span class="dot" style:background={classColor(c.index)}></span>{c.name}
                </button>
                {#if c.supercategory}<span class="muted small">{c.supercategory}</span>{/if}
              </td>
              {#each o.sets as _, i (i)}
                <td class="num">{#if c.counts[i]}{n(c.counts[i])} <span class="muted small">({n(c.images[i])})</span>{:else}<span class="muted">–</span>{/if}</td>
              {/each}
              <td class="acts">
                {#if merging === c.index}
                  <select class="input" bind:value={mergeInto} aria-label="Merge into">
                    <option value="">Merge into…</option>
                    {#each o.categories.filter((x) => x.index !== c.index) as x (x.index)}<option value={x.index}>{x.name}</option>{/each}
                  </select>
                  <button class="btn sm primary" disabled={mergeInto === ''} onclick={merge}>Merge</button>
                  <button class="btn sm ghost" onclick={() => (merging = null)}>Cancel</button>
                {:else}
                  <button class="btn sm icon ghost" onclick={() => rename(c)} title="Rename"><Pencil size={14} /></button>
                  <button class="btn sm icon ghost" onclick={() => ((merging = c.index), (mergeInto = ''))} title="Merge into another class"><Merge size={14} /></button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else}
    <p class="hint">No classes yet.</p>
  {/if}

  {#if o.groups.length}
    <div class="head2">
      <h2>Groups</h2>
      <span class="muted">{plural(o.group_count, 'group')} (sites or folders)</span>
    </div>
    <div class="card tablewrap">
      <table>
        <thead>
          <tr>
            <th>Group</th>
            <th class="num">Images</th>
            <th class="num">Reviewed</th>
            {#each o.sets as s, i (i)}<th class="num">{s.name}</th>{/each}
          </tr>
        </thead>
        <tbody>
          {#each o.groups.slice(0, groupsShown) as g (g.key)}
            <tr>
              <td><button class="link mono" onclick={() => browse({ group: g.key })}>{g.key || '(top folder)'}</button>{#if g.site && g.site !== g.key}<span class="muted small"> · {g.site}</span>{/if}</td>
              <td class="num">{n(g.images)}</td>
              <td class="num">{pct(g.reviewed, g.images)}</td>
              {#each g.anns as a, i (i)}<td class="num">{n(a)}</td>{/each}
            </tr>
          {/each}
        </tbody>
      </table>
      {#if o.groups.length > groupsShown}<button class="btn sm ghost more" onclick={() => (groupsShown += 50)}>Show more ({n(o.groups.length - groupsShown)})</button>{/if}
    </div>
  {/if}

  <h2>How the files matched</h2>
  <div class="card tablewrap">
    <p class="small joinline">
      Storage: {plural(o.join.storage_images, 'picture')}{o.join.storage_videos ? `, ${plural(o.join.storage_videos, 'video')}` : ''}.
      {#if o.join.unlabeled && o.sets.length}<button class="link" onclick={() => browse({ labels: 'unlabeled' })}>{n(o.join.unlabeled)} not in the ground truth</button>{/if}
      {#if listedAt}
        <span class="muted">Files listed {relativeTime(listedAt)}.</span>
        {#if session.storage?.opId}<span class="muted">Checking storage for changes…</span>
        {:else if session.storage?.error}<span class="muted">Couldn't check storage: {session.storage.error}</span>
        {:else if session.storage?.changes && !storageChanges}<span class="muted">Storage hasn't changed.</span>
        {:else if !storageChanges}<button class="link" onclick={() => session.checkStorage()}>Check for changes</button>{/if}
      {/if}
    </p>
    {#if o.join.sets.length}
      <table>
        <thead>
          <tr><th>Label set</th><th class="num">Records</th><th class="num" title="The same path">Exact</th><th class="num" title="The end of the path">Path end</th><th class="num" title="The file name">Name</th><th class="num" title="The name without its extension">Stem</th><th class="num">Video frames</th><th class="num">Not found</th><th class="num">Unclear</th><th class="num">Repeated</th></tr>
        </thead>
        <tbody>
          {#each o.join.sets as j, i (i)}
            <tr>
              <td>{j.name}</td>
              <td class="num">{n(j.records)}</td>
              <td class="num">{n(j.exact)}</td>
              <td class="num">{n(j.suffix)}</td>
              <td class="num">{n(j.basename)}</td>
              <td class="num">{n(j.stem)}</td>
              <td class="num">{n(j.frames)}</td>
              <td class="num" class:bad={j.missing}>{#if j.missing}<button class="link" onclick={() => browse({ issue: 'missing' })}>{n(j.missing)}</button>{:else}0{/if}</td>
              <td class="num" class:bad={j.ambiguous}>{n(j.ambiguous)}</td>
              <td class="num" class:bad={j.duplicates}>{n(j.duplicates)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    {/if}
    {#if o.join.ambiguous.length}
      <details>
        <summary class="small">{plural(o.join.ambiguous.length, 'record')} match several files</summary>
        <ul class="amb mono">
          {#each o.join.ambiguous.slice(0, 50) as a, i (i)}
            <li><strong>{a.record}</strong> → {a.candidates.slice(0, 4).join(', ')}{a.candidates.length > 4 ? ` and ${a.candidates.length - 4} more` : ''}</li>
          {/each}
        </ul>
        <p class="hint">Set “Remove from the start of label paths” in Sources, or keep more folders in the label file's paths.</p>
      </details>
    {/if}
  </div>

  <div class="duo">
    {#if o.storage_classes.length}
      <div class="card pad">
        <h3>Storage classes</h3>
        <BarList items={o.storage_classes} value={binCount} label={binLabel} format={n} />
        {#if o.cold}<p class="hint">{n(o.cold)} files are in cold storage: opening them full size is charged.</p>{/if}
      </div>
    {/if}
    {#if any(o.image_sizes)}
      <div class="card pad">
        <h3>Picture sizes</h3>
        <BarList items={o.image_sizes} value={binCount} label={binLabel} format={n} />
      </div>
    {/if}
    {#if any(o.timeline)}
      <div class="card pad">
        <h3>When files were made</h3>
        <BarList items={o.timeline} value={binCount} label={binLabel} format={n} />
      </div>
    {/if}
    {#if o.tags.length}
      <div class="card pad">
        <h3>Tags</h3>
        <BarList items={o.tags} value={binCount} label={binLabel} format={n} onselect={(b) => browse({ tag: b.label })} />
      </div>
    {/if}
  </div>
{/if}

<style>
  h2 {
    font-size: 15px;
    margin: 26px 0 10px;
  }
  h3 {
    font-size: 14px;
    margin: 0;
  }
  h4 {
    font-size: 12px;
    color: var(--muted);
    font-weight: 600;
    margin: 0 0 6px;
  }
  .kpis {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(190px, 1fr));
    gap: 12px;
  }
  .kpi {
    display: flex;
    gap: 12px;
    padding: 14px 16px;
    align-items: flex-start;
    color: var(--accent);
  }
  .kpi div {
    display: flex;
    flex-direction: column;
    color: var(--text);
  }
  .kpi strong {
    font-size: 22px;
    line-height: 1.1;
  }
  .kpi span {
    font-size: 12.5px;
    color: var(--muted);
  }
  .progress {
    margin-top: 12px;
    padding: 12px 16px;
  }
  .bar {
    display: flex;
    height: 8px;
    border-radius: 4px;
    background: var(--surface-2);
    overflow: hidden;
  }
  .seg.ok,
  .dot.ok {
    background: var(--success);
  }
  .seg.flag,
  .dot.flag {
    background: var(--warning);
  }
  .seg.out,
  .dot.out {
    background: var(--danger);
  }
  .legend {
    display: flex;
    align-items: center;
    gap: 14px;
    margin-top: 10px;
    flex-wrap: wrap;
  }
  .legend > button:not(.btn) {
    display: flex;
    align-items: center;
    gap: 6px;
    border: none;
    background: none;
    font-size: 13px;
    color: var(--text-2);
    cursor: pointer;
    padding: 0;
  }
  .legend > button:not(.btn):hover {
    color: var(--accent);
  }
  i.dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--border-strong);
  }
  .grow {
    flex: 1;
  }
  .changed {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 14px;
    margin-bottom: 14px;
  }
  .matching {
    padding: 12px 14px;
    margin-bottom: 14px;
    border-color: var(--warning);
    background: var(--warning-soft);
  }
  .matching h3 {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0 0 6px;
    font-size: 15px;
  }
  .matching p {
    margin: 4px 0;
  }
  .matching ul {
    margin: 4px 0 8px;
    padding-left: 18px;
  }
  .matching li {
    display: flex;
    gap: 8px;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .matching ul.tips li {
    display: list-item;
  }
  .warnings,
  .note {
    margin-top: 12px;
    padding: 10px 16px;
    font-size: 13px;
  }
  .warnings p,
  .setwarn p {
    display: flex;
    gap: 7px;
    align-items: flex-start;
    margin: 4px 0;
    color: var(--text-2);
  }
  .warnings :global(svg),
  .setwarn :global(svg) {
    color: var(--warning);
    flex-shrink: 0;
    margin-top: 2px;
  }
  .note {
    display: flex;
    gap: 12px;
    align-items: center;
    color: var(--text-2);
  }
  .note div {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .note strong {
    color: var(--text);
  }
  .muted {
    color: var(--muted);
  }
  .small {
    font-size: 12px;
  }
  .sets {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .set {
    padding: 14px 16px;
  }
  .sethead {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .sethead h3 {
    flex: 1;
  }
  .line {
    width: 18px;
    border-top: 2px solid var(--text-2);
  }
  .line.pred {
    border-top-style: dashed;
  }
  .src {
    font-size: 11.5px;
    color: var(--muted);
    margin: 4px 0 10px;
  }
  .facts {
    display: flex;
    gap: 24px;
    flex-wrap: wrap;
  }
  .facts div {
    display: flex;
    flex-direction: column;
  }
  .facts strong {
    font-size: 17px;
  }
  .facts span {
    font-size: 12px;
    color: var(--muted);
  }
  .setwarn {
    margin-top: 8px;
    font-size: 12.5px;
  }
  .charts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(230px, 1fr));
    gap: 16px 24px;
    margin-top: 14px;
  }
  .heat {
    display: grid;
    grid-template-columns: repeat(10, 1fr);
    gap: 1px;
    width: 160px;
    aspect-ratio: 4 / 3;
    background: var(--surface-2);
    border: 1px solid var(--border);
  }
  .heat span {
    background: var(--accent);
  }
  .head2 {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 26px 0 10px;
  }
  .head2 h2 {
    margin: 0;
  }
  .filter {
    width: auto;
    min-height: 30px;
    padding: 3px 8px;
    font-size: 13px;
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
    padding: 6px 14px;
    text-align: left;
    border-bottom: 1px solid var(--border);
    white-space: nowrap;
  }
  th {
    font-size: 11.5px;
    color: var(--muted);
    font-weight: 600;
  }
  tr:last-child td {
    border-bottom: none;
  }
  .num {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  td.bad {
    color: var(--danger);
  }
  .acts {
    text-align: right;
    width: 1%;
  }
  .acts select {
    width: auto;
    min-height: 28px;
    padding: 2px 6px;
    font-size: 12.5px;
  }
  .link {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    border: none;
    background: none;
    padding: 0;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .link:hover {
    color: var(--accent);
    text-decoration: underline;
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 3px;
    display: inline-block;
  }
  .more {
    margin: 6px 14px;
  }
  .joinline {
    margin: 8px 14px;
    color: var(--text-2);
  }
  details {
    padding: 6px 14px 10px;
  }
  details summary {
    cursor: pointer;
    color: var(--muted);
  }
  .amb {
    font-size: 11.5px;
    margin: 6px 0;
    padding-left: 16px;
    max-height: 220px;
    overflow-y: auto;
  }
  .duo {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
    gap: 12px;
    margin-top: 26px;
  }
  .pad {
    padding: 14px 16px;
  }
  .pad h3 {
    margin-bottom: 10px;
  }
</style>
