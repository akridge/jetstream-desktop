<script>
  import FolderSync from '@lucide/svelte/icons/folder-sync';
  import Activity from '@lucide/svelte/icons/activity';
  import Settings from '@lucide/svelte/icons/settings';
  import LayoutGrid from '@lucide/svelte/icons/layout-grid';
  import Cloud from '@lucide/svelte/icons/cloud';
  import FolderSearch from '@lucide/svelte/icons/folder-search';
  import CloudCog from '@lucide/svelte/icons/cloud-cog';
  import ChartColumn from '@lucide/svelte/icons/chart-column';
  import Brush from '@lucide/svelte/icons/brush';
  import LibraryBig from '@lucide/svelte/icons/library-big';
  import ArrowUpCircle from '@lucide/svelte/icons/circle-arrow-up';
  import X from '@lucide/svelte/icons/x';
  import Search from '@lucide/svelte/icons/search';
  import Star from '@lucide/svelte/icons/star';
  import CloudUpload from '@lucide/svelte/icons/cloud-upload';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import FolderOpen from '@lucide/svelte/icons/folder-open';
  import Eraser from '@lucide/svelte/icons/eraser';
  import RefreshCw from '@lucide/svelte/icons/refresh-cw';
  import Unlink from '@lucide/svelte/icons/unlink';
  import ScanSearch from '@lucide/svelte/icons/scan-search';
  import { onMount, tick } from 'svelte';
  import ContextMenu from './ContextMenu.svelte';
  import { app } from '../lib/state.svelte.js';
  import { mappingSummary, mounts } from '../lib/mounts.svelte.js';
  import { openUrl } from '../lib/platform.js';
  import { session } from '../lib/review.svelte.js';

  const groups = [
    {
      title: 'Sync',
      items: [
        { id: 'folders', label: 'Synced folders', icon: FolderSync },
        { id: 'activity', label: 'Activity', icon: Activity },
      ],
    },
    {
      title: 'Cloud',
      items: [
        { id: 'cloud', label: 'Cloud storage', icon: Cloud },
        { id: 'audit', label: 'Cloud cleanup', icon: Brush },
      ],
    },
    {
      title: 'Datasets',
      items: [
        { id: 'catalogs', label: 'Catalogs', icon: LibraryBig },
        { id: 'review', label: 'Dataset review', icon: ScanSearch },
      ],
    },
    {
      title: 'Insights',
      items: [
        { id: 'insights', label: 'Folder insights', icon: FolderSearch },
        { id: 'bucket-insights', label: 'Bucket insights', icon: CloudCog },
        { id: 'analytics', label: 'Analytics', icon: ChartColumn },
      ],
    },
    {
      title: '',
      items: [
        { id: 'more', label: 'More tools', icon: LayoutGrid },
        { id: 'settings', label: 'Settings', icon: Settings },
      ],
    },
  ];

  const mod = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent) ? '⌘' : 'Ctrl';
  let showUpdate = $derived(app.update && app.prefs.update_dismissed !== (app.update.build ? `${app.update.latest}-build${app.update.build}` : app.update.latest));
  let auth = $derived(app.auth);
  let authState = $derived(
    !auth ? 'unknown' : auth.gcloud_account && auth.adc_available ? 'ok' : auth.signed_in ? 'partial' : 'none',
  );

  let menu = $state(null);

  // Recent dataset reviews, under Dataset review.
  onMount(() => session.refreshList());
  let recentReviews = $derived(session.list.slice(0, 3));

  function openReview(r) {
    app.view = 'review';
    if (session.id !== r.id && !session.opening) session.open({ id: r.id });
  }

  async function manageMappings() {
    app.view = 'settings';
    await tick();
    document.getElementById('mapped-in-explorer')?.scrollIntoView({ block: 'start', behavior: 'smooth' });
  }

  async function unmap(m) {
    if (!confirm(`Unmap ${m.name}? It's removed from this computer; nothing changes in the cloud.`)) return;
    const done = await mounts.remove(m.id);
    // Files not uploaded yet: the confirmation sheet lives with the mappings in Settings.
    if (!done && mounts.confirmUnmap) manageMappings();
  }

  function mappingMenu(e, m) {
    e.preventDefault();
    menu = {
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: 'Open in Explorer', icon: FolderOpen, disabled: !m.status?.connected, run: () => mounts.open(m.id) },
        { label: 'Browse in JetStream', icon: Cloud, run: () => app.openCloud(m.bucket, m.prefix) },
        { label: 'Free up space', icon: Eraser, disabled: !m.status?.connected, run: () => mounts.freeUpSpace(m.id) },
        ...(m.status?.connected ? [] : [{ label: 'Reconnect now', icon: RefreshCw, run: () => mounts.reconnect(m.id) }]),
        'separator',
        { label: 'Manage…', icon: Settings, run: manageMappings },
        { label: 'Unmap…', icon: Unlink, danger: true, run: () => unmap(m) },
      ],
    };
  }
</script>

<aside>
  <div class="brand">
    <img src="/icon.png" alt="" />
    <div>
      <div class="name">JetStream</div>
      <div class="tag">NOAA cloud data transfer</div>
    </div>
  </div>

  <button class="palette" onclick={() => (app.paletteOpen = true)} title="Jump to a folder or view, or run an action">
    <Search size={15} />
    <span>Search</span>
    <kbd>{mod} K</kbd>
  </button>

  <nav>
    {#each groups as group, g (g)}
      <div class="group" class:spacer={!group.title}>
        {#if group.title}<div class="group-title">{group.title}</div>{/if}
        {#each group.items as item (item.id)}
          {@const Icon = item.icon}
          <button class="nav-item" class:active={app.view === item.id || (item.id === 'folders' && app.view === 'compare')} onclick={() => (app.view = item.id)}>
            <Icon size={18} />
            <span>{item.label}</span>
            {#if item.id === 'activity' && app.activeCount}
              <span class="badge">{app.activeCount}</span>
            {:else if item.id === 'activity' && app.failedCount}
              <span class="badge danger" title="Failed jobs">{app.failedCount}</span>
            {/if}
          </button>
          {#if item.id === 'review'}
            {#each recentReviews as r (r.id)}
              <button class="nav-item starred review" class:current={session.id === r.id} title="{r.name}: {r.sources}" onclick={() => openReview(r)}>
                <ScanSearch size={13} />
                <span class="truncate">{r.name}</span>
              </button>
            {/each}
          {/if}
          {#if item.id === 'cloud'}
            {#each app.prefs.starred || [] as place (`${place.bucket}/${place.prefix}`)}
              <button class="nav-item starred" title="gs://{place.bucket}/{place.prefix}" onclick={() => app.openCloud(place.bucket, place.prefix)}>
                <Star size={13} fill="currentColor" />
                <span class="truncate">{place.prefix ? place.prefix.replace(/\/$/, '').split('/').pop() : place.bucket}</span>
              </button>
            {/each}
            {#each mounts.mappings as m (m.id)}
              {@const summary = mappingSummary(m)}
              <button
                class="nav-item starred mapping"
                title="{m.name}{m.drive_letter ? ` (${m.drive_letter}:)` : ''}: {summary.text}. Click to open in Explorer; right-click for more."
                onclick={() => (m.status?.connected ? mounts.open(m.id) : manageMappings())}
                oncontextmenu={(e) => mappingMenu(e, m)}
              >
                <HardDrive size={13} />
                <span class="truncate">{m.name}</span>
                {#if m.drive_letter}<span class="letter">{m.drive_letter}:</span>{/if}
                {#if summary.tone !== 'good'}<span class="tone {summary.tone}" aria-label={summary.text}></span>{/if}
              </button>
            {/each}
          {/if}
        {/each}
      </div>
    {/each}
  </nav>

  <div class="footer">
    {#if showUpdate}
      <div class="update">
        <button class="update-open" onclick={() => openUrl(app.update.url).catch((err) => app.toast(`Couldn't open the release page: ${err?.message || err}`, 'error'))} title="Open the release page to download it">
          <ArrowUpCircle size={16} />
          <span>JetStream {app.update.latest}{app.update.build ? ` build ${app.update.build}` : ''} is available</span>
        </button>
        <button class="update-x" aria-label="Hide until the next update" title="Hide until the next update" onclick={() => app.dismissUpdate()}><X size={14} /></button>
      </div>
    {/if}
    {#if mounts.pendingUploads}
      <button class="mapped" onclick={manageMappings} title="Files saved in mapped folders that haven't reached the cloud yet. If JetStream is closed first, they stay on this computer and upload the next time it starts.">
        <CloudUpload size={16} />
        <span>Uploading {mounts.pendingUploads.toLocaleString()} {mounts.pendingUploads === 1 ? 'file' : 'files'} from mapped folders…</span>
      </button>
    {:else if mounts.troubled}
      <button class="mapped problem" onclick={manageMappings} title={mounts.troubled.status.problem}>
        <TriangleAlert size={16} />
        <span class="truncate">{mounts.troubled.name}: {mounts.troubled.status.problem}</span>
      </button>
    {/if}
    <button class="account" onclick={() => (app.view = 'settings')} title="Google Cloud sign-in">
      <span class="dot {authState}"></span>
      <span class="truncate">
        {#if authState === 'ok' || authState === 'partial'}
          {auth.gcloud_account || auth.service_account || 'Signed in'}
        {:else if authState === 'none'}
          Not signed in
        {:else}
          Checking sign-in…
        {/if}
      </span>
    </button>
    <div class="meta">
      <span class="live" class:on={app.live} title={app.live ? 'Live updates connected' : 'Reconnecting…'}></span>
      {app.live ? 'Live' : 'Offline'}{app.desktop ? ` · v${app.desktop.version}${app.desktop.build ? ` · build ${app.desktop.build}` : ''}` : app.version ? ` · v${app.version}` : ''}
    </div>
  </div>
</aside>

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />
{/if}

<style>
  .nav-item.mapping :global(svg) {
    color: inherit;
  }
  .mapping .letter {
    margin-left: auto;
    font-size: 11px;
    opacity: 0.7;
  }
  .mapping .tone {
    flex-shrink: 0;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: currentColor;
    opacity: 0.6;
  }
  .mapping .tone.busy {
    background: var(--accent);
    opacity: 1;
  }
  .mapping .tone.warn,
  .mapping .tone.bad {
    background: var(--danger);
    opacity: 1;
  }
  .nav-item.starred {
    padding-left: 34px;
    font-size: 12.5px;
    opacity: 0.85;
    min-height: 0;
    height: 30px;
  }
  .nav-item.starred :global(svg) {
    color: #f2c14e;
  }
  .nav-item.starred.current {
    opacity: 1;
    font-weight: 600;
  }
  .nav-item.starred.review :global(svg) {
    color: inherit;
  }
  .palette {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 4px 14px;
    padding: 7px 10px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.06);
    color: inherit;
    opacity: 0.85;
    font: inherit;
    font-size: 13px;
    cursor: pointer;
  }
  .palette:hover {
    opacity: 1;
    background: rgba(255, 255, 255, 0.1);
  }
  .palette span {
    flex: 1;
    text-align: left;
  }
  .palette kbd {
    font-family: var(--mono);
    font-size: 10.5px;
    padding: 1px 5px;
    border-radius: 4px;
    border: 1px solid rgba(255, 255, 255, 0.2);
  }
  .update {
    display: flex;
    align-items: center;
    gap: 2px;
    margin-bottom: 8px;
    border-radius: 8px;
    background: color-mix(in srgb, var(--accent) 22%, transparent);
  }
  .update-open {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 4px 8px 10px;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    font-size: 12.5px;
    text-align: left;
    cursor: pointer;
  }
  .update-open:hover span {
    text-decoration: underline;
  }
  .update-x {
    border: none;
    background: none;
    color: inherit;
    opacity: 0.7;
    padding: 6px 8px;
    cursor: pointer;
  }
  .update-x:hover {
    opacity: 1;
  }
  .mapped {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    margin-bottom: 8px;
    padding: 8px 10px;
    border: none;
    border-radius: 8px;
    background: rgba(255, 255, 255, 0.08);
    color: inherit;
    font: inherit;
    font-size: 12.5px;
    text-align: left;
    cursor: pointer;
  }
  .mapped:hover span {
    text-decoration: underline;
  }
  .mapped.problem {
    background: color-mix(in srgb, var(--danger) 25%, transparent);
  }
  .mapped span {
    min-width: 0;
  }
  aside {
    width: 232px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    background: var(--sidebar);
    color: var(--sidebar-text);
    padding: 16px 12px 12px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 8px 20px;
  }
  .brand img {
    width: 38px;
    height: 38px;
    border-radius: 9px;
    background: #fff;
    padding: 2px;
  }
  .name {
    color: #fff;
    font-weight: 700;
    font-size: 16px;
    letter-spacing: -0.01em;
  }
  .tag {
    color: var(--sidebar-muted);
    font-size: 11.5px;
  }
  nav {
    display: flex;
    flex-direction: column;
    gap: 14px;
    flex: 1;
  }
  .group {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .group.spacer {
    margin-top: auto;
    padding-bottom: 8px;
  }
  .group-title {
    padding: 0 12px 4px;
    color: var(--sidebar-muted);
    font-size: 11px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }
  .nav-item {
    display: flex;
    align-items: center;
    gap: 11px;
    height: 38px;
    padding: 0 12px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--sidebar-text);
    font-weight: 550;
    text-align: left;
    cursor: pointer;
  }
  .nav-item:hover {
    background: var(--sidebar-2);
    color: #fff;
  }
  .nav-item.active {
    background: var(--sidebar-2);
    color: #fff;
    box-shadow: inset 3px 0 0 #4d9cff;
  }
  .nav-item span:first-of-type {
    flex: 1;
  }
  .badge {
    min-width: 20px;
    height: 20px;
    padding: 0 6px;
    border-radius: 999px;
    background: #4d9cff;
    color: #06121f;
    font-size: 11.5px;
    font-weight: 700;
    display: grid;
    place-items: center;
  }
  .badge.danger {
    background: #ff6b6f;
  }
  .footer {
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    padding-top: 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .account {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--sidebar-text);
    font-size: 12.5px;
    cursor: pointer;
    text-align: left;
    min-width: 0;
  }
  .account:hover {
    background: var(--sidebar-2);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex-shrink: 0;
    background: var(--sidebar-muted);
  }
  .dot.ok {
    background: #3ccf91;
  }
  .dot.partial,
  .dot.none {
    background: #f0a641;
  }
  .meta {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 10px;
    color: var(--sidebar-muted);
    font-size: 11.5px;
  }
  .live {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--sidebar-muted);
  }
  .live.on {
    background: #3ccf91;
    box-shadow: 0 0 0 3px rgba(60, 207, 145, 0.18);
  }
</style>
