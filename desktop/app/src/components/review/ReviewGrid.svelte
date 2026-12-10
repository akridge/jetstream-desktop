<script>
  // Browse: filter the review, see a page of images with their labels, select some and set
  // their review state. Clicking an image opens the viewer.
  import Search from '@lucide/svelte/icons/search';
  import X from '@lucide/svelte/icons/x';
  import Check from '@lucide/svelte/icons/check';
  import Flag from '@lucide/svelte/icons/flag';
  import Ban from '@lucide/svelte/icons/ban';
  import Eraser from '@lucide/svelte/icons/eraser';
  import Tag from '@lucide/svelte/icons/tag';
  import Tags from '@lucide/svelte/icons/tags';
  import ListChecks from '@lucide/svelte/icons/list-checks';
  import Eye from '@lucide/svelte/icons/eye';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import { untrack } from 'svelte';
  import AnnotatedTile from './AnnotatedTile.svelte';
  import { defaultQuery, session } from '../../lib/review.svelte.js';
  import { review } from '../../lib/platform.js';
  import { app } from '../../lib/state.svelte.js';
  import { LABEL_FILTERS, SORTS, classColor, n, plural } from '../../lib/review.js';

  const PAGE = 120;

  let items = $state([]);
  let total = $state(0);
  let loading = $state(false);
  let error = $state('');
  let selected = $state(new Set());
  let lastClicked = $state(null);
  let sentinel = $state();
  let showLabels = $state(app.prefs.review_tile_labels !== false);
  let seq = 0;

  let q = $derived(session.query);
  let sets = $derived(session.sets);
  let hasPreds = $derived(sets.some((s) => s.role === 'predictions'));
  let classes = $derived([...session.categories].sort((a, b) => a.name.localeCompare(b.name)));
  let groups = $derived(session.overview?.groups || []);
  let tags = $derived(session.overview?.tags || []);

  async function load(reset) {
    if (!session.id) return;
    const mine = ++seq;
    loading = true;
    try {
      const page = await review('query', { id: session.id, query: session.fullQuery({ max_anns: 300 }), offset: reset ? 0 : items.length, limit: PAGE });
      if (mine !== seq) return;
      items = reset ? page.items : [...items, ...page.items];
      total = page.total;
      error = '';
    } catch (err) {
      if (mine === seq) error = String(err?.message || err);
    } finally {
      if (mine === seq) loading = false;
    }
  }

  // Reload on any change to the filters or to the review.
  let timer;
  $effect(() => {
    JSON.stringify(session.query);
    JSON.stringify(session.shownSets);
    session.minScore;
    session.version;
    clearTimeout(timer);
    timer = setTimeout(() => untrack(() => load(true)), 150);
    return () => clearTimeout(timer);
  });

  // More as the end scrolls into view.
  $effect(() => {
    if (!sentinel) return;
    const observer = new IntersectionObserver(([e]) => {
      if (e.isIntersecting && !loading && items.length < total) load(false);
    }, { rootMargin: '600px' });
    observer.observe(sentinel);
    return () => observer.disconnect();
  });

  function set(key, value) {
    session.query = { ...session.query, [key]: value };
  }

  function toggleClass(index) {
    const list = q.categories.includes(index) ? q.categories.filter((c) => c !== index) : [...q.categories, index];
    set('categories', list);
  }

  function toggleSet(i) {
    const all = sets.map((_, k) => k);
    const shown = session.shownSets ?? all;
    const next = shown.includes(i) ? shown.filter((k) => k !== i) : [...shown, i].sort();
    session.shownSets = next.length === all.length ? null : next;
  }

  function select(item, e) {
    const next = new Set(selected);
    if (e?.shiftKey && lastClicked != null) {
      const a = items.findIndex((i) => i.index === lastClicked);
      const b = items.findIndex((i) => i.index === item.index);
      if (a >= 0 && b >= 0) for (const i of items.slice(Math.min(a, b), Math.max(a, b) + 1)) next.add(i.index);
    } else if (next.has(item.index)) next.delete(item.index);
    else next.add(item.index);
    lastClicked = item.index;
    selected = next;
  }

  async function selectAll() {
    try {
      selected = new Set(await review('select', { id: session.id, query: session.fullQuery() }));
    } catch (err) {
      app.toast(String(err?.message || err), 'error');
    }
  }

  async function keysOf(indexes) {
    // Keys of selected rows on screen; the rest come from the core in one go.
    const shown = new Map(items.map((i) => [i.index, i.key]));
    const missing = [...indexes].filter((i) => !shown.has(i));
    // Large selections come back in pages of 500.
    const query = { ...defaultQuery(), images: missing, max_anns: 0 };
    for (let offset = 0, total = missing.length; missing.length && offset < total; offset += 500) {
      const page = await review('query', { id: session.id, query, offset, limit: 500 });
      for (const it of page.items) shown.set(it.index, it.key);
      total = page.total;
    }
    return [...indexes].map((i) => shown.get(i)).filter(Boolean);
  }

  async function mark(status) {
    const keys = await keysOf(selected);
    if (await session.setState(keys, { status })) app.toast(`${plural(keys.length, 'image')} ${status === 'unreviewed' ? 'cleared' : `marked ${status}`}`, 'success', { timeout: 2500 });
  }

  async function tagSelected() {
    const tag = prompt('Tag for the selected images (for example: blurry, night, check-later)');
    if (!tag?.trim()) return;
    const keys = await keysOf(selected);
    await session.setState(keys, { addTags: [tag.trim()] });
  }

  function openItem(item) {
    session.view(item.index, items.map((i) => i.index));
  }

  let shownSets = $derived(session.shownSets);
</script>

<div class="bar">
  <label class="search">
    <Search size={15} />
    <input class="input" placeholder="Search paths, notes and tags" value={q.search} oninput={(e) => set('search', e.currentTarget.value)} />
  </label>
  <select class="input" value={q.labels} onchange={(e) => set('labels', e.currentTarget.value)} title="Which images">
    {#each LABEL_FILTERS as [value, label] (value)}
      {#if (value !== 'predicted' && value !== 'disagree') || hasPreds}<option {value}>{label}</option>{/if}
    {/each}
  </select>
  <select class="input" value={q.status || ''} onchange={(e) => set('status', e.currentTarget.value || null)} title="Review state">
    <option value="">Any state</option>
    <option value="unreviewed">Not reviewed</option>
    <option value="reviewed">Reviewed</option>
    <option value="flagged">Flagged</option>
    <option value="excluded">Excluded</option>
  </select>
  <select class="input" value="" onchange={(e) => { if (e.currentTarget.value !== '') toggleClass(Number(e.currentTarget.value)); e.currentTarget.value = ''; }} title="Images with a class">
    <option value="">Classes…</option>
    {#each classes as c (c.index)}<option value={c.index}>{c.name} ({n(c.counts.reduce((a, b) => a + b, 0))})</option>{/each}
  </select>
  {#if groups.length > 1}
    <select class="input" value={q.group || ''} onchange={(e) => set('group', e.currentTarget.value || null)} title="Group or folder">
      <option value="">All groups</option>
      {#each groups as g (g.key)}<option value={g.key}>{g.key} ({n(g.images)})</option>{/each}
    </select>
  {/if}
  {#if tags.length}
    <select class="input" value={q.tag || ''} onchange={(e) => set('tag', e.currentTarget.value || null)} title="Tag">
      <option value="">Any tag</option>
      {#each tags as t (t.label)}<option value={t.label}>{t.label} ({n(t.count)})</option>{/each}
    </select>
  {/if}
  <select class="input" value={q.sort} onchange={(e) => set('sort', e.currentTarget.value)} title="Order">
    {#each SORTS as [value, label] (value)}
      {#if !['errors_desc', 'fp_desc', 'fn_desc', 'score_asc'].includes(value) || hasPreds}<option {value}>{label}</option>{/if}
    {/each}
  </select>
</div>

<div class="bar second">
  <div class="sets">
    {#each sets as s, i (i)}
      {@const on = !shownSets || shownSets.includes(i)}
      <button class="chip" class:off={!on} class:pred={s.role === 'predictions'} onclick={() => toggleSet(i)} title={on ? `Hide ${s.name}` : `Show ${s.name}`}>
        {#if on}<Eye size={13} />{:else}<EyeOff size={13} />{/if}
        <span class="line"></span>{s.name}
      </button>
    {/each}
    <button class="chip" class:off={!showLabels} onclick={() => { showLabels = !showLabels; app.savePrefs({ review_tile_labels: showLabels }); }} title="Draw labels on the thumbnails">Labels on pictures</button>
  </div>
  {#if hasPreds}
    <label class="score" title="Hide predictions below this score">
      <span>Score ≥ {Math.round(session.minScore * 100)}%</span>
      <input type="range" min="0" max="1" step="0.05" value={session.minScore} oninput={(e) => (session.minScore = Number(e.currentTarget.value))} />
    </label>
  {/if}
</div>

{#if q.categories.length || q.issue || q.site != null || q.images || q.cell || q.kind}
  <div class="active">
    {#each q.categories as c (c)}
      <button class="chip on" onclick={() => toggleClass(c)}><span class="dot" style:background={classColor(c)}></span>{session.categoryName(c)}<X size={12} /></button>
    {/each}
    {#if q.issue}<button class="chip on" onclick={() => set('issue', null)}>Problem: {q.issue.replaceAll('_', ' ')}<X size={12} /></button>{/if}
    {#if q.site != null}<button class="chip on" onclick={() => set('site', null)}>One site<X size={12} /></button>{/if}
    {#if q.images}<button class="chip on" onclick={() => set('images', null)}>{plural(q.images.length, 'chosen image')}<X size={12} /></button>{/if}
    {#if q.cell}<button class="chip on" onclick={() => set('cell', null)}>Confusion cell<X size={12} /></button>{/if}
    {#if q.kind}<button class="chip on" onclick={() => set('kind', null)}>Only {q.kind}s<X size={12} /></button>{/if}
  </div>
{/if}

<div class="summary">
  <span class="muted">{loading && !items.length ? 'Loading…' : `${plural(total, 'image')}${total > items.length ? `, ${n(items.length)} shown` : ''}`}</span>
  {#if selected.size}
    <div class="bulk">
      <strong>{n(selected.size)} selected</strong>
      <button class="btn sm" onclick={() => mark('reviewed')}><Check size={14} />Reviewed</button>
      <button class="btn sm" onclick={() => mark('flagged')}><Flag size={14} />Flag</button>
      <button class="btn sm" onclick={() => mark('excluded')} title="Leave these images out of versions"><Ban size={14} />Exclude</button>
      <button class="btn sm ghost" onclick={() => mark('unreviewed')}><Eraser size={14} />Clear</button>
      <button class="btn sm ghost" onclick={tagSelected}><Tag size={14} />Tag…</button>
      <button class="btn sm ghost" onclick={() => (selected = new Set())}><X size={14} />Deselect</button>
    </div>
  {:else if total}
    <button class="btn sm ghost" onclick={selectAll}><ListChecks size={14} />Select all {n(total)}</button>
  {/if}
</div>

{#if error}<p class="error">{error}</p>{/if}

{#if !loading && !items.length && !error}
  <div class="empty card">
    <Tags size={28} />
    <p>No images match. Clear a filter to see more.</p>
  </div>
{/if}

<div class="grid" role="grid">
  {#each items as item (item.index)}
    <AnnotatedTile {item} {sets} shown={shownSets} minScore={session.minScore} {showLabels} selected={selected.has(item.index)} onopen={() => openItem(item)} onselect={(e) => select(item, e)} />
  {/each}
</div>
<div bind:this={sentinel} class="sentinel">
  {#if items.length < total}<button class="btn sm" disabled={loading} onclick={() => load(false)}>{loading ? 'Loading…' : 'Show more'}</button>{/if}
</div>

<style>
  .bar {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    margin-bottom: 8px;
  }
  .bar select.input {
    width: auto;
    max-width: 210px;
    min-height: 32px;
    padding: 4px 8px;
  }
  .search {
    position: relative;
    flex: 1 1 240px;
    display: flex;
    align-items: center;
  }
  .search :global(svg) {
    position: absolute;
    left: 10px;
    color: var(--muted);
  }
  .search input {
    padding-left: 32px;
    min-height: 32px;
  }
  .second {
    justify-content: space-between;
  }
  .sets {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 10px;
    border-radius: 999px;
    border: 1px solid var(--border-strong);
    background: var(--surface);
    font-size: 12.5px;
    cursor: pointer;
  }
  .chip.off {
    opacity: 0.55;
  }
  .chip.on {
    background: var(--accent-soft);
    border-color: transparent;
    color: var(--accent);
  }
  .chip .line {
    width: 16px;
    border-top: 2px solid var(--text-2);
  }
  .chip.pred .line {
    border-top-style: dashed;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
  }
  .score {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    color: var(--text-2);
  }
  .active {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 8px;
  }
  .summary {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    min-height: 34px;
    margin: 4px 0 10px;
  }
  .muted {
    color: var(--muted);
  }
  .bulk {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }
  .bulk strong {
    margin-right: 4px;
    font-size: 13px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(176px, 1fr));
    gap: 14px 12px;
  }
  .sentinel {
    display: flex;
    justify-content: center;
    padding: 18px 0;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 30px;
    color: var(--muted);
  }
  .error {
    color: var(--danger);
  }
</style>
