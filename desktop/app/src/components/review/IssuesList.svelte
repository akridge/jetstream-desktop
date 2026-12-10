<script>
  // The Issues tab: problems found in the dataset, most serious first, each with how many
  // images it touches. Clicking one opens Browse on those images.
  import CircleX from '@lucide/svelte/icons/circle-x';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import Info from '@lucide/svelte/icons/info';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import { untrack } from 'svelte';
  import { session } from '../../lib/review.svelte.js';
  import { review } from '../../lib/platform.js';
  import { app } from '../../lib/state.svelte.js';
  import { n, plural } from '../../lib/review.js';

  let { ongo } = $props();

  const ORDER = { error: 0, warning: 1, info: 2 };
  let rows = $state(null);
  let error = $state('');
  let tinyPx = $state(app.prefs.review_tiny_px ?? 4);

  async function load() {
    if (!session.id) return;
    try {
      const got = await review('issues', { id: session.id, tinyPx: Number(tinyPx) || 0 });
      rows = got.filter((r) => r.count > 0).sort((a, b) => ORDER[a.severity] - ORDER[b.severity] || b.images - a.images);
      error = '';
    } catch (err) {
      error = String(err?.message || err);
    }
  }

  $effect(() => {
    session.id;
    session.version;
    untrack(load);
  });

  function setTiny() {
    app.savePrefs({ review_tiny_px: Number(tinyPx) || 0 });
    load();
  }

  function open(row) {
    session.query = { ...session.query, issue: row.kind, status: null, labels: 'any' };
    ongo?.('browse');
  }

  function openClass(name) {
    const c = session.categories.find((x) => x.name === name);
    if (!c) return;
    session.query = { ...session.query, categories: [c.index], issue: null };
    ongo?.('browse');
  }
</script>

{#if error}
  <p class="err">{error}</p>
{:else if rows === null}
  <p class="hint">Looking for problems…</p>
{:else if !rows.length}
  <div class="clean card">
    <CircleCheck size={22} />
    <div>
      <strong>No problems found</strong>
      <p class="hint">Every label matched an image, and no boxes are empty, outside the picture or repeated.</p>
    </div>
  </div>
{:else}
  <ul class="issues">
    {#each rows as r (r.kind)}
      <li class="card {r.severity}">
        <button class="main" onclick={() => open(r)} disabled={!r.images} title={r.images ? 'Browse these images' : ''}>
          <span class="icon">
            {#if r.severity === 'error'}<CircleX size={18} />{:else if r.severity === 'warning'}<TriangleAlert size={18} />{:else}<Info size={18} />{/if}
          </span>
          <span class="text">
            <strong>{r.title}</strong>
            <span>{r.text}</span>
          </span>
          <span class="counts">
            <strong>{n(r.count)}</strong>
            {#if r.images}<span>{plural(r.images, 'image')}</span>{/if}
          </span>
        </button>
        {#if r.classes?.length}
          <div class="classes">
            {#each r.classes.slice(0, 40) as c (c)}<button class="pill" onclick={() => openClass(c.replace(/ \(.*\)$/, ''))}>{c}</button>{/each}
            {#if r.classes.length > 40}<span class="hint">and {n(r.classes.length - 40)} more</span>{/if}
          </div>
        {/if}
        {#if r.kind === 'tiny_box'}
          <form class="tiny" onsubmit={(e) => { e.preventDefault(); setTiny(); }}>
            <label for="tiny">Smaller than</label>
            <input id="tiny" class="input" type="number" min="0" step="1" bind:value={tinyPx} onchange={setTiny} />
            <span class="hint">pixels on a side</span>
          </form>
        {/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .issues {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .main {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    width: 100%;
    padding: 12px 16px;
    border: none;
    background: none;
    text-align: left;
    font: inherit;
    color: inherit;
    cursor: pointer;
    border-radius: inherit;
  }
  .main:hover:not(:disabled) {
    background: var(--surface-2);
  }
  .main:disabled {
    cursor: default;
  }
  .icon {
    margin-top: 1px;
  }
  .error .icon {
    color: var(--danger);
  }
  .warning .icon {
    color: var(--warning);
  }
  .info .icon {
    color: var(--accent);
  }
  .text {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .text span {
    font-size: 13px;
    color: var(--text-2);
  }
  .counts {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    white-space: nowrap;
  }
  .counts strong {
    font-size: 17px;
  }
  .counts span {
    font-size: 12px;
    color: var(--muted);
  }
  .classes {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    padding: 0 16px 12px 46px;
  }
  .classes .pill {
    border: none;
    cursor: pointer;
  }
  .tiny {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 16px 12px 46px;
    font-size: 13px;
  }
  .tiny input {
    width: 80px;
    min-height: 28px;
    padding: 2px 8px;
  }
  .clean {
    display: flex;
    gap: 14px;
    padding: 18px 20px;
    align-items: flex-start;
    color: var(--success);
  }
  .clean div {
    color: var(--text);
  }
  .clean p {
    margin: 4px 0 0;
  }
  .err {
    color: var(--danger);
  }
</style>
