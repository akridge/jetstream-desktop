// Dataset review: the arithmetic behind drawing and editing labels on pictures (no Svelte, so
// it's tested with node --test), plus small formatting helpers.
//
// Pictures are always shown upright (EXIF orientation applied, as browsers and thumbnails do).
// Labels can be in pixels or YOLO's 0–1, and drawn on the upright picture or on the stored
// (unrotated) pixels. `frame()` gives the picture's shown size and the matrix that takes a label
// set's coordinates to it; the overlay draws in label coordinates under that matrix, and edits
// go back through its inverse.

/** SVG matrix [a, b, c, d, e, f]: x' = a x + c y + e, y' = b x + d y + f. */
export const IDENTITY = [1, 0, 0, 1, 0, 0];

/** m1 after m2 (apply m2 first). */
export function compose(m1, m2) {
  const [a1, b1, c1, d1, e1, f1] = m1;
  const [a2, b2, c2, d2, e2, f2] = m2;
  return [a1 * a2 + c1 * b2, b1 * a2 + d1 * b2, a1 * c2 + c1 * d2, b1 * c2 + d1 * d2, a1 * e2 + c1 * f2 + e1, b1 * e2 + d1 * f2 + f1];
}

export function invert(m) {
  const [a, b, c, d, e, f] = m;
  const det = a * d - b * c;
  if (!det) return IDENTITY;
  return [d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det];
}

export function apply(m, x, y) {
  return [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
}

/** The matrix taking stored pixels (W × H) to the upright picture, for EXIF orientation 1–8. */
export function orientMatrix(orientation, W, H) {
  switch (orientation) {
    case 2: return [-1, 0, 0, 1, W, 0];
    case 3: return [-1, 0, 0, -1, W, H];
    case 4: return [1, 0, 0, -1, 0, H];
    case 5: return [0, 1, 1, 0, 0, 0];
    case 6: return [0, 1, -1, 0, H, 0];
    case 7: return [0, -1, -1, 0, H, W];
    case 8: return [0, -1, 1, 0, 0, W];
    default: return IDENTITY;
  }
}

const swaps = (o) => o >= 5 && o <= 8;

/** The upright size of an image: its header (probe), else the label files' size, else what the
 * viewer loaded (`natural`). */
export function uprightSize(item, natural = null) {
  const p = item?.probe;
  if (p && p.width > 0) return swaps(p.orientation) ? [p.height, p.width] : [p.width, p.height];
  if (item?.width > 0 && item?.height > 0) return [item.width, item.height];
  if (natural && natural[0] > 0) return natural;
  return null;
}

/** Whether a set's labels on this image were drawn on the stored pixels (not upright). */
export function drawnRaw(item, set) {
  const space = set?.label_space || 'auto';
  const p = item?.probe;
  if (!p || !p.orientation || p.orientation === 1) return false;
  if (space === 'raw') return true;
  if (space === 'upright') return false;
  // Auto: the label file's size is the stored size of a photo the camera turned.
  return swaps(p.orientation) && p.width !== p.height && item.width === p.width && item.height === p.height;
}

/**
 * How to draw one set's labels on an image: { size: [w, h] shown, matrix } or null when the size
 * isn't known yet (pixel labels need it). `set`: { units, label_space }.
 */
export function frame(item, set, natural = null) {
  const shown = uprightSize(item, natural);
  if (!shown) return null;
  const p = item?.probe;
  const raw = drawnRaw(item, set);
  let m = IDENTITY;
  if (raw) {
    // Label coordinates are in stored pixels: scale 0–1 to them, then turn upright.
    const [W, H] = [p.width, p.height];
    if (set?.units === 'normalized') m = [W, 0, 0, H, 0, 0];
    return { size: shown, matrix: compose(orientMatrix(p.orientation, W, H), m), raw };
  }
  if (set?.units === 'normalized') return { size: shown, matrix: [shown[0], 0, 0, shown[1], 0, 0], raw };
  // Pixel labels on a copy of another size (the label file's size isn't the picture's): fit them.
  const [rw, rh] = [item?.width, item?.height];
  if (rw > 0 && rh > 0 && (Math.abs(rw - shown[0]) > 1 || Math.abs(rh - shown[1]) > 1)) {
    m = [shown[0] / rw, 0, 0, shown[1] / rh, 0, 0];
  }
  return { size: shown, matrix: m, raw };
}

/** A box [x, y, w, h] through a matrix (90° turns and mirrors keep boxes boxes). */
export function mapBox(m, b) {
  const [x0, y0] = apply(m, b[0], b[1]);
  const [x1, y1] = apply(m, b[0] + b[2], b[1] + b[3]);
  return [Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0)];
}

export function mapRing(m, ring) {
  const out = new Array(ring.length);
  for (let i = 0; i + 1 < ring.length; i += 2) {
    const [x, y] = apply(m, ring[i], ring[i + 1]);
    out[i] = x;
    out[i + 1] = y;
  }
  return out;
}

/** The bounds of outline rings as [x, y, w, h]. */
export function ringBounds(rings) {
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const r of rings || []) {
    for (let i = 0; i + 1 < r.length; i += 2) {
      x0 = Math.min(x0, r[i]);
      y0 = Math.min(y0, r[i + 1]);
      x1 = Math.max(x1, r[i]);
      y1 = Math.max(y1, r[i + 1]);
    }
  }
  return x1 >= x0 ? [x0, y0, x1 - x0, y1 - y0] : null;
}

/** Round label coordinates for saving: 3 decimals for pixels, 6 for 0–1. */
export function tidy(values, units) {
  const k = units === 'normalized' ? 1e6 : 1e3;
  return values.map((v) => Math.round(v * k) / k);
}

/** A box in shown pixels back to a set's coordinates, clamped to the picture. */
export function boxToSet(fr, shownBox) {
  const [W, H] = fr.size;
  const x0 = Math.max(0, Math.min(W, shownBox[0]));
  const y0 = Math.max(0, Math.min(H, shownBox[1]));
  const x1 = Math.max(0, Math.min(W, shownBox[0] + shownBox[2]));
  const y1 = Math.max(0, Math.min(H, shownBox[1] + shownBox[3]));
  return mapBox(invert(fr.matrix), [Math.min(x0, x1), Math.min(y0, y1), Math.abs(x1 - x0), Math.abs(y1 - y0)]);
}

export function ringToSet(fr, shownRing) {
  const [W, H] = fr.size;
  const clamped = shownRing.map((v, i) => Math.max(0, Math.min(i % 2 ? H : W, v)));
  return mapRing(invert(fr.matrix), clamped);
}

/** Moving one handle of a box (in shown pixels): n, s, e, w, ne, nw, se, sw, or move. */
export function dragBox(box, handle, dx, dy) {
  let [x, y, w, h] = box;
  if (handle === 'move') return [x + dx, y + dy, w, h];
  if (handle.includes('w')) {
    x += dx;
    w -= dx;
  }
  if (handle.includes('e')) w += dx;
  if (handle.includes('n')) {
    y += dy;
    h -= dy;
  }
  if (handle.includes('s')) h += dy;
  // Dragged past the other side: flip instead of going negative.
  if (w < 0) {
    x += w;
    w = -w;
  }
  if (h < 0) {
    y += h;
    h = -h;
  }
  return [x, y, w, h];
}

/** Is a point inside a ring (even-odd)? */
export function inRing(ring, x, y) {
  let inside = false;
  for (let i = 0, j = ring.length - 2; i + 1 < ring.length; j = i, i += 2) {
    const [xi, yi, xj, yj] = [ring[i], ring[i + 1], ring[j], ring[j + 1]];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi || 1e-12) + xi) inside = !inside;
  }
  return inside;
}

/** The closest point on a ring's edges: { index (insert after), x, y, dist }. */
export function nearestEdge(ring, x, y) {
  let best = null;
  const n = ring.length / 2;
  for (let k = 0; k < n; k++) {
    const [ax, ay] = [ring[2 * k], ring[2 * k + 1]];
    const [bx, by] = [ring[(2 * ((k + 1) % n))], ring[2 * ((k + 1) % n) + 1]];
    const [dx, dy] = [bx - ax, by - ay];
    const len = dx * dx + dy * dy || 1e-12;
    const t = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / len));
    const [px, py] = [ax + t * dx, ay + t * dy];
    const dist = Math.hypot(px - x, py - y);
    if (!best || dist < best.dist) best = { index: k, x: px, y: py, dist };
  }
  return best;
}

// ----- colors and words -----

/** A color per class, the same everywhere (golden-angle hues). */
export function classColor(index) {
  if (index == null || index < 0) return 'hsl(0 0% 60%)';
  const hue = (index * 137.508 + 200) % 360;
  return `hsl(${hue.toFixed(1)} 75% 52%)`;
}

export const STATUS = {
  unreviewed: { label: 'Not reviewed', tone: '' },
  reviewed: { label: 'Reviewed', tone: 'success' },
  flagged: { label: 'Flagged', tone: 'warning' },
  excluded: { label: 'Excluded', tone: 'danger' },
};

export const FORMAT_NAMES = {
  coco: 'COCO',
  kwcoco: 'kwcoco',
  coco_results: 'Predictions (COCO results, boxes per file)',
  yolo: 'YOLO',
  viame_csv: 'VIAME CSV (DIVE)',
  oasis: 'List of files',
  sites: 'Site table',
  unknown: 'Unknown',
};

export const SORTS = [
  ['path', 'Path'],
  ['name', 'File name'],
  ['labels_desc', 'Most labels'],
  ['labels_asc', 'Fewest labels'],
  ['errors_desc', 'Most model errors'],
  ['fp_desc', 'Most false positives'],
  ['fn_desc', 'Most missed objects'],
  ['score_asc', 'Least confident'],
  ['size_desc', 'Largest files'],
  ['newest', 'Newest'],
  ['random', 'Shuffled'],
];

export const LABEL_FILTERS = [
  ['any', 'All images'],
  ['labeled', 'With labels'],
  ['negative', 'Labelled empty'],
  ['unlabeled', 'Not in the labels'],
  ['predicted', 'With predictions'],
  ['disagree', 'Labels and model disagree'],
];

/** Online map tiles for the Map tab. */
export const MAP_TILES = {
  osm: { name: 'Streets (OpenStreetMap)', url: 'https://tile.openstreetmap.org/{z}/{x}/{y}.png', attribution: '&copy; OpenStreetMap contributors', maxZoom: 19 },
  imagery: { name: 'Satellite (Esri)', url: 'https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}', attribution: 'Tiles &copy; Esri, Maxar, Earthstar Geographics', maxZoom: 19 },
  ocean: { name: 'Ocean (Esri)', url: 'https://server.arcgisonline.com/ArcGIS/rest/services/Ocean/World_Ocean_Base/MapServer/tile/{z}/{y}/{x}', attribution: 'Tiles &copy; Esri, GEBCO, NOAA, National Geographic', maxZoom: 13 },
};

/** A gs:// URI from what people paste: gs://…, a Cloud Console browser link, or a
 * storage.googleapis.com / storage.cloud.google.com link. Null for anything else. */
export function toGs(text) {
  const t = (text || '').trim();
  if (/^gs:\/\//i.test(t)) return `gs://${t.slice(5)}`;
  const m = /^https?:\/\/(?:console\.cloud\.google\.com\/storage\/browser\/(?:_details\/)?|storage\.googleapis\.com\/|storage\.cloud\.google\.com\/)([^?#;]+)/i.exec(t);
  if (!m) return null;
  try {
    return `gs://${decodeURIComponent(m[1])}`;
  } catch {
    return `gs://${m[1]}`;
  }
}

/** A gs:// URI split: { bucket, path }. */
export function splitGs(uri) {
  const m = /^gs:\/\/([^/]+)\/?(.*)$/.exec((uri || '').trim());
  return m ? { bucket: m[1], path: m[2] } : null;
}

/** The jsmedia URL of an object (full-size image or video), streamed by the app. */
export function mediaUrl(base, obj, { allowCold = false } = {}) {
  const params = new URLSearchParams();
  if (obj.size) params.set('size', String(obj.size));
  if (obj.generation) params.set('gen', obj.generation);
  if (obj.storage_class) params.set('sc', obj.storage_class);
  if (allowCold) params.set('cold', '1');
  return `${base}${encodeURIComponent(obj.bucket)}/${encodeURIComponent(obj.path)}?${params}`;
}

/** A number with thousands separators. */
export const n = (v) => (v ?? 0).toLocaleString();

export const pct = (part, whole) => (whole ? `${Math.round((part / whole) * 100)}%` : '–');

/** "3 images", "1 image". */
export const plural = (count, one, many = `${one}s`) => `${n(count)} ${count === 1 ? one : many}`;

/** A review spec's label set entry from a path and what sniffing said. */
export function setFromPath(path, sniffed, index = 0) {
  const name = (path.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || `labels ${index + 1}`).replace(/\.((kwcoco\.)?json|csv)$/i, '');
  const predictions = sniffed?.predictions || sniffed?.format === 'coco_results' || /pred|result|detect|infer|model|run/i.test(path);
  return { name, role: predictions ? 'predictions' : 'ground_truth', path, format: sniffed?.format && !['unknown', 'oasis', 'sites'].includes(sniffed.format) ? sniffed.format : null, label_space: 'auto' };
}
