<script>
  // Labels drawn over a picture (read-only): boxes and outlines per label set, in the picture's
  // shown pixels. Sits on top of an <img> with object-fit: contain and lines up with it.
  // Ground truth is solid, predictions dashed.
  import { classColor, frame, mapBox, mapRing } from '../../lib/review.js';

  /** item: a browse item; sets: the overview's set stats; shown: set indexes to draw (null: all);
   * natural: the picture's size when it's the real size (full-size image or video). */
  let { item, sets, shown = null, natural = null, labels = false, minScore = 0, highlight = null, selected = null } = $props();

  let drawn = $derived.by(() => {
    const out = [];
    let size = null;
    let unsized = 0;
    for (const sa of item?.sets || []) {
      if (shown && !shown.includes(sa.set)) continue;
      const info = sets[sa.set];
      if (!info) continue;
      const fr = frame(item, info, natural);
      if (!fr) {
        unsized += sa.anns.length;
        continue;
      }
      size ??= fr.size;
      const pred = info.role === 'predictions';
      for (const a of sa.anns) {
        if (pred && a.score != null && a.score < minScore) continue;
        out.push({
          key: `${sa.set}:${a.id}`,
          set: sa.set,
          id: a.id,
          color: classColor(a.category),
          pred,
          box: a.bbox ? mapBox(fr.matrix, a.bbox) : null,
          rings: a.poly ? a.poly.map((r) => mapRing(fr.matrix, r)) : null,
          points: a.keypoints ? keypoints(fr.matrix, a.keypoints) : null,
          score: a.score,
          category: a.category,
          edited: a.edited,
        });
      }
    }
    return { items: out, size, unsized };
  });

  function keypoints(m, kp) {
    const pts = [];
    for (let i = 0; i + 2 < kp.length; i += 3) {
      if (kp[i + 2] <= 0) continue;
      const [x, y] = mapRing(m, [kp[i], kp[i + 1]]);
      pts.push([x, y]);
    }
    return pts;
  }

  let font = $derived(drawn.size ? Math.max(drawn.size[0], drawn.size[1]) / 55 : 10);
  const pointsAttr = (ring) => {
    let s = '';
    for (let i = 0; i + 1 < ring.length; i += 2) s += `${ring[i]},${ring[i + 1]} `;
    return s;
  };
</script>

{#if drawn.size}
  <svg class="overlay" viewBox="0 0 {drawn.size[0]} {drawn.size[1]}" preserveAspectRatio="xMidYMid meet" aria-hidden="true">
    {#each drawn.items as d (d.key)}
      {@const on = selected === d.key || highlight === d.key}
      <g style:--c={d.color} class:pred={d.pred} class:on>
        {#if d.rings}
          {#each d.rings as ring, r (r)}
            <polygon points={pointsAttr(ring)} vector-effect="non-scaling-stroke" />
          {/each}
        {:else if d.box}
          <rect x={d.box[0]} y={d.box[1]} width={d.box[2]} height={d.box[3]} vector-effect="non-scaling-stroke" />
        {/if}
        {#if d.points}
          {#each d.points as p, k (k)}
            <circle cx={p[0]} cy={p[1]} r={font / 4} />
          {/each}
        {/if}
        {#if labels && d.box}
          <text x={d.box[0] + font * 0.2} y={Math.max(font, d.box[1] - font * 0.25)} font-size={font}>{d.score != null ? `${Math.round(d.score * 100)}%` : ''}</text>
        {/if}
      </g>
    {/each}
  </svg>
{/if}
{#if drawn.unsized}
  <span class="unsized" title="The picture's size isn't known yet, so pixel labels can't be placed. Open it, or read image headers on the Overview tab.">{drawn.unsized} not drawn</span>
{/if}

<style>
  .overlay {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    pointer-events: none;
    overflow: visible;
  }
  rect,
  polygon {
    fill: color-mix(in srgb, var(--c) 10%, transparent);
    stroke: var(--c);
    stroke-width: 1.6;
  }
  .pred rect,
  .pred polygon {
    fill: none;
    stroke-dasharray: 5 3;
  }
  .on rect,
  .on polygon {
    stroke-width: 3;
    fill: color-mix(in srgb, var(--c) 22%, transparent);
  }
  circle {
    fill: var(--c);
  }
  text {
    fill: #fff;
    paint-order: stroke;
    stroke: rgba(0, 0, 0, 0.7);
    stroke-width: 3px;
    font-weight: 700;
    font-family: var(--font);
  }
  .unsized {
    position: absolute;
    left: 6px;
    bottom: 6px;
    padding: 1px 6px;
    border-radius: 999px;
    background: rgba(0, 0, 0, 0.6);
    color: #fff;
    font-size: 11px;
  }
</style>
