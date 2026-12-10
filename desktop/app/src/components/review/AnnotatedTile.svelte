<script>
  // One image in the Browse grid: its thumbnail with labels on top, its review state and badges.
  import FileVideo from '@lucide/svelte/icons/file-video-camera';
  import ImageOff from '@lucide/svelte/icons/image-off';
  import Snowflake from '@lucide/svelte/icons/snowflake';
  import Flag from '@lucide/svelte/icons/flag';
  import Check from '@lucide/svelte/icons/check';
  import Ban from '@lucide/svelte/icons/ban';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import BoxOverlay from './BoxOverlay.svelte';
  import { thumbLoader, isPreviewable } from '../../lib/thumbs.svelte.js';
  import { uprightSize } from '../../lib/review.js';

  let { item, sets, shown = null, minScore = 0, selected = false, showLabels = true, onopen, onselect } = $props();

  let el = $state();
  let entry = $derived(item.entry);
  let previewable = $derived(!!entry && item.kind === 'still' && isPreviewable(entry));
  let result = $derived(previewable ? thumbLoader.results[thumbLoader.key(item.bucket, entry)] : null);
  /** Without a picture (not in the bucket, a video frame, no preview), labels are drawn on a blank of the image's size. */
  let size = $derived(uprightSize(item));
  let noPicture = $derived(item.missing || item.kind !== 'still' || (!!result && !result.data_url && !result.loading && result.skip !== 'cold'));
  let blank = $derived(showLabels && !!size && noPicture && (item.sets || []).some((s) => s.anns.length));
  let counts = $derived((item.sets || []).filter((s) => !shown || shown.includes(s.set)).map((s) => ({ set: s.set, total: s.total, pred: sets[s.set]?.role === 'predictions', listed: s.listed })));

  $effect(() => {
    if (!previewable || !el) return;
    const node = el;
    const observer = new IntersectionObserver(
      ([seen]) => {
        if (seen.isIntersecting) thumbLoader.request(item.bucket, entry);
        else if (thumbLoader.results[thumbLoader.key(item.bucket, entry)]?.loading) thumbLoader.cancel(item.bucket, entry);
      },
      { rootMargin: '400px' },
    );
    observer.observe(node);
    return () => observer.disconnect();
  });

  function click(e) {
    if (e.ctrlKey || e.metaKey || e.shiftKey) {
      e.preventDefault();
      onselect?.(e);
    } else onopen?.();
  }
</script>

<div class="tile" class:selected class:excluded={item.state.status === 'excluded'} role="gridcell" aria-selected={selected}>
  <button class="pic" bind:this={el} onclick={click} title={item.key}>
    {#if blank}
      <svg class="blank" viewBox="0 0 {size[0]} {size[1]}" preserveAspectRatio="xMidYMid meet" aria-hidden="true"><rect width={size[0]} height={size[1]} /></svg>
      <BoxOverlay {item} {sets} {shown} {minScore} />
      <span class="caption">
        {#if item.missing}<ImageOff size={12} />Not in the bucket{:else if item.kind !== 'still'}<FileVideo size={12} />{item.kind === 'frame' ? `Frame ${item.frame}` : 'Video'}{:else}<ImageOff size={12} />No preview{/if}
      </span>
    {:else if item.missing}
      <span class="icon"><ImageOff size={30} strokeWidth={1.5} /><small>Not in the bucket</small></span>
    {:else if item.kind !== 'still'}
      <span class="icon"><FileVideo size={30} strokeWidth={1.5} /><small>{item.kind === 'frame' ? `Frame ${item.frame}` : `${item.frames} labelled ${item.frames === 1 ? 'frame' : 'frames'}`}</small></span>
    {:else if result?.data_url}
      <img src={result.data_url} alt="" draggable="false" />
      {#if showLabels}<BoxOverlay {item} {sets} {shown} {minScore} />{/if}
    {:else if result?.loading}
      <span class="shimmer"></span>
    {:else if result?.skip === 'cold'}
      <span class="icon" title="Previews of Nearline, Coldline and Archive images are charged; open the image to see it"><Snowflake size={22} /><small>Cold storage</small></span>
    {:else if result}
      <span class="icon" title={result.message || ''}><ImageOff size={26} strokeWidth={1.5} /><small>No preview</small></span>
    {:else}
      <span class="shimmer"></span>
    {/if}
    <span class="state">
      {#if item.state.status === 'reviewed'}<span class="badge ok" title="Reviewed"><Check size={12} /></span>
      {:else if item.state.status === 'flagged'}<span class="badge warn" title="Flagged"><Flag size={12} /></span>
      {:else if item.state.status === 'excluded'}<span class="badge bad" title="Excluded from versions"><Ban size={12} /></span>{/if}
      {#if item.issues.length}<span class="badge warn" title={item.issues.join(', ').replaceAll('_', ' ')}><TriangleAlert size={12} />{item.issues.length}</span>{/if}
    </span>
  </button>
  <button class="check" class:on={selected} aria-label={selected ? 'Deselect' : 'Select'} onclick={(e) => onselect?.(e)}>{#if selected}<Check size={12} />{/if}</button>
  <div class="meta">
    <span class="name truncate" title={item.key}>{item.name}</span>
    <span class="counts">
      {#each counts as c (c.set)}
        <span class="count" class:pred={c.pred} class:none={!c.listed} title="{sets[c.set]?.name}: {c.listed ? `${c.total} labels` : 'not in this label set'}">{c.listed || c.pred ? c.total : '–'}</span>
      {/each}
      {#if item.eval}
        <span class="count eval" title="Model: {item.eval[0]} found, {item.eval[1]} false, {item.eval[2]} missed">{item.eval[1] + item.eval[2] ? `${item.eval[1]}/${item.eval[2]}` : '✓'}</span>
      {/if}
    </span>
  </div>
</div>

<style>
  .tile {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 5px;
    min-width: 0;
  }
  .pic {
    position: relative;
    aspect-ratio: 4 / 3;
    width: 100%;
    padding: 0;
    border: 2px solid transparent;
    border-radius: 9px;
    background: var(--surface-2);
    display: grid;
    place-items: center;
    overflow: hidden;
    cursor: zoom-in;
  }
  .selected .pic {
    border-color: var(--accent);
  }
  .excluded .pic img {
    opacity: 0.45;
  }
  .blank {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .blank rect {
    fill: var(--surface);
    stroke: var(--border-strong);
    stroke-width: 0.5%;
    stroke-dasharray: 2% 1.5%;
  }
  .caption {
    position: absolute;
    left: 6px;
    bottom: 5px;
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 1px 6px;
    border-radius: 5px;
    font-size: 10.5px;
    background: color-mix(in srgb, var(--surface) 85%, transparent);
    color: var(--muted);
  }
  .pic img {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .icon {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    color: var(--muted);
  }
  .icon small {
    font-size: 11.5px;
  }
  .shimmer {
    position: absolute;
    inset: 0;
    background: linear-gradient(90deg, var(--surface-2), var(--surface-hover), var(--surface-2));
    background-size: 200% 100%;
    animation: shimmer 1.2s infinite linear;
  }
  @keyframes shimmer {
    to {
      background-position: -200% 0;
    }
  }
  .state {
    position: absolute;
    top: 5px;
    right: 5px;
    display: flex;
    gap: 3px;
  }
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    height: 19px;
    padding: 0 5px;
    border-radius: 999px;
    font-size: 11px;
    font-weight: 700;
    color: #fff;
    background: rgba(0, 0, 0, 0.55);
  }
  .badge.ok {
    background: var(--success);
  }
  .badge.warn {
    background: var(--warning);
  }
  .badge.bad {
    background: var(--danger);
  }
  .check {
    position: absolute;
    top: 6px;
    left: 6px;
    width: 20px;
    height: 20px;
    padding: 0;
    display: grid;
    place-items: center;
    border-radius: 5px;
    border: 1.5px solid rgba(255, 255, 255, 0.9);
    background: rgba(0, 0, 0, 0.35);
    color: #fff;
    opacity: 0;
    cursor: pointer;
  }
  .tile:hover .check,
  .check.on {
    opacity: 1;
  }
  .check.on {
    background: var(--accent);
    border-color: var(--accent);
  }
  .meta {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    font-size: 12px;
  }
  .name {
    flex: 1;
    min-width: 0;
    color: var(--text-2);
  }
  .counts {
    display: flex;
    gap: 3px;
    flex-shrink: 0;
  }
  .count {
    min-width: 18px;
    padding: 0 5px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent);
    font-weight: 700;
    font-size: 11px;
    text-align: center;
  }
  .count.pred {
    background: var(--surface-2);
    color: var(--text-2);
    outline: 1px dashed var(--border-strong);
  }
  .count.none {
    opacity: 0.5;
  }
  .count.eval {
    background: var(--warning-soft);
    color: var(--warning);
  }
</style>
