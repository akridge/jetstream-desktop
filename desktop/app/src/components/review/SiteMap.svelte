<script>
  // The Map tab: sites from the site table (sized by images, filled by how much is reviewed)
  // and images that carry their own location. Clicking a site shows its details and a link to
  // browse its images; clicking an image point opens it. Uses Leaflet with online map tiles,
  // loaded only when this tab is opened.
  import { onMount, untrack } from 'svelte';
  import MapPin from '@lucide/svelte/icons/map-pin';
  import Link from '@lucide/svelte/icons/link';
  import { session } from '../../lib/review.svelte.js';
  import { review } from '../../lib/platform.js';
  import { app } from '../../lib/state.svelte.js';
  import { MAP_TILES as TILES, n, plural } from '../../lib/review.js';

  let { ongo, onsources } = $props();


  let el = $state();
  let data = $state(null);
  let error = $state('');
  let tiles = $state(app.prefs.review_map_tiles && TILES[app.prefs.review_map_tiles] ? app.prefs.review_map_tiles : 'osm');
  let showPoints = $state(true);
  let linkMode = $state(session.opened?.site_link?.mode || 'auto');
  let folderIndex = $state(session.opened?.site_link?.index ?? 0);
  let linking = $state(false);

  let L = null;
  let drawnOnce = false;
  let map = null;
  let base = null;
  let sitesLayer = null;
  let pointsLayer = null;

  let hasSiteTable = $derived(!!session.opened?.spec?.sites);

  async function load() {
    if (!session.id) return;
    try {
      data = await review('map', { id: session.id });
      error = '';
      draw();
    } catch (err) {
      error = String(err?.message || err);
    }
  }

  onMount(() => {
    let cancelled = false;
    (async () => {
      try {
        const mod = await import('leaflet');
        await import('leaflet/dist/leaflet.css');
        if (cancelled || !el) return;
        L = mod.default || mod;
        map = L.map(el, { preferCanvas: true, worldCopyJump: true, zoomControl: true, attributionControl: true });
        map.setView([20, 0], 2);
        setTiles();
        draw(true);
      } catch (err) {
        error = `The map couldn't load: ${err?.message || err}`;
      }
    })();
    return () => {
      cancelled = true;
      map?.remove();
      map = null;
    };
  });

  $effect(() => {
    session.id;
    session.version;
    untrack(load);
  });

  function setTiles() {
    if (!map) return;
    base?.remove();
    const t = TILES[tiles];
    base = L.tileLayer(t.url, { attribution: t.attribution, maxZoom: t.maxZoom, crossOrigin: true }).addTo(map);
  }

  function chooseTiles(key) {
    tiles = key;
    app.savePrefs({ review_map_tiles: key });
    setTiles();
  }

  function popup(site) {
    const box = document.createElement('div');
    box.className = 'rv-pop';
    const title = document.createElement('strong');
    title.textContent = site.name || site.key;
    box.append(title);
    if (site.name && site.key && site.name !== site.key) {
      const key = document.createElement('div');
      key.className = 'rv-muted';
      key.textContent = site.key;
      box.append(key);
    }
    const facts = document.createElement('div');
    facts.textContent = `${plural(site.images, 'image')} · ${n(site.reviewed)} reviewed · ${plural(site.labels, 'label')}`;
    box.append(facts);
    const where = document.createElement('div');
    where.className = 'rv-muted';
    where.textContent = `${site.lat.toFixed(5)}, ${site.lon.toFixed(5)}`;
    box.append(where);
    if (site.top.length) {
      const top = document.createElement('div');
      top.textContent = site.top.map(([c, k]) => `${c} ${n(k)}`).join(' · ');
      box.append(top);
    }
    if (site.props.length) {
      const dl = document.createElement('dl');
      for (const [k, v] of site.props.slice(0, 10)) {
        const dt = document.createElement('dt');
        dt.textContent = k;
        const dd = document.createElement('dd');
        dd.textContent = v;
        dl.append(dt, dd);
      }
      box.append(dl);
    }
    if (site.images) {
      const btn = document.createElement('button');
      btn.className = 'btn sm primary';
      btn.textContent = 'Browse these images';
      btn.onclick = () => {
        session.query = { ...session.query, site: site.index, group: null };
        ongo?.('browse');
      };
      box.append(btn);
    }
    return box;
  }

  function draw(fit = false) {
    if (!map || !data) return;
    sitesLayer?.remove();
    pointsLayer?.remove();
    const bounds = [];
    pointsLayer = L.layerGroup();
    for (const [lat, lon, row] of data.points) {
      const m = L.circleMarker([lat, lon], { radius: 3.5, weight: 1, color: '#0b3d6b', fillColor: '#ffb020', fillOpacity: 0.9 });
      m.on('click', () => session.view(row, null));
      m.bindTooltip('Open this image', { direction: 'top' });
      m.addTo(pointsLayer);
      bounds.push([lat, lon]);
    }
    if (showPoints) pointsLayer.addTo(map);
    sitesLayer = L.layerGroup();
    const most = Math.max(1, ...data.sites.map((s) => s.images));
    for (const s of data.sites) {
      const share = s.images ? s.reviewed / s.images : 0;
      const m = L.circleMarker([s.lat, s.lon], {
        radius: s.images ? 6 + 14 * Math.sqrt(s.images / most) : 4,
        weight: 2,
        color: s.images ? '#1f6fd1' : '#8a97a8',
        fillColor: share >= 1 ? '#22a06b' : '#4d9cff',
        fillOpacity: s.images ? 0.25 + 0.6 * share : 0.15,
      });
      m.bindPopup(() => popup(s), { maxWidth: 320 });
      m.bindTooltip(`${s.name || s.key}: ${plural(s.images, 'image')}`, { direction: 'top' });
      m.addTo(sitesLayer);
      bounds.push([s.lat, s.lon]);
    }
    sitesLayer.addTo(map);
    if ((fit || !drawnOnce) && bounds.length) {
      map.fitBounds(bounds, { padding: [30, 30], maxZoom: 14 });
      drawnOnce = true;
    }
  }

  function togglePoints() {
    showPoints = !showPoints;
    if (!map || !pointsLayer) return;
    if (showPoints) pointsLayer.addTo(map);
    else pointsLayer.remove();
  }

  async function relink() {
    linking = true;
    const link = linkMode === 'folder' ? { mode: 'folder', index: Number(folderIndex) || 0 } : { mode: linkMode };
    try {
      const [chosen, linked] = await review('link_sites', { id: session.id, link });
      if (session.opened) session.opened = { ...session.opened, site_link: chosen };
      app.toast(`${plural(linked, 'image')} linked to sites.`, linked ? 'success' : 'warning');
      session.version++;
      await session.reloadOverview();
    } catch (err) {
      app.toast(String(err?.message || err), 'error');
    } finally {
      linking = false;
    }
  }
</script>

<div class="bar">
  <select class="input" value={tiles} onchange={(e) => chooseTiles(e.currentTarget.value)} aria-label="Map">
    {#each Object.entries(TILES) as [key, t] (key)}<option value={key}>{t.name}</option>{/each}
  </select>
  {#if data?.points.length}
    <label class="check"><input type="checkbox" checked={showPoints} onchange={togglePoints} /> Images with a location ({n(data.points_total)}{data.points_total > data.points.length ? `, ${n(data.points.length)} shown` : ''})</label>
  {/if}
  <span class="grow"></span>
  {#if hasSiteTable}
    <span class="muted"><Link size={13} /> Images to sites by</span>
    <select class="input" bind:value={linkMode} aria-label="Match images to sites by">
      <option value="auto">Whatever matches most</option>
      <option value="group">Catalog group</option>
      <option value="folder">A folder in the path</option>
      <option value="name">Part of the file name</option>
      <option value="field">A site field in the labels</option>
    </select>
    {#if linkMode === 'folder'}<input class="input narrow" type="number" min="0" bind:value={folderIndex} aria-label="Folder (0 is the first)" />{/if}
    <button class="btn sm" disabled={linking} onclick={relink}>{linking ? 'Linking…' : 'Link'}</button>
  {/if}
</div>

{#if error}<p class="err">{error}</p>{/if}

<div class="mapwrap card">
  <div class="map" bind:this={el}></div>
  {#if data && !data.sites.length && !data.points.length}
    <div class="empty">
      <MapPin size={26} />
      <strong>Nothing to place on the map yet</strong>
      <p>Add a site table (CSV or JSON with latitude and longitude) in Sources, or use images whose catalog or labels carry a location.</p>
      <button class="btn primary" onclick={onsources}>Sources…</button>
    </div>
  {/if}
</div>

{#if data}
  <p class="hint foot">{[data.sites.length ? plural(data.sites.length, 'site') : '', data.unplaced ? `${plural(data.unplaced, 'image')} without a location or site` : '', 'Map tiles load from the internet.'].filter(Boolean).join(' · ')}</p>
{/if}

<style>
  .bar {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    margin-bottom: 10px;
    font-size: 13px;
  }
  .bar select {
    width: auto;
    min-height: 30px;
    padding: 3px 8px;
    font-size: 13px;
  }
  .narrow {
    width: 70px;
    min-height: 30px;
    padding: 3px 8px;
  }
  .grow {
    flex: 1;
  }
  .muted {
    color: var(--muted);
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .mapwrap {
    position: relative;
    overflow: hidden;
    padding: 0;
  }
  .map {
    height: calc(100vh - 290px);
    min-height: 380px;
    background: var(--surface-2);
  }
  .empty {
    position: absolute;
    inset: 0;
    z-index: 500;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    text-align: center;
    padding: 24px;
    background: color-mix(in srgb, var(--surface) 88%, transparent);
    color: var(--muted);
  }
  .empty strong {
    color: var(--text);
  }
  .empty p {
    max-width: 420px;
    margin: 0 0 6px;
    font-size: 13px;
  }
  .foot {
    margin-top: 8px;
  }
  .err {
    color: var(--danger);
  }
  :global(.rv-pop) {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font: 13px var(--font);
    min-width: 200px;
  }
  :global(.rv-pop .rv-muted) {
    color: #6b7785;
    font-size: 12px;
  }
  :global(.rv-pop dl) {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 2px 8px;
    margin: 4px 0;
    font-size: 12px;
  }
  :global(.rv-pop dt) {
    color: #6b7785;
  }
  :global(.rv-pop dd) {
    margin: 0;
    overflow-wrap: anywhere;
  }
  :global(.rv-pop .btn) {
    margin-top: 6px;
    align-self: flex-start;
  }
</style>
