<script>
  // Dataset review: images in buckets (or a catalog) with their labels and a model's
  // predictions, matched by file name. Overview, Browse (labels drawn on the pictures),
  // Issues, Map, Evaluate and Versions. Corrections are kept in the review's own database
  // and written out as new versions; the original files are never changed.
  import { onMount } from 'svelte';
  import ScanSearch from '@lucide/svelte/icons/scan-search';
  import Plus from '@lucide/svelte/icons/plus';
  import Undo2 from '@lucide/svelte/icons/undo-2';
  import Redo2 from '@lucide/svelte/icons/redo-2';
  import Settings2 from '@lucide/svelte/icons/settings-2';
  import X from '@lucide/svelte/icons/x';
  import Pencil from '@lucide/svelte/icons/pencil';
  import Trash from '@lucide/svelte/icons/trash-2';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import Square from '@lucide/svelte/icons/square';
  import ReviewOverview from '../components/review/ReviewOverview.svelte';
  import ReviewGrid from '../components/review/ReviewGrid.svelte';
  import IssuesList from '../components/review/IssuesList.svelte';
  import SiteMap from '../components/review/SiteMap.svelte';
  import EvalPanel from '../components/review/EvalPanel.svelte';
  import VersionsPanel from '../components/review/VersionsPanel.svelte';
  import ImageViewer from '../components/review/ImageViewer.svelte';
  import SourcesSheet from '../components/review/SourcesSheet.svelte';
  import ProgressBar from '../components/ProgressBar.svelte';
  import { session } from '../lib/review.svelte.js';
  import { catalogDiscard, isDesktop, review } from '../lib/platform.js';
  import { app } from '../lib/state.svelte.js';
  import { n, plural } from '../lib/review.js';
  import { relativeTime } from '../lib/format.js';

  const TABS = [
    ['overview', 'Overview'],
    ['browse', 'Browse'],
    ['issues', 'Issues'],
    ['map', 'Map'],
    ['evaluate', 'Evaluate'],
    ['versions', 'Versions'],
  ];
  const STAGES = { 1: 'Listing the files', 2: 'Reading the label files', 3: 'Matching names' };

  let confirmDelete = $state(null);

  onMount(() => {
    session.refreshList();
    takePrefill();
    if (!session.opened && !session.opening && !session.sources && app.prefs.review_last) session.open({ id: app.prefs.review_last });
  });

  // "Review as dataset…" from Cloud and Catalogs hands over a starting point.
  function takePrefill() {
    const p = app.reviewPrefill;
    if (!p) return;
    app.reviewPrefill = null;
    session.sources = { spec: p.spec, catalogOp: p.catalogOp || null, id: null };
  }
  $effect(() => {
    if (app.reviewPrefill) takePrefill();
  });

  function closeSources(result) {
    // Cancelled: a Catalogs listing handed over isn't needed any more.
    if (!result?.submitted && session.sources?.catalogOp) catalogDiscard(session.sources.catalogOp);
    session.sources = null;
  }

  function go(tab) {
    session.tab = tab;
  }

  async function rename() {
    const name = prompt('Name of this review', session.opened.info.name);
    if (!name?.trim()) return;
    try {
      await review('rename', { id: session.id, name: name.trim() });
      session.opened = { ...session.opened, info: { ...session.opened.info, name: name.trim() } };
      session.refreshList();
    } catch (err) {
      app.toast(String(err?.message || err), 'error');
    }
  }

  function keydown(e) {
    if (!session.opened || session.viewer || session.sources) return;
    if (/^(INPUT|TEXTAREA|SELECT)$/.test(e.target?.tagName || '')) return;
    const mod = e.ctrlKey || e.metaKey;
    if (mod && e.key.toLowerCase() === 'z') {
      e.preventDefault();
      if (e.shiftKey) session.redo();
      else session.undo();
    } else if (mod && e.key.toLowerCase() === 'y') {
      e.preventDefault();
      session.redo();
    }
  }

  async function remove(r) {
    confirmDelete = null;
    try {
      await session.remove(r.id);
      app.toast(`Deleted the review ${r.name}.`, 'info');
    } catch (err) {
      app.toast(String(err?.message || err), 'error');
    }
  }

  let tick = $derived(session.opening?.tick);
  let fraction = $derived(tick?.total ? tick.done / tick.total : null);
</script>

<svelte:window onkeydown={keydown} />

<section class="view">
  {#if !isDesktop}
    <header class="view-head"><h1>Dataset review</h1></header>
    <div class="card notice">Dataset review runs in the JetStream desktop app.</div>
  {:else if session.opening}
    <header class="view-head"><h1>Dataset review</h1></header>
    <div class="card opening">
      <ScanSearch size={22} />
      <div class="grow">
        <strong>Opening {session.opening.name}</strong>
        <span class="muted">{STAGES[tick?.stage] || 'Starting'}{tick?.done ? ` · ${n(tick.done)}${tick.total ? ` of ${n(tick.total)}` : ''}` : ''}…</span>
        <ProgressBar value={fraction == null ? 0 : fraction * 100} indeterminate={fraction == null} />
      </div>
      <button class="btn" onclick={() => session.stopOpening()}><Square size={14} />Stop</button>
    </div>
    <p class="hint">You can use the rest of JetStream meanwhile: you'll be told when it's open.</p>
  {:else if session.opened}
    <header class="view-head open">
      <div class="titles">
        <h1>
          <span class="truncate">{session.opened.info.name}</span>
          <button class="btn sm icon ghost" onclick={rename} title="Rename"><Pencil size={14} /></button>
        </h1>
        <p class="sub truncate" title={session.opened.info.sources}>{session.opened.info.sources}</p>
      </div>
      <div class="actions">
        <button class="btn sm icon" disabled={!session.canUndo} onclick={() => session.undo()} title="Undo (Ctrl+Z)"><Undo2 size={16} /></button>
        <button class="btn sm icon" disabled={!session.canRedo} onclick={() => session.redo()} title="Redo (Ctrl+Shift+Z)"><Redo2 size={16} /></button>
        <button class="btn sm" onclick={() => (session.sources = { spec: session.opened.spec, id: session.id })}><Settings2 size={15} />Sources…</button>
        <button class="btn sm ghost" onclick={() => session.close()} title="Close this review (it's kept)"><X size={15} />Close</button>
      </div>
    </header>

    {#if session.error}
      <div class="card error row-error">
        <span class="grow">{session.error}</span>
        <button class="btn sm icon ghost" onclick={() => (session.error = '')} title="Dismiss" aria-label="Dismiss"><X size={15} /></button>
      </div>
    {/if}

    <div class="tabs" role="tablist">
      {#each TABS as [key, label] (key)}
        <button role="tab" aria-selected={session.tab === key} class:on={session.tab === key} onclick={() => go(key)}>
          {label}
          {#if key === 'versions' && session.edits}<span class="count" title="Changes so far">{n(session.edits)}</span>{/if}
        </button>
      {/each}
    </div>

    <div class="tabbody" role="tabpanel">
      {#if session.tab === 'overview'}
        <ReviewOverview ongo={go} />
      {:else if session.tab === 'browse'}
        <ReviewGrid />
      {:else if session.tab === 'issues'}
        <IssuesList ongo={go} />
      {:else if session.tab === 'map'}
        <SiteMap ongo={go} onsources={() => (session.sources = { spec: session.opened.spec, id: session.id })} />
      {:else if session.tab === 'evaluate'}
        <EvalPanel ongo={go} />
      {:else if session.tab === 'versions'}
        <VersionsPanel />
      {/if}
    </div>
  {:else}
    <header class="view-head">
      <div>
        <h1>Dataset review</h1>
        <p class="sub">Look through images in a bucket with their labels and a model's predictions drawn on top, find problems, correct boxes and outlines, compare the model with the ground truth, and save the corrected labels as a new version. COCO, kwcoco, COCO results, YOLO and VIAME CSV; pictures and videos.</p>
      </div>
    </header>

    {#if session.error}
      <div class="card error failed">
        <span class="grow">{session.error}</span>
        {#if session.failed}<button class="btn sm" onclick={() => (session.sources = { spec: session.failed.spec, id: session.failed.id, error: session.error })}>Change sources…</button>{/if}
      </div>
    {/if}

    <div class="start">
      <button class="card new" onclick={() => (session.sources = { spec: null, id: null })}>
        <Plus size={22} />
        <strong>New review</strong>
        <span>Choose a bucket folder or catalog and the label files to match with it.</span>
      </button>
    </div>

    {#if session.list.length}
      <h2>Reviews</h2>
      <ul class="list card">
        {#each session.list as r (r.id)}
          <li>
            <button class="open" onclick={() => session.open({ id: r.id })}>
              <ScanSearch size={18} />
              <span class="what">
                <strong class="truncate">{r.name}</strong>
                <span class="muted truncate">{r.sources}</span>
              </span>
              <span class="facts muted">
                {plural(r.images, 'image')} · {plural(r.labels, 'label')}{r.edits ? ` · ${plural(r.edits, 'change')}` : ''}{r.versions ? ` · ${plural(r.versions, 'version')}` : ''}
              </span>
              <span class="when muted">{relativeTime(r.updated)}</span>
            </button>
            {#if confirmDelete === r.id}
              <span class="confirm">
                Delete its changes and versions?
                <button class="btn sm danger" onclick={() => remove(r)}>Delete</button>
                <button class="btn sm ghost" onclick={() => (confirmDelete = null)}>Keep</button>
              </span>
            {:else}
              <button class="btn sm icon ghost" onclick={() => review('reveal', { id: r.id })} title="Show its folder"><FolderOpen size={15} /></button>
              <button class="btn sm icon ghost" onclick={() => (confirmDelete = r.id)} title="Delete this review"><Trash size={15} /></button>
            {/if}
          </li>
        {/each}
      </ul>
      <p class="hint">Opening the same images and label files again continues the same review. Each review keeps its changes and versions on this computer.</p>
    {/if}
  {/if}
</section>

{#if session.viewer && session.opened}
  <ImageViewer />
{/if}

{#if session.sources}
  <SourcesSheet initial={session.sources?.spec} id={session.sources?.id} catalogOp={session.sources?.catalogOp} failure={session.sources?.error || ''} onclose={closeSources} />
{/if}

<style>
  .view {
    padding: 28px 32px 40px;
    max-width: 1280px;
  }
  .view-head {
    margin-bottom: 18px;
  }
  .view-head.open {
    display: flex;
    align-items: flex-start;
    gap: 16px;
    margin-bottom: 12px;
  }
  .titles {
    flex: 1;
    min-width: 0;
  }
  h1 {
    font-size: 24px;
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  h2 {
    font-size: 15px;
    margin: 28px 0 10px;
  }
  .sub {
    margin: 4px 0 0;
    color: var(--muted);
    max-width: 820px;
  }
  .actions {
    display: flex;
    gap: 6px;
    align-items: center;
    flex-shrink: 0;
  }
  .tabs {
    display: flex;
    gap: 2px;
    border-bottom: 1px solid var(--border);
    margin-bottom: 18px;
    overflow-x: auto;
  }
  .tabs button {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 8px 14px;
    border: none;
    border-bottom: 2px solid transparent;
    margin-bottom: -1px;
    background: none;
    font: inherit;
    font-size: 14px;
    color: var(--text-2);
    cursor: pointer;
    white-space: nowrap;
  }
  .tabs button:hover {
    color: var(--text);
  }
  .tabs button.on {
    color: var(--accent);
    border-bottom-color: var(--accent);
    font-weight: 600;
  }
  .count {
    font-size: 11px;
    padding: 0 6px;
    border-radius: 9px;
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }
  .notice,
  .error {
    padding: 14px 16px;
  }
  .row-error {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 8px 8px 16px;
  }
  .error {
    color: var(--danger);
    margin-bottom: 14px;
  }
  .error.failed {
    display: flex;
    align-items: center;
    gap: 12px;
    overflow-wrap: anywhere;
  }
  .opening {
    display: flex;
    gap: 14px;
    align-items: center;
    padding: 18px 20px;
    color: var(--accent);
  }
  .opening .grow {
    display: flex;
    flex-direction: column;
    gap: 6px;
    color: var(--text);
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .muted {
    color: var(--muted);
    font-size: 13px;
  }
  .start {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 12px;
  }
  .new {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 6px;
    padding: 18px 20px;
    text-align: left;
    font: inherit;
    color: var(--text);
    cursor: pointer;
    border-style: dashed;
  }
  .new :global(svg) {
    color: var(--accent);
  }
  .new span {
    color: var(--muted);
    font-size: 13px;
  }
  .new:hover {
    border-color: var(--accent);
    background: var(--accent-soft);
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 4px 0;
  }
  .list li {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 0 10px 0 0;
    border-bottom: 1px solid var(--border);
  }
  .list li:last-child {
    border-bottom: none;
  }
  .open {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 14px;
    border: none;
    background: none;
    text-align: left;
    font: inherit;
    color: inherit;
    cursor: pointer;
  }
  .open:hover strong {
    color: var(--accent);
  }
  .open :global(svg) {
    color: var(--accent);
    flex-shrink: 0;
  }
  .what {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .facts {
    white-space: nowrap;
  }
  .when {
    min-width: 90px;
    text-align: right;
    white-space: nowrap;
  }
  .confirm {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
    white-space: nowrap;
  }
  .hint {
    margin-top: 10px;
  }
</style>
