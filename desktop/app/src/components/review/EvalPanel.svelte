<script>
  // The Evaluate tab: compare a model's predictions with the ground truth, COCO style:
  // mAP@0.5 and mAP@0.5:0.95, precision, recall and F1 at a confidence threshold, per class
  // with precision–recall curves, and a confusion matrix whose cells open Browse on the
  // images behind them. Browse can then sort by most mistakes.
  import Play from '@lucide/svelte/icons/play';
  import { session } from '../../lib/review.svelte.js';
  import { review } from '../../lib/platform.js';
  import { app } from '../../lib/state.svelte.js';
  import { classColor, n } from '../../lib/review.js';

  let { ongo } = $props();

  let sets = $derived(session.sets.map((s, i) => ({ ...s, i })));
  let gtSets = $derived(sets.filter((s) => s.role !== 'predictions'));
  let predSets = $derived(sets.filter((s) => s.role === 'predictions'));
  let gt = $state(null);
  let pred = $state(null);
  let iou = $state(0.5);
  let score = $state(app.prefs.review_eval_score ?? 0.25);
  let running = $state(false);
  let error = $state('');
  let classSort = $state('gt');
  let hover = $state(null);

  $effect(() => {
    if (gt == null && gtSets.length) gt = gtSets[0].i;
    if (pred == null && predSets.length) pred = predSets[0].i;
  });

  let result = $derived(session.evaluation);
  let classes = $derived.by(() => {
    if (!result) return [];
    const rows = result.classes.filter((c) => c.gt || c.preds);
    const by = {
      gt: (a, b) => b.gt - a.gt,
      ap: (a, b) => b.ap50 - a.ap50,
      worst: (a, b) => (a.ap50 < 0 ? 2 : a.ap50) - (b.ap50 < 0 ? 2 : b.ap50),
      fp: (a, b) => b.fp - a.fp,
      fn: (a, b) => b.fn - a.fn,
    };
    return rows.sort(by[classSort]);
  });

  async function run() {
    if (gt == null || pred == null) return;
    running = true;
    error = '';
    try {
      session.evaluation = await review('evaluate', { id: session.id, params: { gt, pred, iou: Number(iou), score: Number(score) } });
      app.savePrefs({ review_eval_score: Number(score) });
    } catch (err) {
      error = String(err?.message || err);
    } finally {
      running = false;
    }
  }

  function openCell(r, c) {
    if (!result.confusion.cells[r][c]) return;
    session.query = { ...session.query, cell: [r, c], categories: [], issue: null, sort: 'errors_desc' };
    ongo?.('browse');
  }

  function openClass(c, sort) {
    session.query = { ...session.query, categories: [c.category], cell: null, sort };
    ongo?.('browse');
  }

  const f = (v, digits = 3) => (v == null || v < 0 ? '–' : v.toFixed(digits));
  const pct = (v) => (v == null || v < 0 ? '–' : `${Math.round(v * 100)}%`);

  // A precision–recall curve (21 recall points) as an SVG path in a 100 × 60 box.
  function curve(pr) {
    if (!pr?.length) return '';
    return pr.map((p, k) => `${k ? 'L' : 'M'}${((k / (pr.length - 1)) * 100).toFixed(1)},${(60 - Math.max(0, p) * 60).toFixed(1)}`).join(' ');
  }

  let cellMax = $derived(result ? Math.max(1, ...result.confusion.cells.flatMap((row, r) => row.filter((_, c) => c !== r))) : 1);
  let diagMax = $derived(result ? Math.max(1, ...result.confusion.cells.map((row, r) => row[r] || 0)) : 1);
</script>

{#if !predSets.length || !gtSets.length}
  <div class="card empty">
    <strong>Evaluating needs ground truth and predictions</strong>
    <p class="hint">Add a model's output (COCO results, a COCO or kwcoco file with scores, or YOLO with confidences) as a “Predictions” label set in Sources, next to the ground truth.</p>
  </div>
{:else}
  <form class="controls card" onsubmit={(e) => { e.preventDefault(); run(); }}>
    <label>Ground truth
      <select class="input" bind:value={gt}>{#each gtSets as s (s.i)}<option value={s.i}>{s.name}</option>{/each}</select>
    </label>
    <label>Predictions
      <select class="input" bind:value={pred}>{#each predSets as s (s.i)}<option value={s.i}>{s.name}</option>{/each}</select>
    </label>
    <label title="How much a prediction must overlap the object to count as found">Overlap (IoU) {Number(iou).toFixed(2)}
      <input type="range" min="0.1" max="0.95" step="0.05" bind:value={iou} />
    </label>
    <label title="Predictions below this confidence are ignored for precision, recall and the matrix (mAP uses all of them)">Confidence {Math.round(score * 100)}%
      <input type="range" min="0" max="0.95" step="0.05" bind:value={score} />
    </label>
    <button class="btn primary" type="submit" disabled={running}><Play size={15} />{running ? 'Evaluating…' : result ? 'Evaluate again' : 'Evaluate'}</button>
  </form>

  {#if error}<p class="err">{error}</p>{/if}

  {#if result}
    {#if result.no_size}<p class="hint warn">{n(result.no_size)} images were skipped: one set uses 0–1 coordinates and their pixel size isn't known (Overview › Read sizes).</p>{/if}
    <div class="kpis">
      <div class="kpi card"><strong>{f(result.map50)}</strong><span>mAP@0.5</span></div>
      <div class="kpi card"><strong>{f(result.map)}</strong><span>mAP@0.5:0.95</span></div>
      <div class="kpi card"><strong>{pct(result.precision)}</strong><span>precision</span></div>
      <div class="kpi card"><strong>{pct(result.recall)}</strong><span>recall</span></div>
      <div class="kpi card"><strong>{f(result.f1, 2)}</strong><span>F1</span></div>
      <div class="kpi card small">
        <span><b>{n(result.tp)}</b> found</span>
        <span><b>{n(result.fp)}</b> false alarms</span>
        <span><b>{n(result.fn)}</b> missed</span>
      </div>
    </div>

    <div class="head2">
      <h2>Classes</h2>
      <span class="grow"></span>
      <select class="input sort" bind:value={classSort} aria-label="Order">
        <option value="gt">Most ground truth</option>
        <option value="worst">Worst first</option>
        <option value="ap">Best first</option>
        <option value="fp">Most false alarms</option>
        <option value="fn">Most missed</option>
      </select>
    </div>
    <div class="card tablewrap">
      <table>
        <thead>
          <tr>
            <th>Class</th>
            <th class="num">Truth</th>
            <th class="num">Predicted</th>
            <th class="num">AP@0.5</th>
            <th class="num">AP</th>
            <th class="num">Precision</th>
            <th class="num">Recall</th>
            <th class="num">False alarms</th>
            <th class="num">Missed</th>
            <th>Precision × recall</th>
          </tr>
        </thead>
        <tbody>
          {#each classes as c (c.category)}
            <tr>
              <td><button class="link" onclick={() => openClass(c, 'errors_desc')}><span class="dot" style:background={classColor(c.category)}></span>{c.name}</button></td>
              <td class="num">{n(c.gt)}</td>
              <td class="num">{n(c.preds)}</td>
              <td class="num strong">{f(c.ap50)}</td>
              <td class="num">{f(c.ap)}</td>
              <td class="num">{pct(c.precision)}</td>
              <td class="num">{pct(c.recall)}</td>
              <td class="num">{#if c.fp}<button class="link" onclick={() => openClass(c, 'fp_desc')}>{n(c.fp)}</button>{:else}0{/if}</td>
              <td class="num">{#if c.fn}<button class="link" onclick={() => openClass(c, 'fn_desc')}>{n(c.fn)}</button>{:else}0{/if}</td>
              <td>
                {#if c.pr?.length}
                  <svg class="pr" viewBox="-2 -2 104 64" role="img" aria-label="Precision–recall curve for {c.name}">
                    <rect x="0" y="0" width="100" height="60" />
                    <path d={curve(c.pr)} style:stroke={classColor(c.category)} />
                  </svg>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>

    <div class="head2">
      <h2>Confusion matrix</h2>
      <span class="hint">Rows: the truth. Columns: what the model said. Click a cell to see those images.</span>
    </div>
    <div class="card tablewrap matrix">
      <table>
        <thead>
          <tr>
            <th class="corner">truth ↓ · model →</th>
            {#each result.confusion.labels as l, c (c)}<th class="col" class:hl={hover?.[1] === c} title={l}><span>{l}</span></th>{/each}
          </tr>
        </thead>
        <tbody>
          {#each result.confusion.cells as row, r (r)}
            <tr>
              <th class="rowh truncate" class:hl={hover?.[0] === r} title={result.confusion.labels[r]}>{result.confusion.labels[r]}</th>
              {#each row as v, c (c)}
                {@const diag = r === c}
                <td
                  class="cell"
                  class:diag
                  class:zero={!v}
                  style:--a={v ? (diag ? 0.15 + (0.85 * v) / diagMax : 0.15 + (0.85 * v) / cellMax) : 0}
                  onmouseenter={() => (hover = [r, c])}
                  onmouseleave={() => (hover = null)}
                >
                  {#if v}<button onclick={() => openCell(r, c)} title="{result.confusion.labels[r]} labelled, {result.confusion.labels[c]} predicted: {n(v)}">{n(v)}</button>{/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if !running}
    <p class="hint">Choose the two label sets and press Evaluate. Results stay until the labels change.</p>
  {/if}
{/if}

<style>
  .empty {
    padding: 18px 20px;
  }
  .empty p {
    margin: 6px 0 0;
  }
  .controls {
    display: flex;
    align-items: flex-end;
    gap: 18px;
    flex-wrap: wrap;
    padding: 12px 16px;
  }
  .controls label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12.5px;
    color: var(--text-2);
  }
  .controls select {
    min-height: 32px;
    padding: 3px 8px;
    min-width: 160px;
  }
  .controls input[type='range'] {
    width: 150px;
  }
  .err {
    color: var(--danger);
  }
  .warn {
    color: var(--warning);
    margin-top: 10px;
  }
  .kpis {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
    gap: 10px;
    margin-top: 14px;
  }
  .kpi {
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
  }
  .kpi strong {
    font-size: 22px;
  }
  .kpi span {
    font-size: 12px;
    color: var(--muted);
  }
  .kpi.small span {
    font-size: 12.5px;
    color: var(--text-2);
  }
  .head2 {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 24px 0 10px;
  }
  .head2 h2 {
    font-size: 15px;
    margin: 0;
  }
  .grow {
    flex: 1;
  }
  .sort {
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
    border-collapse: collapse;
    font-size: 13px;
    width: 100%;
  }
  th,
  td {
    padding: 6px 12px;
    text-align: left;
    border-bottom: 1px solid var(--border);
    white-space: nowrap;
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
  .strong {
    font-weight: 600;
  }
  .link {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    border: none;
    background: none;
    padding: 0;
    font: inherit;
    color: inherit;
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
  }
  .pr {
    width: 90px;
    height: 54px;
    display: block;
  }
  .pr rect {
    fill: var(--surface-2);
    stroke: var(--border);
    stroke-width: 0.5;
  }
  .pr path {
    fill: none;
    stroke-width: 2;
  }
  .matrix table {
    width: auto;
  }
  .matrix th,
  .matrix td {
    padding: 0;
    border: none;
  }
  .corner {
    padding: 4px 8px !important;
    vertical-align: bottom;
    font-weight: 500;
  }
  .col {
    height: 110px;
    vertical-align: bottom;
    width: 38px;
  }
  .col span {
    display: block;
    writing-mode: vertical-rl;
    transform: rotate(180deg);
    max-height: 105px;
    overflow: hidden;
    text-overflow: ellipsis;
    padding: 4px 0;
    margin: 0 auto;
  }
  .rowh {
    padding: 0 10px !important;
    max-width: 180px;
    text-align: right;
    font-weight: 500;
  }
  .hl {
    color: var(--accent);
  }
  .cell {
    width: 38px;
    height: 30px;
    text-align: center;
    background: color-mix(in srgb, var(--danger) calc(var(--a) * 100%), transparent);
    border: 1px solid var(--surface) !important;
  }
  .cell.diag {
    background: color-mix(in srgb, var(--success) calc(var(--a) * 100%), transparent);
  }
  .cell.zero {
    background: var(--surface-2);
  }
  .cell button {
    width: 100%;
    height: 100%;
    border: none;
    background: none;
    font: 12px var(--font);
    font-variant-numeric: tabular-nums;
    color: var(--text);
    cursor: pointer;
  }
  .cell button:hover {
    outline: 2px solid var(--accent);
    outline-offset: -2px;
  }
</style>
