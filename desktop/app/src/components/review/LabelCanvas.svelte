<script>
  // The viewer's picture (or video frame) with its labels, zoom and pan, and label editing:
  // select, move and resize boxes, drag outline points (double-click an edge to add one,
  // Alt-click a point to remove it), draw new boxes and outlines. Changes are sent as edits
  // through `oncommit(op)` when the mouse is let go.
  import { classColor, boxToSet, dragBox, frame, inRing, mapBox, mapRing, nearestEdge, ringBounds, ringToSet, tidy } from '../../lib/review.js';

  let {
    item,
    sets,
    shown = null,
    minScore = 0,
    src = null,
    fallback = null,
    natural = null,
    /** What to say while the picture's size isn't known. */
    waiting = 'Loading the picture…',
    video = null,
    tool = 'select',
    target = null,
    category = 0,
    selected = null,
    labels = true,
    onselect,
    oncommit,
    onnatural,
    /** The full-size picture didn't load. */
    onfail,
    onframe,
  } = $props();

  let viewport = $state();
  let videoEl = $state();
  let vw = $state(0);
  let vh = $state(0);
  let s = $state(1);
  let tx = $state(0);
  let ty = $state(0);
  let fitted = $state('');
  /** A drag in progress: { kind: 'pan' | 'box' | 'vertex' | 'poly-move' | 'draw-box', ... }. */
  let drag = $state(null);
  /** Outline being drawn (shown pixels). */
  let drawing = $state(null);
  let cursor = $state(null);
  let imgLoaded = $state(false);
  let playing = $state(false);
  let time = $state(0);
  let duration = $state(0);

  // One frame per label set (they can differ in units and orientation).
  let frames = $derived((sets || []).map((info) => (info ? frame(item, info, natural) : null)));
  let size = $derived(frames.find(Boolean)?.size || natural || null);

  let anns = $derived.by(() => {
    const out = [];
    for (const sa of item?.sets || []) {
      if (shown && !shown.includes(sa.set)) continue;
      const fr = frames[sa.set];
      const info = sets[sa.set];
      if (!fr || !info) continue;
      const pred = info.role === 'predictions';
      for (const a of sa.anns) {
        if (pred && a.score != null && a.score < minScore) continue;
        const rings = a.poly ? a.poly.map((r) => mapRing(fr.matrix, r)) : null;
        const box = a.bbox ? mapBox(fr.matrix, a.bbox) : rings ? ringBounds(rings) : null;
        if (!box) continue;
        // Keypoints (x, y, visibility) are shown, not edited.
        const points = [];
        for (let k = 0; a.keypoints && k + 2 < a.keypoints.length; k += 3) {
          if (a.keypoints[k + 2] > 0) points.push(mapRing(fr.matrix, [a.keypoints[k], a.keypoints[k + 1]]));
        }
        out.push({ key: `${sa.set}:${a.id}`, set: sa.set, id: a.id, category: a.category, score: a.score, pred, box, rings, points, mask: a.mask, edited: a.edited, area: box[2] * box[3] });
      }
    }
    return out;
  });
  let current = $derived(anns.find((a) => a.key === selected) || null);

  // Fit the picture when it (or the window) changes size.
  $effect(() => {
    const key = `${item?.key}|${size?.[0]}x${size?.[1]}|${vw}x${vh}`;
    if (!size || !vw || key === fitted) return;
    fitted = key;
    fit();
  });

  export function fit() {
    if (!size || !vw) return;
    s = Math.min(vw / size[0], vh / size[1]) * 0.96;
    tx = (vw - size[0] * s) / 2;
    ty = (vh - size[1] * s) / 2;
  }

  export function zoomBy(factor, cx = vw / 2, cy = vh / 2) {
    // Up to 40× (and the stage at most 100,000 pixels across).
    const cap = size ? 100000 / Math.max(size[0], size[1]) : 40;
    const next = Math.min(40, cap, Math.max(0.02, s * factor));
    tx = cx - ((cx - tx) * next) / s;
    ty = cy - ((cy - ty) * next) / s;
    s = next;
  }

  export function actualSize() {
    zoomBy(1 / s);
  }

  /** Cancel a drawing in progress; true if there was one. */
  export function cancel() {
    if (drawing || drag) {
      drawing = null;
      drag = null;
      return true;
    }
    return false;
  }

  export function finishOutline() {
    if (drawing && drawing.length >= 6) commitOutline(drawing);
    drawing = null;
  }

  // ----- video -----

  export function togglePlay() {
    if (!videoEl) return;
    if (videoEl.paused) videoEl.play();
    else videoEl.pause();
  }

  export function stepFrame(delta) {
    if (!videoEl || !video) return;
    videoEl.pause();
    const f = Math.max(0, Math.round(videoEl.currentTime * video.fps) + delta);
    videoEl.currentTime = (f + 0.5) / video.fps;
  }

  export function seekFrame(f) {
    if (videoEl && video) videoEl.currentTime = (f + 0.5) / video.fps;
  }

  $effect(() => {
    if (video && videoEl && video.seek != null) {
      const t = (video.seek + 0.5) / video.fps;
      if (Math.abs(videoEl.currentTime - t) > 0.5 / video.fps) videoEl.currentTime = t;
    }
  });

  function timeUpdate() {
    time = videoEl.currentTime;
    if (video) onframe?.(Math.floor(videoEl.currentTime * video.fps));
  }

  // ----- pointer -----

  function point(e) {
    const r = viewport.getBoundingClientRect();
    return [(e.clientX - r.left - tx) / s, (e.clientY - r.top - ty) / s];
  }

  const handleSize = () => 7 / s;

  function boxHandles(b) {
    const [x, y, w, h] = b;
    return [
      ['nw', x, y],
      ['n', x + w / 2, y],
      ['ne', x + w, y],
      ['e', x + w, y + h / 2],
      ['se', x + w, y + h],
      ['s', x + w / 2, y + h],
      ['sw', x, y + h],
      ['w', x, y + h / 2],
    ];
  }

  function hit(x, y) {
    const tol = 4 / s;
    let best = null;
    for (const a of anns) {
      const [bx, by, bw, bh] = a.box;
      const inBox = x >= bx - tol && x <= bx + bw + tol && y >= by - tol && y <= by + bh + tol;
      if (!inBox) continue;
      if (a.rings && !a.rings.some((r) => inRing(r, x, y))) {
        // Near the outline counts too.
        if (!a.rings.some((r) => (nearestEdge(r, x, y)?.dist ?? Infinity) < tol * 2)) continue;
      }
      if (!best || a.area < best.area) best = a;
    }
    return best;
  }

  function pointerdown(e) {
    if (e.button === 1 || (e.button === 0 && (tool === 'pan' || e.getModifierState?.('Space')))) {
      drag = { kind: 'pan', x: e.clientX, y: e.clientY, tx, ty };
      viewport.setPointerCapture(e.pointerId);
      return;
    }
    if (e.button !== 0 || !size) return;
    const [x, y] = point(e);
    if (tool === 'box') {
      if (target == null || !frames[target]) return;
      drag = { kind: 'draw-box', x0: x, y0: y, box: [x, y, 0, 0] };
      viewport.setPointerCapture(e.pointerId);
      return;
    }
    if (tool === 'poly') {
      if (target == null || !frames[target]) return;
      if (!drawing) drawing = [x, y];
      else if (drawing.length >= 6 && Math.hypot(drawing[0] - x, drawing[1] - y) < 8 / s) finishOutline();
      else drawing = [...drawing, x, y];
      return;
    }
    // Select: handles of the selected label first.
    if (current) {
      const hs = handleSize() * 1.6;
      if (current.rings) {
        for (let r = 0; r < current.rings.length; r++) {
          const ring = current.rings[r];
          for (let i = 0; i + 1 < ring.length; i += 2) {
            if (Math.hypot(ring[i] - x, ring[i + 1] - y) <= hs) {
              if (e.altKey && ring.length > 6) {
                const rings = current.rings.map((rr, k) => (k === r ? [...rr.slice(0, i), ...rr.slice(i + 2)] : rr));
                commitRings(current, rings);
                return;
              }
              drag = { kind: 'vertex', ann: current, ring: r, index: i, rings: current.rings.map((rr) => [...rr]) };
              viewport.setPointerCapture(e.pointerId);
              return;
            }
          }
        }
      } else {
        for (const [handle, hx, hy] of boxHandles(current.box)) {
          if (Math.abs(hx - x) <= hs && Math.abs(hy - y) <= hs) {
            drag = { kind: 'box', ann: current, handle, x0: x, y0: y, box: current.box };
            viewport.setPointerCapture(e.pointerId);
            return;
          }
        }
      }
    }
    const a = hit(x, y);
    onselect?.(a?.key || null);
    if (a && !a.mask) {
      drag = a.rings ? { kind: 'poly-move', ann: a, x0: x, y0: y, rings: a.rings, moved: false } : { kind: 'box', ann: a, handle: 'move', x0: x, y0: y, box: a.box, moved: false };
      viewport.setPointerCapture(e.pointerId);
    } else if (!a) {
      drag = { kind: 'pan', x: e.clientX, y: e.clientY, tx, ty };
      viewport.setPointerCapture(e.pointerId);
    }
  }

  function pointermove(e) {
    if (size) cursor = point(e);
    if (!drag) return;
    if (drag.kind === 'pan') {
      tx = drag.tx + e.clientX - drag.x;
      ty = drag.ty + e.clientY - drag.y;
      return;
    }
    const [x, y] = point(e);
    if (drag.kind === 'draw-box') {
      drag = { ...drag, box: [Math.min(drag.x0, x), Math.min(drag.y0, y), Math.abs(x - drag.x0), Math.abs(y - drag.y0)] };
    } else if (drag.kind === 'box') {
      drag = { ...drag, moved: true, live: dragBox(drag.box, drag.handle, x - drag.x0, y - drag.y0) };
    } else if (drag.kind === 'vertex') {
      const rings = drag.rings.map((r) => [...r]);
      rings[drag.ring][drag.index] = x;
      rings[drag.ring][drag.index + 1] = y;
      drag = { ...drag, live: rings, moved: true };
    } else if (drag.kind === 'poly-move') {
      const [dx, dy] = [x - drag.x0, y - drag.y0];
      drag = { ...drag, moved: true, live: drag.rings.map((r) => r.map((v, i) => v + (i % 2 ? dy : dx))) };
    }
  }

  function pointerup() {
    const d = drag;
    drag = null;
    if (!d) return;
    if (d.kind === 'draw-box') {
      if (d.box[2] * s >= 4 && d.box[3] * s >= 4) {
        const fr = frames[target];
        oncommit?.({ op: 'add_ann', set: target, image: item.key, category, bbox: tidy(boxToSet(fr, d.box), sets[target].units) });
      }
    } else if (d.kind === 'box' && d.moved && d.live) {
      const fr = frames[d.ann.set];
      if (d.live[2] * s >= 2 && d.live[3] * s >= 2) oncommit?.({ op: 'set_geometry', set: d.ann.set, id: d.ann.id, bbox: tidy(boxToSet(fr, d.live), sets[d.ann.set].units) });
    } else if ((d.kind === 'vertex' || d.kind === 'poly-move') && d.moved && d.live) {
      commitRings(d.ann, d.live);
    }
  }

  function commitRings(a, rings) {
    const fr = frames[a.set];
    oncommit?.({ op: 'set_geometry', set: a.set, id: a.id, poly: rings.map((r) => tidy(ringToSet(fr, r), sets[a.set].units)) });
  }

  function commitOutline(ring) {
    const fr = frames[target];
    const r = tidy(ringToSet(fr, ring), sets[target].units);
    const b = ringBounds([r]);
    oncommit?.({ op: 'add_ann', set: target, image: item.key, category, poly: [r], bbox: tidy(b, sets[target].units) });
  }

  function dblclick(e) {
    if (tool === 'poly') {
      // The click before this one added the point already.
      finishOutline();
      return;
    }
    if (!current?.rings) return;
    const [x, y] = point(e);
    for (let r = 0; r < current.rings.length; r++) {
      const edge = nearestEdge(current.rings[r], x, y);
      if (edge && edge.dist < 8 / s) {
        const ring = [...current.rings[r]];
        ring.splice(2 * edge.index + 2, 0, edge.x, edge.y);
        commitRings(current, current.rings.map((rr, k) => (k === r ? ring : rr)));
        return;
      }
    }
  }

  function wheel(e) {
    e.preventDefault();
    const r = viewport.getBoundingClientRect();
    zoomBy(Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.0015)), e.clientX - r.left, e.clientY - r.top);
  }

  // Drawn geometry, with a drag in progress applied.
  function boxOf(a) {
    return drag?.ann?.key === a.key && drag.live && drag.kind === 'box' ? drag.live : a.box;
  }
  function ringsOf(a) {
    return drag?.ann?.key === a.key && drag.live && drag.kind !== 'box' ? drag.live : a.rings;
  }
  const pts = (ring) => {
    let out = '';
    for (let i = 0; i + 1 < ring.length; i += 2) out += `${ring[i]},${ring[i + 1]} `;
    return out;
  };
  let font = $derived(13 / s);
  const fmtTime = (t) => `${Math.floor(t / 60)}:${String(Math.floor(t % 60)).padStart(2, '0')}`;
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="viewport"
  class:crosshair={tool === 'box' || tool === 'poly'}
  class:grab={tool === 'pan' || drag?.kind === 'pan'}
  bind:this={viewport}
  bind:clientWidth={vw}
  bind:clientHeight={vh}
  onpointerdown={pointerdown}
  onpointermove={pointermove}
  onpointerup={pointerup}
  onpointercancel={() => (drag = null)}
  onpointerleave={() => (cursor = null)}
  ondblclick={dblclick}
  onwheel={wheel}
>
  {#if size}
    <!-- Sized to the zoom (not a CSS scale), so lines and labels keep their on-screen size. -->
    <div class="stage" style:width="{size[0] * s}px" style:height="{size[1] * s}px" style:transform="translate({tx}px, {ty}px)">
      {#if video}
        <!-- svelte-ignore a11y_media_has_caption -->
        <video
          bind:this={videoEl}
          src={video.src}
          preload="auto"
          onloadedmetadata={() => { duration = videoEl.duration; onnatural?.([videoEl.videoWidth, videoEl.videoHeight]); if (video.seek != null) seekFrame(video.seek); }}
          ontimeupdate={timeUpdate}
          onplay={() => (playing = true)}
          onpause={() => (playing = false)}
        ></video>
      {:else}
        <!-- A blank of the picture's size shows where it is until (or if it never) loads. -->
        <div class="blank"></div>
        {#if fallback && !imgLoaded}<img src={fallback} alt="" draggable="false" />{/if}
        {#if src}<img src={src} alt="" draggable="false" class:hidden={!imgLoaded} onload={(e) => { imgLoaded = true; onnatural?.([e.currentTarget.naturalWidth, e.currentTarget.naturalHeight]); }} onerror={() => { imgLoaded = false; onfail?.(); }} />{/if}
      {/if}
      <svg viewBox="0 0 {size[0]} {size[1]}" width={size[0] * s} height={size[1] * s}>
        {#each anns as a (a.key)}
          {@const on = a.key === selected}
          {@const rings = ringsOf(a)}
          {@const b = boxOf(a)}
          <g class:pred={a.pred} class:on style:--c={classColor(a.category)}>
            {#if rings}
              {#each rings as ring, r (r)}<polygon points={pts(ring)} vector-effect="non-scaling-stroke" />{/each}
            {:else}
              <rect x={b[0]} y={b[1]} width={b[2]} height={b[3]} vector-effect="non-scaling-stroke" />
            {/if}
            {#each a.points as [px, py], k (k)}<circle class="kp" cx={px} cy={py} r={3 / s} vector-effect="non-scaling-stroke" />{/each}
            {#if labels}
              <text x={b[0]} y={b[1] - 3 / s} font-size={font} vector-effect="non-scaling-stroke">{a.score != null ? `${Math.round(a.score * 100)}%` : ''}{a.edited ? ' ✎' : ''}</text>
            {/if}
          </g>
        {/each}
        {#if current && !current.mask}
          {#if current.rings}
            {#each ringsOf(current) as ring, r (r)}
              {#each { length: ring.length / 2 } as _, k (k)}
                <circle class="handle" cx={ring[2 * k]} cy={ring[2 * k + 1]} r={handleSize() * 0.8} vector-effect="non-scaling-stroke" />
              {/each}
            {/each}
          {:else}
            {#each boxHandles(boxOf(current)) as [h, hx, hy] (h)}
              <rect class="handle {h}" x={hx - handleSize() / 2} y={hy - handleSize() / 2} width={handleSize()} height={handleSize()} vector-effect="non-scaling-stroke" />
            {/each}
          {/if}
        {/if}
        {#if drag?.kind === 'draw-box'}
          <rect class="drawing" x={drag.box[0]} y={drag.box[1]} width={drag.box[2]} height={drag.box[3]} vector-effect="non-scaling-stroke" style:--c={classColor(category)} />
        {/if}
        {#if drawing}
          <polyline class="drawing" points={pts(cursor ? [...drawing, ...cursor] : drawing)} vector-effect="non-scaling-stroke" style:--c={classColor(category)} />
          {#each { length: drawing.length / 2 } as _, k (k)}
            <circle class="handle" cx={drawing[2 * k]} cy={drawing[2 * k + 1]} r={handleSize() * (k === 0 ? 1.1 : 0.7)} vector-effect="non-scaling-stroke" />
          {/each}
        {/if}
      </svg>
    </div>
  {:else}
    <div class="waiting">
      {#if src}<img src={src} alt="" class="probe" onload={(e) => onnatural?.([e.currentTarget.naturalWidth, e.currentTarget.naturalHeight])} onerror={() => onfail?.()} />{/if}
      {#if video}<!-- svelte-ignore a11y_media_has_caption --><video src={video.src} preload="metadata" class="probe" onloadedmetadata={(e) => onnatural?.([e.currentTarget.videoWidth, e.currentTarget.videoHeight])}></video>{/if}
      <span>{waiting}</span>
    </div>
  {/if}
  {#if cursor && size && (tool === 'box' || tool === 'poly')}
    <span class="coords mono">{Math.round(cursor[0])}, {Math.round(cursor[1])}</span>
  {/if}
</div>

{#if video && size}
  <div class="transport">
    <button class="btn sm" onclick={togglePlay} title="Play or pause (Space)">{playing ? 'Pause' : 'Play'}</button>
    <button class="btn sm ghost" onclick={() => stepFrame(-1)} title="Previous frame (,)">‹ Frame</button>
    <button class="btn sm ghost" onclick={() => stepFrame(1)} title="Next frame (.)">Frame ›</button>
    <input type="range" min="0" max={duration || 0} step="any" value={time} oninput={(e) => videoEl && (videoEl.currentTime = Number(e.currentTarget.value))} />
    <span class="mono">{fmtTime(time)} / {fmtTime(duration)} · frame {Math.floor(time * (video.fps || 30))}</span>
  </div>
{/if}

<style>
  .viewport {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    background: #0b0f14;
    touch-action: none;
    user-select: none;
    cursor: default;
  }
  .viewport.crosshair {
    cursor: crosshair;
  }
  .viewport.grab {
    cursor: grab;
  }
  .stage {
    position: absolute;
    left: 0;
    top: 0;
    transform-origin: 0 0;
  }
  .stage img,
  .stage video,
  .blank {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    display: block;
  }
  .blank {
    background: repeating-conic-gradient(#1a2230 0% 25%, #141b26 0% 50%) 0 0 / 40px 40px;
  }
  .hidden {
    visibility: hidden;
  }
  svg {
    position: absolute;
    inset: 0;
    overflow: visible;
  }
  rect,
  polygon {
    fill: color-mix(in srgb, var(--c) 12%, transparent);
    stroke: var(--c);
    stroke-width: 2;
  }
  .pred rect,
  .pred polygon {
    fill: none;
    stroke-dasharray: 6 4;
  }
  .on rect,
  .on polygon {
    stroke-width: 3;
    fill: color-mix(in srgb, var(--c) 25%, transparent);
  }
  text {
    fill: #fff;
    paint-order: stroke;
    stroke: rgba(0, 0, 0, 0.75);
    stroke-width: 3px;
    font-weight: 700;
    font-family: var(--font);
    pointer-events: none;
  }
  .kp {
    fill: var(--c);
    stroke: #fff;
    stroke-width: 1;
  }
  .handle {
    fill: #fff;
    stroke: #0b63c5;
    stroke-width: 1.5;
    stroke-dasharray: none;
  }
  .drawing {
    fill: color-mix(in srgb, var(--c) 15%, transparent);
    stroke: var(--c);
    stroke-width: 2;
    stroke-dasharray: 4 3;
  }
  polyline.drawing {
    fill: none;
  }
  .waiting {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    color: #8a97a8;
  }
  .probe {
    position: absolute;
    width: 1px;
    height: 1px;
    opacity: 0;
  }
  .coords {
    position: absolute;
    right: 10px;
    bottom: 8px;
    color: #c9d6e8;
    background: rgba(0, 0, 0, 0.5);
    padding: 1px 6px;
    border-radius: 4px;
    font-size: 11px;
  }
  .transport {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    background: #0e141c;
    color: #c9d6e8;
    border-top: 1px solid #1c2633;
  }
  .transport input {
    flex: 1;
  }
  .transport .mono {
    font-size: 12px;
    white-space: nowrap;
  }
</style>
