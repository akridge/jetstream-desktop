// The open dataset review: what it is, the browse query, the viewer, and corrections (sent to
// the desktop core, which keeps the edit log). Views read this and call its methods.

import { cancelCloudOp, catalogDiscard, newOpId, review, reviewList, reviewOpen, reviewTracked } from './platform.js';
import { app } from './state.svelte.js';

export function defaultQuery() {
  return { search: '', categories: [], sets: [], min_score: null, group: null, site: null, status: null, tag: null, labels: 'any', issue: null, kind: null, images: null, cell: null, sort: 'path' };
}

const message = (err) => String(err?.message || err);

class ReviewSession {
  /** Saved reviews (most recent first). */
  list = $state([]);
  /** The open review: { info, overview, spec, site_link, replayed, replay_failed } or null. */
  opened = $state(null);
  overview = $state(null);
  tab = $state('overview');
  /** Opening: { opId, name, tick, quiet, stopped } while it runs. */
  opening = $state(null);
  error = $state('');
  /** Sources that failed to open in the background, to change and try again: { spec, id }. */
  failed = $state(null);
  /** Checking the open review's images against storage: { opId } while it runs, then
   * { changes } (added, removed, changed, listed_at) or { error }. */
  storage = $state(null);
  /** Bumped after every change, so lists and pictures reload. */
  version = $state(0);
  canUndo = $state(false);
  canRedo = $state(false);
  edits = $state(0);
  /** The Browse tab's filters and order. */
  query = $state(defaultQuery());
  /** The image viewer: { index, rows } (rows: the browse order, for next and previous) or null. */
  viewer = $state(null);
  /** The sources sheet: { spec?, catalogOp? } or null. */
  sources = $state(null);
  /** Which label sets are drawn (by index); null: all. */
  shownSets = $state(null);
  /** Hide labels below this score (predictions). */
  minScore = $state(0.25);
  /** Latest model evaluation (shown on Evaluate, used for sorting and filtering in Browse). */
  evaluation = $state(null);

  id = $derived(this.opened?.info?.id || null);
  sets = $derived(this.overview?.sets || []);
  categories = $derived(this.overview?.categories || []);

  async refreshList() {
    try {
      this.list = await reviewList();
    } catch {
      this.list = [];
    }
  }

  /**
   * Open new sources (`spec`) or a saved review (`id`). Resolves to { ok, error, stopped }.
   * `quiet`: the caller shows the error (the Sources sheet, which stays open to fix them) and
   * keeps a Catalogs listing it handed over until it's done with it.
   */
  async open({ spec = null, id = null, catalogOp = null, quiet = false, reload = false } = {}) {
    const opId = newOpId();
    const name = spec?.name || this.list.find((r) => r.id === id)?.name || 'review';
    this.opening = { opId, name, tick: null, stopped: false, quiet };
    this.error = '';
    this.failed = null;
    let ok = false;
    try {
      const opened = await reviewOpen(opId, { spec, id, catalogOp, reload }, (tick) => {
        if (this.opening?.opId === opId) this.opening = { ...this.opening, tick };
      });
      this.opened = opened;
      this.overview = opened.overview;
      this.canUndo = opened.can_undo;
      this.canRedo = opened.can_redo;
      this.edits = opened.info.edits;
      this.query = defaultQuery();
      this.viewer = null;
      this.shownSets = null;
      this.evaluation = null;
      this.version++;
      this.tab = 'overview';
      this.#stopCheck();
      this.storage = null;
      app.savePrefs({ review_last: opened.info.id });
      // Opened in the background while elsewhere in the app: say it's ready.
      if (!this.opening?.quiet && app.view !== 'review') app.toast(`The review ${opened.info.name} is open.`, 'success', { action: { label: 'Show', run: () => (app.view = 'review') }, timeout: 10000 });
      // Opened from the files listed last time: check storage for changes, in the background.
      if (opened.listing?.saved && Date.now() / 1000 - opened.listing.listed_at > 300) this.checkStorage();
      if (opened.replay_failed?.length) app.toast(`${opened.replay_failed.length} earlier ${opened.replay_failed.length === 1 ? "correction doesn't" : "corrections don't"} apply to the files any more (they changed). See Versions › History.`, 'warning', { timeout: 10000 });
      this.refreshList();
      ok = true;
      return { ok };
    } catch (err) {
      const mine = this.opening?.opId === opId ? this.opening : null;
      // Stopped on purpose: nothing to explain.
      const stopped = !!mine?.stopped;
      const error = stopped ? '' : message(err) || "The review couldn't be opened.";
      // The caller shows it, unless it was sent to the background meanwhile.
      quiet = mine ? mine.quiet : quiet;
      if (!quiet && error) {
        this.error = error;
        if (spec) this.failed = { spec, id };
        if (app.view !== 'review') app.toast(`Couldn't open the review ${name}: ${error}`, 'error', { action: { label: 'Show', run: () => (app.view = 'review') }, timeout: 15000 });
      }
      this.refreshList();
      return { ok: false, error, stopped };
    } finally {
      if (catalogOp && (ok || !quiet)) catalogDiscard(catalogOp);
      if (this.opening?.opId === opId) this.opening = null;
    }
  }

  stopOpening() {
    if (!this.opening) return;
    this.opening = { ...this.opening, stopped: true };
    cancelCloudOp(this.opening.opId);
  }

  /** Let the opening go on while the Sources sheet is closed: failures are shown here then. */
  toBackground() {
    if (this.opening) this.opening = { ...this.opening, quiet: false };
  }

  /** List the open review's images again and compare (a newer listing is kept for next time). */
  async checkStorage() {
    if (!this.id || this.storage?.opId) return;
    const id = this.id;
    const opId = newOpId();
    this.storage = { opId };
    try {
      const changes = await reviewTracked('check_storage', opId, { id });
      if (this.id === id) this.storage = { changes };
    } catch (err) {
      if (this.id === id) this.storage = /stopped/.test(message(err)) ? null : { error: message(err) };
    }
  }

  #stopCheck() {
    if (this.storage?.opId) cancelCloudOp(this.storage.opId);
  }

  /** Open the review again with the files as storage has them now. */
  update() {
    if (this.id) this.open({ id: this.id, reload: true });
  }

  close() {
    this.#stopCheck();
    this.storage = null;
    if (this.id) review('close', { id: this.id }).catch(() => {});
    this.opened = null;
    this.overview = null;
    this.viewer = null;
    this.evaluation = null;
    app.savePrefs({ review_last: null });
  }

  async remove(id) {
    await review('delete', { id });
    if (this.id === id) this.close();
    await this.refreshList();
  }

  async reloadOverview() {
    if (!this.id) return;
    try {
      this.overview = await review('overview', { id: this.id });
    } catch (err) {
      app.toast(`Couldn't refresh the overview: ${message(err)}`, 'error');
    }
  }

  #after(done, verb) {
    this.canUndo = done.can_undo;
    this.canRedo = done.can_redo;
    this.edits = done.edits;
    this.evaluation = null;
    this.version++;
    if (verb) app.toast(`${verb}: ${done.label}`, 'info', { timeout: 2500 });
    return done;
  }

  /** Apply a correction (see edits.rs for the operations). Resolves to true when it worked. */
  async edit(op, { quiet = true } = {}) {
    if (!this.id) return false;
    try {
      this.#after(await review('edit', { id: this.id, op }), quiet ? null : 'Done');
      return true;
    } catch (err) {
      app.toast(message(err), 'error');
      return false;
    }
  }

  async undo() {
    if (!this.id || !this.canUndo) return;
    try {
      this.#after(await review('undo', { id: this.id }), 'Undid');
    } catch (err) {
      app.toast(message(err), 'error');
    }
  }

  async redo() {
    if (!this.id || !this.canRedo) return;
    try {
      this.#after(await review('redo', { id: this.id }), 'Redid');
    } catch (err) {
      app.toast(message(err), 'error');
    }
  }

  /** Set the review state of images (by key): status, tags, note. */
  setState(keys, { status = null, addTags = [], removeTags = [], note } = {}) {
    const op = { op: 'set_state', images: keys, status, add_tags: addTags, remove_tags: removeTags };
    if (note !== undefined) op.note = note;
    return this.edit(op);
  }

  /** The query sent to the core (with the drawing options). */
  fullQuery(extra = {}) {
    return { ...$state.snapshot(this.query), min_score: this.minScore || null, sets: this.shownSets || [], ...extra };
  }

  /** Open the viewer on a row, stepping through `rows`. */
  view(index, rows = null) {
    this.viewer = { index, rows };
  }

  setInfo(i) {
    return this.sets[i] || null;
  }

  categoryName(i) {
    return this.categories[i]?.name ?? `class ${i}`;
  }
}

export const session = new ReviewSession();
