<script>
  // The image viewer: one image (or a video and its labelled frames) full size with its labels,
  // tools to correct them, its review state, problems and details. Keys: ←/→ images, V B P H
  // tools, 1–9 classes, Delete, A accept a prediction, R reviewed (and next), F flag, X exclude,
  // Ctrl+Z / Ctrl+Shift+Z undo and redo, 0 fit, L labels, Esc cancel / close.
  import X from '@lucide/svelte/icons/x';
  import ChevronLeft from '@lucide/svelte/icons/chevron-left';
  import ChevronRight from '@lucide/svelte/icons/chevron-right';
  import MousePointer from '@lucide/svelte/icons/mouse-pointer';
  import SquareDashed from '@lucide/svelte/icons/square-dashed';
  import Pentagon from '@lucide/svelte/icons/pentagon';
  import Hand from '@lucide/svelte/icons/hand';
  import Undo2 from '@lucide/svelte/icons/undo-2';
  import Redo2 from '@lucide/svelte/icons/redo-2';
  import Maximize from '@lucide/svelte/icons/maximize';
  import ZoomIn from '@lucide/svelte/icons/zoom-in';
  import ZoomOut from '@lucide/svelte/icons/zoom-out';
  import Check from '@lucide/svelte/icons/check';
  import Flag from '@lucide/svelte/icons/flag';
  import Ban from '@lucide/svelte/icons/ban';
  import Trash from '@lucide/svelte/icons/trash-2';
  import CheckCheck from '@lucide/svelte/icons/check-check';
  import Snowflake from '@lucide/svelte/icons/snowflake';
  import Film from '@lucide/svelte/icons/film';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import Copy from '@lucide/svelte/icons/copy';
  import Eye from '@lucide/svelte/icons/eye';
  import EyeOff from '@lucide/svelte/icons/eye-off';
  import { untrack } from 'svelte';
  import LabelCanvas from './LabelCanvas.svelte';
  import { session } from '../../lib/review.svelte.js';
  import { mediaBase, review, thumbnail } from '../../lib/platform.js';
  import { app } from '../../lib/state.svelte.js';
  import { STATUS, classColor, mediaUrl, n, uprightSize } from '../../lib/review.js';
  import { bytes } from '../../lib/format.js';

  const COLD = /^(NEARLINE|COLDLINE|ARCHIVE)$/i;
  const FULL_MAX = 64 * 1024 * 1024;

  let canvas = $state();
  let detail = $state(null);
  let error = $state('');
  let preview = $state(null);
  /** The preview's size: the picture's shape, enough for labels in 0–1 units (YOLO). */
  let previewSize = $state(null);
  let natural = $state(null);
  /** Reading the picture's size from its header (labels that don't give it), or why that failed. */
  let probing = $state(false);
  let sizeError = $state('');
  /** Why the full-size picture didn't load. */
  let fullError = $state('');
  let allowCold = $state(false);
  let tool = $state('select');
  let selected = $state(null);
  let labels = $state(true);
  let frames = $state([]);
  let currentFrame = $state(null);
  let note = $state('');
  let newTag = $state('');
  let showRecord = $state(false);

  let index = $derived(session.viewer?.index ?? null);
  let rows = $derived(session.viewer?.rows || null);
  let at = $derived(rows ? rows.indexOf(index) : -1);
  let sets = $derived(session.sets);
  let gtSets = $derived(sets.map((s, i) => ({ ...s, i })).filter((s) => s.role !== 'predictions'));
  let target = $state(null);
  let category = $state(app.prefs.review_class ?? 0);
  let classes = $derived([...session.categories].sort((a, b) => a.name.localeCompare(b.name)));
  let shown = $derived(session.shownSets);
  let videoAddon = $derived(!!app.prefs.review_video);

  let item = $derived(detail?.item || null);
  let isVideo = $derived(item && (item.kind === 'video' || item.kind === 'frame'));
  /** The frame row drawn while a video plays (the frame row itself when paused on it). */
  let frameItem = $derived(isVideo ? (frames.find((f) => f.frame === currentFrame) || (item.kind === 'frame' && currentFrame == null ? item : null)) : null);
  let drawn = $derived(isVideo ? frameItem || item : item);
  /** New labels go on a still or a labelled frame, not on a whole video. */
  let canDraw = $derived(target != null && !!drawn && drawn.kind !== 'video');
  let obj = $derived(item?.entry && item.bucket ? { bucket: item.bucket, path: item.entry.path, size: item.entry.size, generation: item.entry.generation, storage_class: item.entry.storage_class } : null);
  let cold = $derived(!!obj && COLD.test(obj.storage_class || ''));
  let fullSrc = $derived.by(() => {
    const base = mediaBase();
    if (!obj || !base || isVideo || item.missing) return null;
    if (app.prefs.review_full_res === false || obj.size > FULL_MAX || /\.tiff?$/i.test(obj.path)) return null;
    if (cold && !allowCold) return null;
    return mediaUrl(base, obj, { allowCold });
  });
  let video = $derived.by(() => {
    if (!isVideo || !videoAddon || !obj) return null;
    if (cold && !allowCold) return null;
    const fps = item.fps || frames.find((f) => f.fps)?.fps || 30;
    return { src: mediaUrl(mediaBase(), obj, { allowCold }), fps, seek: item.kind === 'frame' ? item.frame : null };
  });
  // Pixel labels on a full-size picture can use its real size; a preview's size is only its shape.
  let realNatural = $derived(natural && (fullSrc || video) ? natural : null);
  /** Every label set in 0–1 units (YOLO): any picture of the right shape will do to draw them. */
  let unitsOnly = $derived(sets.length > 0 && sets.every((s) => s.units === 'normalized'));
  /** No way to learn the size (not in storage, or it couldn't be read): a 4:3 blank for 0–1 labels. */
  let nominal = $derived(!!item && unitsOnly && !uprightSize(item) && !realNatural && !previewSize && !probing && (item.missing || (item.kind !== 'still' && !video) || (!!sizeError && (!fullSrc || !!fullError))));
  let canvasNatural = $derived(realNatural || (unitsOnly && previewSize) || (nominal ? [1000, 750] : null));
  let waiting = $derived(probing ? 'Reading the picture’s size…' : sizeError && (!fullSrc || fullError) ? `${sizeError}${fullError ? ` ${fullError}` : ''}` : 'Loading the picture…');

  async function load() {
    if (index == null || !session.id) return;
    const mine = index;
    try {
      const d = await review('image', { id: session.id, index: mine, query: session.fullQuery({ max_anns: 20000 }) });
      if (mine !== index) return;
      const first = detail?.item?.index !== d.item.index;
      detail = d;
      error = '';
      if (first) {
        note = d.item.state.note || '';
        selected = null;
        natural = null;
        previewSize = null;
        sizeError = '';
        fullError = '';
        currentFrame = null;
        allowCold = false;
        loadPreview(d.item);
        loadFrames(d.item);
        readSize(d.item);
      }
    } catch (err) {
      error = String(err?.message || err);
    }
  }

  async function loadPreview(it) {
    preview = null;
    if (!it.entry || it.kind !== 'still' || it.missing) return;
    try {
      const r = await thumbnail({ bucket: it.bucket, path: it.entry.path, generation: it.entry.generation || null, size: it.entry.size || 0, contentType: it.entry.content_type || null, storageClass: it.entry.storage_class || null, allowCold: false, maxMib: 64, edge: 1024 });
      if (detail?.item?.index !== it.index || !r.data_url) return;
      preview = r.data_url;
      const probe = new Image();
      probe.onload = () => {
        if (detail?.item?.index === it.index && probe.naturalWidth > 0) previewSize = [probe.naturalWidth, probe.naturalHeight];
      };
      probe.src = r.data_url;
    } catch {
      /* the full-size picture may still load */
    }
  }

  /** The picture's size from its header, when the labels don't give it (YOLO): labels are drawn
   * as soon as it's known, without waiting for the full-size picture. */
  async function readSize(it) {
    if (it.kind !== 'still' || it.missing || !it.entry || uprightSize(it)) return;
    probing = true;
    try {
      const probe = await review('probe_one', { id: session.id, index: it.index, allowCold: false });
      if (probe && detail?.item?.index === it.index) await load();
    } catch (err) {
      if (detail?.item?.index === it.index) sizeError = String(err?.message || err);
    } finally {
      if (detail?.item?.index === it.index) probing = false;
    }
  }

  /** The full-size picture didn't load: ask the app why (it answers with a status and a reason). */
  async function fullFailed() {
    const src = fullSrc;
    if (!src) return;
    let why = 'The full-size picture didn’t load';
    try {
      const r = await fetch(src, { headers: { Range: 'bytes=0-0' } });
      if (!r.ok) why += ` (${r.status}: ${(await r.text()).slice(0, 200)})`;
    } catch (err) {
      why += ` (${String(err?.message || err)})`;
    }
    if (src === fullSrc) fullError = `${why}${preview ? ': showing the preview.' : '.'}`;
  }

  async function loadFrames(it) {
    frames = [];
    const videoRow = it.kind === 'video' ? it.index : it.kind === 'frame' ? it.parent : null;
    if (videoRow == null) return;
    try {
      frames = await review('frames', { id: session.id, video: videoRow, query: session.fullQuery({ max_anns: 20000 }) });
    } catch {
      frames = [];
    }
  }

  // Load when the image changes, and again after corrections.
  $effect(() => {
    index;
    session.version;
    JSON.stringify(session.shownSets);
    untrack(load);
  });
  $effect(() => {
    if (target == null && gtSets.length) target = gtSets[0].i;
  });

  // The picture's real size, for images whose header wasn't read.
  function gotNatural(size) {
    natural = size;
    if (item && item.kind === 'still' && !uprightSize(item) && (fullSrc || video)) review('set_dims', { id: session.id, index: item.index, width: size[0], height: size[1] }).catch(() => {});
  }

  function go(delta) {
    if (!rows || at < 0) return;
    const next = rows[at + delta];
    if (next != null) session.viewer = { index: next, rows };
  }

  function close() {
    session.viewer = null;
  }

  async function commit(op) {
    if (await session.edit(op)) {
      if (op.op === 'add_ann') app.savePrefs({ review_class: op.category });
    }
  }

  function selectedAnn() {
    if (!selected || !drawn) return null;
    const [set, id] = selected.split(':').map(Number);
    const a = drawn.sets.find((s) => s.set === set)?.anns.find((x) => x.id === id);
    return a ? { set, id, ann: a } : null;
  }

  function deleteSelected() {
    const s = selectedAnn();
    if (!s) return;
    selected = null;
    commit({ op: 'delete_anns', set: s.set, ids: [s.id] });
  }

  function setClass(c) {
    category = c;
    const s = selectedAnn();
    if (s && s.ann.category !== c) commit({ op: 'set_category', set: s.set, ids: [s.id], category: c });
  }

  function accept(s = selectedAnn()) {
    if (!s || sets[s.set]?.role !== 'predictions') return;
    if (target == null) return app.toast('Add a ground-truth label set first (Sources).', 'warning');
    commit({ op: 'accept_pred', from: s.set, id: s.id, to: target });
  }

  async function status(st, next = false) {
    if (!drawn && !item) return;
    const key = (drawn || item).key;
    const current = (drawn || item).state.status;
    await session.setState([key], { status: current === st && !next ? 'unreviewed' : st });
    if (next) go(1);
  }

  function saveNote() {
    const key = (drawn || item)?.key;
    if (!key || note === ((drawn || item).state.note || '')) return;
    session.setState([key], { note: note.trim() ? note : null });
  }

  function addTag() {
    const t = newTag.trim();
    if (!t || !item) return;
    newTag = '';
    session.setState([(drawn || item).key], { addTags: [t] });
  }

  async function newClass() {
    const name = prompt('Name of the new class');
    if (!name?.trim()) return;
    if (await session.edit({ op: 'add_category', name: name.trim() })) {
      await session.reloadOverview();
      const c = session.categories.find((x) => x.name.toLowerCase() === name.trim().toLowerCase());
      if (c) setClass(c.index);
    }
  }

  function toggleSet(i) {
    const all = sets.map((_, k) => k);
    const now = session.shownSets ?? all;
    const next = now.includes(i) ? now.filter((k) => k !== i) : [...now, i].sort();
    session.shownSets = next.length === all.length ? null : next;
  }

  function keydown(e) {
    if (session.viewer == null) return;
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(e.target?.tagName || '');
    if (e.key === 'Escape') {
      if (typing) return e.target.blur();
      if (canvas?.cancel()) return;
      if (selected) return (selected = null);
      return close();
    }
    if (typing) return;
    const mod = e.ctrlKey || e.metaKey;
    if (mod && e.key.toLowerCase() === 'z') {
      e.preventDefault();
      return e.shiftKey ? session.redo() : session.undo();
    }
    if (mod && e.key.toLowerCase() === 'y') {
      e.preventDefault();
      return session.redo();
    }
    if (mod) return;
    const k = e.key;
    if (k === 'ArrowRight') go(1);
    else if (k === 'ArrowLeft') go(-1);
    else if (k === 'v' || k === 'V') tool = 'select';
    else if ((k === 'b' || k === 'B') && canDraw) tool = 'box';
    else if ((k === 'p' || k === 'P') && canDraw) tool = 'poly';
    else if (k === 'h' || k === 'H') tool = 'pan';
    else if (k === 'Delete' || k === 'Backspace') deleteSelected();
    else if (k === 'Enter') canvas?.finishOutline();
    else if (k === 'a' || k === 'A') accept();
    else if (k === 'r') status('reviewed', true);
    else if (k === 'R') status('reviewed');
    else if (k === 'f' || k === 'F') status('flagged');
    else if (k === 'x' || k === 'X') status('excluded');
    else if (k === '0') canvas?.fit();
    else if (k === '+' || k === '=') canvas?.zoomBy(1.25);
    else if (k === '-') canvas?.zoomBy(0.8);
    else if (k === 'l' || k === 'L') labels = !labels;
    else if (k === ' ' && video) {
      e.preventDefault();
      canvas?.togglePlay();
    } else if (k === ',' && video) canvas?.stepFrame(-1);
    else if (k === '.' && video) canvas?.stepFrame(1);
    else if (/^[1-9]$/.test(k) && classes[Number(k) - 1]) setClass(classes[Number(k) - 1].index);
    else return;
    e.preventDefault();
  }

  let imgState = $derived((drawn || item)?.state || { status: 'unreviewed', tags: [] });
  let problems = $derived(detail?.issues || []);
  const fmtSize = (w, h) => (w && h ? `${n(w)} × ${n(h)}` : '–');
</script>

<svelte:window onkeydown={keydown} />

<div class="viewer" role="dialog" aria-modal="true" aria-label="Image viewer">
  <header>
    <div class="nav">
      <button class="btn sm icon ghost dark" disabled={!rows || at <= 0} onclick={() => go(-1)} title="Previous (←)"><ChevronLeft size={18} /></button>
      <button class="btn sm icon ghost dark" disabled={!rows || at < 0 || at >= rows.length - 1} onclick={() => go(1)} title="Next (→)"><ChevronRight size={18} /></button>
      {#if rows && at >= 0}<span class="count">{n(at + 1)} of {n(rows.length)}</span>{/if}
    </div>
    <div class="title">
      <strong class="truncate">{item?.name || '…'}</strong>
      <span class="truncate mono path" title={item?.key}>{item?.bucket ? `gs://${item.bucket}/` : ''}{item?.entry?.path || item?.key || ''}</span>
    </div>
    <div class="tools" role="toolbar" aria-label="Tools">
      <button class="tool" class:on={tool === 'select'} onclick={() => (tool = 'select')} title="Select, move and resize (V)"><MousePointer size={16} /></button>
      <button class="tool" class:on={tool === 'box'} onclick={() => (tool = 'box')} title="Draw a box (B)" disabled={!canDraw}><SquareDashed size={16} /></button>
      <button class="tool" class:on={tool === 'poly'} onclick={() => (tool = 'poly')} title="Draw an outline: click points, double-click or Enter to finish (P)" disabled={!canDraw}><Pentagon size={16} /></button>
      <button class="tool" class:on={tool === 'pan'} onclick={() => (tool = 'pan')} title="Pan (H, or drag the background)"><Hand size={16} /></button>
      <span class="sep"></span>
      <button class="tool" onclick={() => canvas?.zoomBy(0.8)} title="Zoom out (−)"><ZoomOut size={16} /></button>
      <button class="tool" onclick={() => canvas?.fit()} title="Fit (0)"><Maximize size={16} /></button>
      <button class="tool" onclick={() => canvas?.zoomBy(1.25)} title="Zoom in (+)"><ZoomIn size={16} /></button>
      <span class="sep"></span>
      <button class="tool" disabled={!session.canUndo} onclick={() => session.undo()} title="Undo (Ctrl+Z)"><Undo2 size={16} /></button>
      <button class="tool" disabled={!session.canRedo} onclick={() => session.redo()} title="Redo (Ctrl+Shift+Z)"><Redo2 size={16} /></button>
    </div>
    <button class="btn sm icon ghost dark" onclick={close} title="Close (Esc)" aria-label="Close"><X size={18} /></button>
  </header>

  <div class="body">
    <div class="stagecol">
      {#if error}
        <div class="notice">{error}</div>
      {:else if item}
        {#if cold && !allowCold && (fullSrc === null || isVideo)}
          <div class="notice">
            <Snowflake size={16} />
            <span>This file is in {item.entry.storage_class.toLowerCase()} storage: opening it full size is charged.</span>
            <button class="btn sm" onclick={() => (allowCold = true)}>Open anyway</button>
          </div>
        {/if}
        {#if isVideo && !videoAddon}
          <div class="notice">
            <Film size={16} />
            <span>Labels are shown on a blank frame. Turn on video playback in Settings › Dataset review to see the video.</span>
            <button class="btn sm" onclick={() => (app.view = 'settings')}>Settings</button>
          </div>
        {/if}
        {#if item.missing}
          <div class="notice"><TriangleAlert size={16} /><span>This image isn't in the image source. Its labels are drawn on a blank picture{nominal ? ' (its size isn’t known: 4:3)' : ''}.</span></div>
        {:else if nominal}
          <div class="notice"><TriangleAlert size={16} /><span>{[fullError, `${sizeError || 'The picture’s size isn’t known'}: its labels are drawn on a 4:3 blank.`].filter(Boolean).join(' ')}</span></div>
        {:else if fullError}
          <div class="notice"><TriangleAlert size={16} /><span>{fullError}</span></div>
        {/if}
        {#key item.index}
          <LabelCanvas
            bind:this={canvas}
            item={drawn}
            {sets}
            {shown}
            minScore={session.minScore}
            src={fullSrc}
            fallback={preview}
            natural={canvasNatural}
            {waiting}
            {video}
            tool={canDraw || tool === 'select' || tool === 'pan' ? tool : 'select'}
            {target}
            {category}
            {selected}
            {labels}
            onselect={(k) => (selected = k)}
            oncommit={commit}
            onnatural={gotNatural}
            onfail={fullFailed}
            onframe={(f) => (currentFrame = f)}
          />
        {/key}
        {#if frames.length}
          <div class="frames">
            <Film size={14} />
            {#each frames as f (f.index)}
              <button class="frame" class:on={drawn?.index === f.index} onclick={() => (video ? (canvas?.seekFrame(f.frame), (currentFrame = f.frame)) : (session.viewer = { index: f.index, rows }))} title="Frame {f.frame}: {f.sets.reduce((a, s) => a + s.total, 0)} labels">{f.frame}</button>
            {/each}
          </div>
        {/if}
      {:else}
        <div class="notice">Loading…</div>
      {/if}
    </div>

    <aside class="panel">
      <section>
        <div class="status">
          <button class="btn sm" class:primary={imgState.status === 'reviewed'} onclick={() => status('reviewed')} title="Reviewed (R: and go to the next, Shift+R: stay)"><Check size={14} />Reviewed</button>
          <button class="btn sm" class:warn={imgState.status === 'flagged'} onclick={() => status('flagged')} title="Flag for later (F)"><Flag size={14} />Flag</button>
          <button class="btn sm" class:bad={imgState.status === 'excluded'} onclick={() => status('excluded')} title="Leave out of versions (X)"><Ban size={14} />Exclude</button>
        </div>
        <div class="tags">
          {#each imgState.tags as t (t)}
            <button class="pill" onclick={() => session.setState([(drawn || item).key], { removeTags: [t] })} title="Remove this tag">{t} ×</button>
          {/each}
          <input class="input tag-input" placeholder="Add a tag" bind:value={newTag} onkeydown={(e) => e.key === 'Enter' && addTag()} />
        </div>
        <textarea class="input note" rows="2" placeholder="Note" bind:value={note} onblur={saveNote}></textarea>
      </section>

      <section>
        <h3>Draw</h3>
        <div class="row">
          <label class="label" for="vt">Into</label>
          <select id="vt" class="input" value={target ?? ''} onchange={(e) => (target = e.currentTarget.value === '' ? null : Number(e.currentTarget.value))}>
            {#each sets as s, i (i)}<option value={i}>{s.name}{s.role === 'predictions' ? ' (predictions)' : ''}</option>{/each}
          </select>
        </div>
        <div class="classes">
          {#each classes as c, k (c.index)}
            <button class="class" class:on={category === c.index} onclick={() => setClass(c.index)} title={k < 9 ? `Key ${k + 1}` : ''}>
              <span class="dot" style:background={classColor(c.index)}></span><span class="truncate">{c.name}</span>{#if k < 9}<kbd>{k + 1}</kbd>{/if}
            </button>
          {/each}
          <button class="class add" onclick={newClass}>+ New class</button>
        </div>
      </section>

      <section>
        <h3>Labels</h3>
        {#each drawn?.sets || [] as sa (sa.set)}
          {@const info = sets[sa.set]}
          {@const on = !shown || shown.includes(sa.set)}
          <div class="sethead">
            <button class="btn sm icon ghost" onclick={() => toggleSet(sa.set)} title={on ? 'Hide' : 'Show'}>{#if on}<Eye size={14} />{:else}<EyeOff size={14} />{/if}</button>
            <span class="line" class:pred={info?.role === 'predictions'}></span>
            <strong class="truncate">{info?.name}</strong>
            <span class="muted">{sa.listed ? n(sa.total) : 'not listed'}</span>
          </div>
          {#if on}
            <ul class="anns">
              {#each sa.anns as a (a.id)}
                {@const key = `${sa.set}:${a.id}`}
                <li class:on={selected === key}>
                  <button class="ann" onclick={() => (selected = selected === key ? null : key)}>
                    <span class="dot" style:background={classColor(a.category)}></span>
                    <span class="truncate">{session.categoryName(a.category)}</span>
                    {#if a.score != null}<span class="muted">{Math.round(a.score * 100)}%</span>{/if}
                    {#if a.mask}<span class="pill" title="A mask (RLE): drawn by its box; draw an outline to replace it">mask</span>{/if}
                    {#if a.edited}<span class="pill accent" title="Changed in this review">edited</span>{/if}
                  </button>
                  {#if selected === key}
                    <div class="annacts">
                      <select class="input" value={a.category} onchange={(e) => setClass(Number(e.currentTarget.value))}>
                        {#each classes as c (c.index)}<option value={c.index}>{c.name}</option>{/each}
                      </select>
                      {#if info?.role === 'predictions'}<button class="btn sm" onclick={() => accept({ set: sa.set, id: a.id })} title="Copy into {sets[target]?.name || 'the ground truth'} (A)"><CheckCheck size={14} />Accept</button>{/if}
                      <button class="btn sm icon danger" onclick={deleteSelected} title="Delete (Del)"><Trash size={14} /></button>
                    </div>
                  {/if}
                </li>
              {/each}
              {#if sa.total > sa.anns.length}<li class="muted more">{n(sa.total - sa.anns.length)} more below the score</li>{/if}
            </ul>
          {/if}
        {/each}
      </section>

      {#if problems.length}
        <section>
          <h3>Problems</h3>
          <ul class="problems">
            {#each problems as p, k (k)}
              <li>
                <button onclick={() => p.ann != null && p.set != null && (selected = `${p.set}:${p.ann}`)}><TriangleAlert size={13} /><span>{p.text}</span></button>
              </li>
            {/each}
          </ul>
        </section>
      {/if}

      {#if detail?.candidates?.length}
        <section>
          <h3>Matches several files</h3>
          <ul class="cands mono">{#each detail.candidates as c (c)}<li class="truncate" title={c}>{c}</li>{/each}</ul>
          <p class="hint">Make the file name in the label file more specific (more folders), or set “Remove from the start of paths” in Sources.</p>
        </section>
      {/if}

      {#if item}
        <section class="details">
          <h3>Details</h3>
          <dl>
            <dt>Shown size</dt><dd>{fmtSize(...(uprightSize(item, realNatural) || []))}</dd>
            {#if item.width}<dt>Label file says</dt><dd>{fmtSize(item.width, item.height)}</dd>{/if}
            {#if item.probe}<dt>Stored pixels</dt><dd>{fmtSize(item.probe.width, item.probe.height)}{item.probe.orientation > 1 ? ` · turned (EXIF ${item.probe.orientation})` : ''}</dd>{/if}
            {#if item.entry}<dt>File</dt><dd>{bytes(item.entry.size)}{item.entry.storage_class ? ` · ${item.entry.storage_class.toLowerCase()}` : ''}</dd>{/if}
            {#if item.group}<dt>Group</dt><dd>{item.group}</dd>{/if}
            {#if item.site}<dt>Site</dt><dd>{item.site}</dd>{/if}
            {#if item.location}<dt>Location</dt><dd>{item.location[0].toFixed(5)}, {item.location[1].toFixed(5)}</dd>{/if}
            {#if item.fps}<dt>Frame rate</dt><dd>{item.fps} fps</dd>{/if}
            <dt>State</dt><dd><span class="pill {STATUS[imgState.status].tone}">{STATUS[imgState.status].label}</span></dd>
          </dl>
          <div class="row">
            {#if item.bucket && item.entry}<button class="btn sm ghost" onclick={() => navigator.clipboard?.writeText(`gs://${item.bucket}/${item.entry.path}`)}><Copy size={14} />Copy gs:// path</button>{/if}
            {#if detail.records.some(Boolean)}<button class="btn sm ghost" onclick={() => (showRecord = !showRecord)}>{showRecord ? 'Hide' : 'Show'} label record</button>{/if}
          </div>
          {#if showRecord}
            {#each detail.records as r, i (i)}
              {#if r}<pre class="record mono"><strong>{sets[i]?.name}</strong>
{JSON.stringify(JSON.parse(r), null, 2)}</pre>{/if}
            {/each}
          {/if}
        </section>
      {/if}
    </aside>
  </div>
</div>

<style>
  .viewer {
    position: fixed;
    inset: 0;
    z-index: 60;
    display: flex;
    flex-direction: column;
    background: #0b0f14;
    color: #e8eef5;
  }
  header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 12px;
    background: #0e141c;
    border-bottom: 1px solid #1c2633;
  }
  .nav {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .count {
    font-size: 12px;
    color: #8a97a8;
    margin-left: 4px;
    white-space: nowrap;
  }
  .dark {
    color: #c9d6e8;
  }
  .dark:hover:not(:disabled) {
    background: #1b2430 !important;
    color: #fff !important;
  }
  .title {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .path {
    color: #8a97a8;
    font-size: 11.5px;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 3px;
    border-radius: 9px;
    background: #151c25;
  }
  .tool {
    width: 32px;
    height: 30px;
    display: grid;
    place-items: center;
    border: none;
    border-radius: 7px;
    background: none;
    color: #c9d6e8;
    cursor: pointer;
  }
  .tool:hover:not(:disabled) {
    background: #1f2a38;
  }
  .tool.on {
    background: #4d9cff;
    color: #06121f;
  }
  .tool:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }
  .sep {
    width: 1px;
    height: 20px;
    background: #2a3646;
    margin: 0 3px;
  }
  .body {
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .stagecol {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .notice {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 14px;
    background: #1c1810;
    color: #f0c674;
    font-size: 13px;
  }
  .frames {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 6px 10px;
    overflow-x: auto;
    background: #0e141c;
    border-top: 1px solid #1c2633;
    color: #8a97a8;
  }
  .frame {
    min-width: 34px;
    height: 24px;
    border: 1px solid #2a3646;
    border-radius: 5px;
    background: #151c25;
    color: #c9d6e8;
    font-size: 11.5px;
    cursor: pointer;
  }
  .frame.on {
    background: #4d9cff;
    color: #06121f;
    border-color: #4d9cff;
  }
  .panel {
    width: 330px;
    flex-shrink: 0;
    overflow-y: auto;
    background: var(--surface);
    color: var(--text);
    border-left: 1px solid var(--border);
  }
  section {
    padding: 12px 14px;
    border-bottom: 1px solid var(--border);
  }
  h3 {
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.05em;
    color: var(--muted);
    margin-bottom: 8px;
  }
  .status {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .btn.warn {
    background: var(--warning-soft);
    color: var(--warning);
    border-color: transparent;
  }
  .btn.bad {
    background: var(--danger-soft);
    color: var(--danger);
    border-color: transparent;
  }
  .tags {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    margin: 10px 0 8px;
  }
  .tags .pill {
    border: none;
    cursor: pointer;
  }
  .tag-input {
    flex: 1;
    min-width: 100px;
    min-height: 26px;
    padding: 2px 8px;
    font-size: 12.5px;
  }
  .note {
    font-family: var(--font);
    font-size: 13px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .row select {
    flex: 1;
    min-height: 30px;
    padding: 3px 8px;
  }
  .classes {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: 8px;
    max-height: 220px;
    overflow-y: auto;
  }
  .class {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 4px 8px;
    border: none;
    border-radius: 6px;
    background: none;
    text-align: left;
    font-size: 13px;
    cursor: pointer;
  }
  .class:hover {
    background: var(--surface-2);
  }
  .class.on {
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 600;
  }
  .class .truncate {
    flex: 1;
  }
  .class.add {
    color: var(--accent);
  }
  kbd {
    font-family: var(--mono);
    font-size: 10.5px;
    color: var(--muted);
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 3px;
    flex-shrink: 0;
  }
  .sethead {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 6px 0 2px;
    font-size: 13px;
  }
  .sethead strong {
    flex: 1;
  }
  .line {
    width: 16px;
    border-top: 2px solid var(--text-2);
  }
  .line.pred {
    border-top-style: dashed;
  }
  .muted {
    color: var(--muted);
    font-size: 12px;
  }
  .anns,
  .problems,
  .cands {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .anns li.on {
    background: var(--surface-2);
    border-radius: 6px;
  }
  .ann {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    padding: 4px 8px;
    border: none;
    background: none;
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }
  .ann .truncate {
    flex: 1;
  }
  .annacts {
    display: flex;
    gap: 6px;
    padding: 2px 8px 8px;
  }
  .annacts select {
    flex: 1;
    min-height: 28px;
    padding: 2px 6px;
    font-size: 12.5px;
  }
  .more {
    padding: 4px 8px;
  }
  .problems button {
    display: flex;
    gap: 6px;
    align-items: flex-start;
    width: 100%;
    padding: 4px 0;
    border: none;
    background: none;
    color: var(--warning);
    font-size: 12.5px;
    text-align: left;
    cursor: pointer;
  }
  .problems button span {
    color: var(--text-2);
  }
  .cands li {
    font-size: 11.5px;
    padding: 2px 0;
  }
  dl {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 10px;
    margin: 0 0 8px;
    font-size: 12.5px;
  }
  dt {
    color: var(--muted);
  }
  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }
  .record {
    max-height: 240px;
    overflow: auto;
    background: var(--surface-2);
    padding: 8px;
    border-radius: 6px;
    font-size: 11.5px;
    white-space: pre-wrap;
  }
  .hint {
    margin: 6px 0 0;
  }
</style>
