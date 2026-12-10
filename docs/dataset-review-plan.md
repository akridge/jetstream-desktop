# Dataset review: plan

A new sidebar view for checking and correcting AI datasets that live in Cloud Storage. The user
points JetStream at their images (a catalog, a saved catalog or a bucket folder) and at one or
more label files: COCO, kwcoco, YOLO, or a model run's predictions. JetStream matches labels to
images by file name. The user then gets:

- a summary and overview report,
- a thumbnail grid with the boxes drawn on,
- an image and video viewer for zooming in and correcting labels,
- a map of the sites from site metadata or EXIF GPS,
- a list of problems in the data.

It is like FiftyOne, but desktop and native. The images stay in the bucket and are never
copied as a whole, the Rust core does the heavy work, and nothing has to be set up in Python.

---

## 1. What already exists to build on

| Need | Already in the app | Where |
|---|---|---|
| List images under a bucket prefix, filtered by kind, with size/md5/crc32c/generation | Catalog scan (`Listing`, `FileRow`) | `desktop/transfer/src/catalog.rs` |
| Image list from a catalog JSON | OASIS export (`instances`, `instances_grouped`, `site_instances`); saved catalogs on the server | `catalog.rs` (`oasis_payload`), `api.savedCatalog` |
| Groups and site instances per image | Catalog grouping (filename token, folder, regex, manual) | `catalog.rs` (`group_key`, `site_instances`) |
| Thumbnails at 256 px and previews at 1024 px, EXIF-preview fast path, disk cache, cold-storage guard | `thumbs.rs`, `thumbnail` command, `thumbLoader` (4 at once, only on screen) | `transfer/src/thumbs.rs`, `app/src/lib/thumbs.svelte.js`, `ThumbTile.svelte` |
| Range reads (first 64 KB of a file) | `GcsClient::download_range`, `preview_text` | `transfer/src/gcs.rs`, `preview.rs` |
| Dataset metadata incl. bounding box (InPort / ISO 19115) | `DatasetInfo` | `transfer/src/catalog_meta.rs`, `DatasetInfoCard.svelte` |
| Charts | `Donut`, `BarList`, SVG chart helpers | `components/`, `lib/flightdeck.js` |
| Printable self-contained HTML report | Sync report | `lib/report.js` |
| Progress and cancel for long engine work | `track()` + `cloud-op-progress` + `cancel_cloud_op` | `src-tauri/src/main.rs` |
| Move/quarantine objects with undo | `plan_cloud_op` / `run_cloud_op` / `undo_cloud_op` | `fileops.rs` |
| Local storage for app records | `data_dir()` (receipts live there); `rusqlite` already a dependency | `main.rs`, `transfer/Cargo.toml` |
| Preview pane, context menus, sheets, command palette | Reusable patterns | `PreviewPane.svelte`, `ContextMenu.svelte`, `Sheet.svelte`, `CommandPalette.svelte` |

The app does not have these yet, and they are the new work:

- reading any annotation format;
- an overlay renderer;
- an editor;
- video playback;
- a map;
- QA checks and evaluation for labels.

Two findings from the code matter for the design:

1. **Thumbnails apply EXIF orientation** (`thumbs.rs`, `apply_orientation`) and **don't report
   the original image size**. Boxes are given in original pixel space, so the thumbnail
   response has to say which way the original was turned and how big it was. Otherwise boxes
   land in the wrong place on rotated camera photos.
2. **Video has no preview today.** Tiles show a `FileVideo` icon, and `thumbs.rs` decodes
   images only. Playing video needs a streaming path with Range support (section 7).

---

## 2. Where it lives and how users get to it

**Sidebar:** add **Dataset review** to the *Cloud* group, right under *Catalogs*, as view id
`review`. It uses the `scan-search` icon (or `scan-eye`). Recent reviews show as indented
sub-items, the same way starred places show under *Cloud storage* (`Sidebar.svelte`).

```js
{ id: 'review', label: 'Dataset review', icon: ScanSearch },
```

**Other ways in:**

- **Cloud storage, right-click a folder:** **Review as dataset…** opens the Sources sheet
  with that folder as the image source. It also looks in the folder for label files
  (section 3.4).
- **Catalogs:** a **Review labels…** button on a built catalog. It hands over the catalog's
  `op_id`, so the bucket isn't listed again. The saved-catalog list gets the same button.
- **Command palette:** **Review a dataset…**, plus **Open review: \<name\>** for each saved
  review.

**The view's layout:**

```
┌ Dataset review ─ "HA2401 fish detections" ──────────── [Sources] [Export ▾] ┐
│ Overview │ Browse │ Issues (37) │ Map │ Evaluate                            │
├──────────────────────────────────────────────────────────────────────────────┤
│ (tab content)                                                                │
└──────────────────────────────────────────────────────────────────────────────┘
```

The smallest main area is 728 px wide (a 960 px window minus the 232 px sidebar), so the
viewer and editor open **full-view** over the tab, as `FlightDeck` does. **Esc** goes back to
the grid at the same scroll position.

---

## 3. Inputs

A **review** (saved session) is made of:

- one image source,
- one or more label sets, each marked as ground truth or as predictions,
- optional site metadata,
- the join settings,
- the user's edits and review states.

### 3.1 Image sources

| Source | Notes |
|---|---|
| Built catalog (`op_id`) | No re-listing. Gives the groups and site instances too. |
| Saved catalog or OASIS JSON file (local or `gs://`) | `instances` / `instances_grouped` / `site_instances`. The objects' details (size, md5, generation) come from one listing of the common prefix, using the catalog scan machinery. |
| Bucket prefix | Runs `catalog::scan` with kinds `images` + `video`. |
| *(Later)* local folder | Thumbnails would read from disk instead of GCS. |
| *None* | Only a label file is given. Its `file_name`s are resolved against a root `gs://` prefix that the user enters, or that the file implies. |

### 3.2 Label sets

Each label set can be a local file or a `gs://` object. A review can have several (for
example ground truth, model v3 and model v4).

| Format | How it's detected | What to know when parsing |
|---|---|---|
| **COCO** (`instances_*.json`) | Object with `images`, `annotations`, `categories` | `bbox` is `[x, y, w, h]` in absolute pixels. `segmentation` is polygons or RLE (`iscrowd`). Category ids are often not contiguous. |
| **kwcoco** (`*.kwcoco.json`, `.kwcoco.zip`) | COCO keys plus any of `videos`, `tracks`, `keypoint_categories`, or images with `video_id` / `frame_index` | A superset of COCO. Images can have `video_id`, `frame_index`, `timestamp`, `channels` and `assets`/`auxiliary` (multispectral). Annotations can have `score`, `prob`, `track_id`, `weight`, polygons written as `{exterior, interiors}`, and keypoints as `{xy, keypoint_category_id}` dicts. Unknown fields are kept for export. |
| **COCO results** (predictions) | A bare JSON **array** of `{image_id, category_id, bbox, score}` | It has no `images` or `categories`, so it **must be paired** with a COCO or kwcoco set that has them. The Sources sheet makes the user pick which one. |
| **YOLO** (folder of `.txt`, or zip) | `data.yaml`, or a `labels/` folder that sits next to `images/` | Each line is `cls cx cy w h` (normalized 0–1), with an optional 6th value for confidence in predictions. **The task type is ambiguous from the numbers alone:** 9 values can be an OBB box or a 4-point polygon. It's taken from `data.yaml` (`kpt_shape` means pose) or from the user's choice, with a guessed default. `names` can be a list or a `{id: name}` map. **A missing txt means unlabeled; an empty txt means an explicit negative.** |
| *(Later)* Pascal VOC XML, CVAT XML, Label Studio JSON, MOT CSV | | Through the same normalized model. |

**Format sniffing:** read the first 64 KB with the existing range read and look at the
top-level shape and keys. The user can override the result.

**YOLO in a bucket** means thousands of small GETs. The plan:

1. One listing of the `labels/` prefix.
2. Fetch the files about 32 at a time.
3. Cache them by generation in the review's folder, so reopening the review costs nothing.

### 3.3 Site metadata (for the map)

This can be a CSV, JSON or GeoJSON file, local or `gs://`. Columns are detected automatically:

- **latitude:** `lat`, `latitude`, `y`, `decimalLatitude`
- **longitude:** `lon`, `lng`, `long`, `longitude`, `x`, `decimalLongitude`
- **site key:** `site`, `site_id`, `station`, `name`

The user can override any of them.

**How a site attaches to images, chosen in the Sources sheet:**

- the image's **catalog group** (the catalog already computes it, for example a
  `HAW_2019_001` filename token);
- a **folder segment**;
- a **regex** on the file name;
- a **field on the image record** (kwcoco and COCO images often carry `site`, `lat` and `lon`).

**Other places a location can come from:**

- **EXIF GPS:** read in the same 128 KB EXIF probe the thumbnails already do (`kamadak-exif`
  is already a dependency).
- **kwcoco `geos_corners`.**
- The InPort dataset's **bounding box**, drawn as an outline on the map.

**Validation:** lat/lon must be in range. If `|lat| > 90` but the values would fit with lat
and lon swapped, the swap is offered. Rows with no location are counted.

### 3.4 Finding label files automatically

When the source is a bucket folder, list it once and suggest these as label sets:

- `*.kwcoco.json` and `*.kwcoco.zip`;
- `*.json` files that sniff as COCO or COCO results;
- `data.yaml` together with `labels/`;
- `*.csv` and `*.geojson` files with lat/lon columns, as site metadata.

Every suggestion shows its detected format and a rough count before the user adds it.

---

## 4. Matching labels to images

Every image record in a label set has to be matched to an object in storage. There are often
many thousands of records, so this runs in Rust in O(n) using hash indexes. The strategies are
tried in order, and the first unique hit wins:

1. **Exact URI or path.** Catalogs and some kwcoco files hold full `gs://` URIs.
2. **Longest path suffix.** For example `train/abc.jpg` matches
   `survey/2024/images/train/abc.jpg`. Annotation tools usually store paths relative to some
   root.
3. **Basename**, optionally ignoring case.
4. **Stem (name without extension).** YOLO pairs labels to images this way, and it also
   covers `.JPG` vs `.jpg` and images converted from TIFF to PNG.

**More than one candidate at the same level** counts as *ambiguous*. Such records are left
unmatched and listed under Issues with every candidate. They are never guessed silently.

**The match report** is the first thing the user sees after opening a review:

```
Images in storage            12,480
Records in ground truth      12,311   matched 12,290 · missing 14 · ambiguous 7
Records in predictions v4    12,480   matched 12,480
Storage images with no ground truth record   190   (unlabeled, not the same as "no objects")
```

The settings (strategy, case-insensitive, root prefix to strip or add) can be changed, and
matching then runs again without fetching anything.

---

## 5. Screens

### 5.1 Sources sheet

- Pick the **image source** (section 3.1).
- Add **label sets**: a file or `gs://` path, its detected format, a role (ground truth or
  predictions), and a name and color.
- Add **site metadata** (optional).
- Set the **join options**.
- **Open** builds the review, with progress and a Stop button, using `track()` and
  `cloud-op-progress`.

### 5.2 Overview (summary and overview report)

**Summary cards at the top:**

- images;
- labeled, unlabeled and explicit-negative images;
- annotations and categories for each label set;
- issues found;
- bytes and storage classes (with a warning that **Nearline/Coldline images cost money to
  preview**);
- review progress (reviewed, flagged, excluded).

**Overview section below:**

- Class distribution as a `BarList`, with ground truth and each prediction set side by side.
- Annotations per image (histogram).
- Box size: the COCO area bands (small <32², medium <96², large) and relative size.
- Aspect ratio.
- **Box-center heatmap** (normalized 0–1). It shows framing bias.
- Breakdown by group or site: images, annotations and the class mix for each.
- Prediction score histogram for each prediction set.
- Image size distribution, once sizes are known (section 9).
- Timeline, when dates are known: the original file times `FileRow.modified` and `created`,
  or EXIF `DateTimeOriginal`.

Clicking any bar or cell opens **Browse** filtered to that slice.

**Export ▸ Report** writes a self-contained printable HTML page in the same way as
`lib/report.js`, with Print / PDF.

### 5.3 Browse (grid)

```
┌ Filters ───────────────┐┌──────────────────────────────────────────────┐
│ Label sets  ☑GT ☑v4    ││ [img▢▢] [img▢ ] [img  ] [img▢▢▢] [img▢]       │
│ Classes  ☑fish ☐coral… ││  12 · ✓  3 ·⚑   0 · —   41 ·    2 ·          │
│ Score ≥ ──●────── 0.40 ││ ...                                          │
│ Group / site   ▾       ││                                              │
│ Status  unreviewed ▾   ││                                              │
│ Has labels / none / neg ││                                              │
│ Issue type   ▾          ││                                              │
│ Sort: name · #labels ·  ││                                              │
│   most errors · lowest  ││                                              │
│   score · disagreement  ││                                              │
└────────────────────────┘└──────────────────────────────────────────────┘
```

- **Tiles** are `ThumbTile` with a `BoxOverlay` drawn on top. Each tile shows its label
  count, a review-state badge and an issue marker.
- **Filters and sorting run in Rust** over the whole review (the `review_query` command).
  The UI receives pages of about 200 images with their annotations, in the same way as
  `catalog_group_files`.
- **Selecting several tiles** works for bulk actions: mark reviewed, flag, exclude, add a
  tag, set the class of every box, and **"Make a catalog of these"**, which turns the
  selection into a new OASIS catalog (for example "images to re-annotate").
- **Toggles:** show or hide each label set, show labels as text, show scores.

### 5.4 Viewer and editor (full view)

- **The full-resolution image** comes from the media protocol (section 7). The browser
  decodes JPEG, PNG and WebP itself; TIFF and BMP fall back to the Rust core, which
  converts them to a large JPEG.
- **Zoom and pan:** the wheel and drag, `0` to fit the image, `1` for 100 %.
- **Overlay:** SVG with `viewBox="0 0 W H"` in original pixels, so no arithmetic is needed at
  any zoom. Above about 1,500 annotations it switches to canvas (dense counting datasets
  such as fish schools or coral points).
- **Side panel:**
  - the annotation list for each label set, with class, score, size and track;
  - the image's facts (path, size, dims, EXIF, site, group);
  - its issues;
  - a notes field.

**Editing (phase 2):**

| Key | Action |
|---|---|
| Click / Tab | Select a box |
| Drag / handles | Move or resize the selected box |
| `N` then drag | Draw a new box |
| `1`–`9` or type a name | Set the class |
| `Del` | Delete the annotation |
| `A` / `R` | Accept a prediction (copy it to ground truth) / reject it (mark it as a false positive) |
| `Space` | Mark the image reviewed and go to the next one |
| `F` / `X` | Flag the image / exclude it from the dataset |
| `←` / `→` | Previous / next image in the current filter and sort |
| `Ctrl+Z` / `Ctrl+Shift+Z` | Undo / redo |

Polygons and keypoints are **view-only in v1**; editing their vertices comes later.

**Category tools**, on a separate panel: rename, merge two classes, and remap ids. Each is one
logged edit that applies everywhere.

### 5.5 Issues (QA checks)

The checks run in Rust when the review opens and again after edits. Each kind of issue is a
row with a count; clicking a row opens Browse filtered to those images.

| Check | Why it matters |
|---|---|
| Record has no matching image in storage (missing) | Broken dataset |
| Image matched more than one object (ambiguous) | Silent mislabeling |
| Image in storage with no record (unlabeled), shown apart from images labeled as negatives | The two are often confused |
| Label file or record with no image (orphan) | Leftovers |
| Duplicate image records or annotation ids | Breaks training tools |
| Unknown category id | Breaks training tools |
| Box outside the image, negative, zero-area, or a degenerate polygon | Bad labels |
| YOLO values outside [0, 1] | Bad export |
| Annotation `width`/`height` ≠ real size, or **sizes swapped** | Hints at an EXIF orientation mismatch (section 8) |
| Near-duplicate boxes (IoU > 0.95, same class) | Labeled twice |
| Tiny boxes (< N px, set by the user) | Often noise |
| **Identical files (same md5/crc32c) with different labels** | Conflicting labels. Free to check: the listing already has checksums. |
| Unreadable or corrupt images (the thumbnail decode returned `unreadable`) | Bad data |
| Cold-storage images | Cost warning |
| Classes with very few examples; a class in ground truth that is never predicted, or the reverse | Data balance |

### 5.6 Map

- **Points** come from site metadata, image fields or EXIF GPS. They cluster when zoomed out.
  Each point is sized by image count and colored by label count or by issue rate.
- **Clicking a site** shows its card (name, images, the class mix, a few thumbnails) and an
  **Open in Browse** button.
- **The dataset's InPort bounding box** is drawn as an outline.
- **Lasso-select** sites to filter Browse.
- **Basemap:** a bundled Natural Earth 1:110m land layer, about 150 KB, so the map **works
  offline**, at sea or in the field. Online tiles are optional, with the tile URL set in
  Settings, because tile providers' terms differ and NOAA may prefer its own chart services.
  The rendering library is **Leaflet** (about 42 KB gzipped). MapLibre is about 800 KB and
  isn't needed for points.

### 5.7 Evaluate (ground truth vs predictions; phase 4)

- Pick a ground-truth set and a prediction set, an IoU threshold (0.5 by default, plus the
  0.5:0.95 average) and a score threshold.
- **Matching works like COCO.** For each image and class, predictions are taken in order of
  score and each is matched to the unmatched ground-truth box with the highest IoU at or
  above the threshold.
- **Results:**
  - precision, recall and AP for each class, plus mAP;
  - a PR curve;
  - a **confusion matrix** from class-agnostic matching, with a *background* row and column
    for missed and spurious boxes. Clicking a cell opens those images.
- **Each image gets TP, FP and FN counts**, so Browse can sort by *most errors* or *most
  missed*.
- Matches are computed once for each IoU threshold. Moving the score slider then only
  re-filters, in O(n), so it updates instantly.
- **Compare runs:** v3 and v4 side by side (where they disagree, and per-class AP deltas).

---

## 6. Corrections: they never touch the originals

- **Originals are never modified.** Every change is an entry in an append-only **edit log**,
  for example:

  ```json
  {"seq": 412, "at": "…", "account": "…", "op": "set_bbox", "set": "gt", "ann": 9134, "from": [..], "to": [..]}
  ```

  The ops are `add_ann`, `delete_ann`, `set_bbox`, `set_category`, `accept_pred`,
  `reject_pred`, `rename_category`, `merge_categories`, `set_image_state` and `set_note`.
- The log, the per-image state (unreviewed, reviewed, flagged or excluded, plus tags and a
  note) and the review's settings go in **one SQLite file per review**, at
  `data_dir()/reviews/<id>.sqlite`. In the portable build that is inside JetStreamData.
  Undo and redo walk the log.
- **What can be exported:**
  - **Corrected labels in the original format.** kwcoco and COCO keep unknown fields and
    the existing ids, and add new ids above the current maximum. For YOLO, only the txt
    files of changed images are rewritten, into a new folder.
  - **Corrected labels in another format:** COCO ↔ kwcoco ↔ YOLO. A conversion that loses
    information (for example polygons to YOLO detect) warns first.
  - **The edit log** as CSV or JSON, as an audit trail in the same spirit as receipts.
  - **A subset as an OASIS catalog,** through the existing catalog export.
  - **The report** (section 5.2).
- **Save to bucket** uploads the exported file *next to* the original with a new name, such
  as `….reviewed-20261210.kwcoco.json`. It uses an `ifGenerationMatch=0` precondition, so it
  never overwrites anything.
- **Bucket actions on images:** *Move flagged images to a quarantine folder* reuses
  `plan_cloud_op` / `run_cloud_op`, so it gets their confirmation and **undo** for free.

---

## 7. Video

Videos come in two shapes, and both are handled automatically when the review opens:

1. **Frame sequences.** These are kwcoco `videos` with frame images (`video_id` +
   `frame_index`), COCO-VID, or YOLO frame txts. They show as **one tile per video** with a
   filmstrip. The viewer plays the frames as a sequence (prefetching the next N frames at
   1024 px) with the overlay and a frame scrubber.
2. **A video file plus per-frame labels.** Examples are Ultralytics `save_txt` output on a
   video (`<stem>_<frame>.txt`), MOT-style CSVs, or a kwcoco video whose name matches an
   `.mp4` in the bucket. The viewer plays the file in the **native `<video>` element** and
   draws that frame's boxes on each displayed frame, using `requestVideoFrameCallback` and
   falling back to `timeupdate`.

### The media protocol (new, shared with full-resolution images)

Register a Tauri asynchronous URI scheme, `jsmedia://localhost/<bucket>/<object>?generation=…`.
It turns the webview's `Range` requests into `GcsClient::download_range` calls and answers
`206 Partial Content` with `Content-Range`. With that, `<video>` can stream and **seek** a
multi-GB file without downloading it, and `<img>` can load originals for deep zoom. Rules:

- Use the signed-in user's own token. The scheme only answers this app's webview.
- **Refuse cold-storage objects** unless the user has clicked through the same cost prompt
  that thumbnails use.
- Send `Access-Control-Allow-Origin` for the app's origin, so a frame can be drawn to a
  canvas without tainting it. Video **poster thumbnails** are captured that way: seek to
  about 1 s, then `drawImage`. No ffmpeg is needed.

### Matching frames

The frame number is `round(mediaTime × fps)`. fps comes from the annotation's metadata when
it has one (the kwcoco video record, MOT `seqinfo`); otherwise the user enters it (30 by
default). A **frame offset** control (± frames) fixes 0-based vs 1-based numbering, which
differs between tools.

`track_id` gives each object a stable color across frames, and a track can be selected to
step through every frame it appears in.

### Codecs

What can play depends on the platform's webview:

| Webview | Plays |
|---|---|
| WebView2 (Windows) | H.264 MP4; HEVC only with the OS extension |
| WKWebView (macOS) | H.264 and HEVC |
| WebKitGTK (Linux) | Needs GStreamer plugins (`gst-libav`) |

MKV and AVI generally don't play in a webview. When a file can't be played, the viewer says
why and offers frames-only mode if there are frame labels, or **Open with the default app**.
Extracting frames with an optional ffmpeg found on PATH comes later.

---

## 8. Coordinates

- **Internal model:** boxes are `[x, y, w, h]`, top-left origin, in the label set's own units.
  Each set has a `units` flag, `pixels` or `normalized` (YOLO). Values are converted when
  shown, so YOLO doesn't need image sizes up front.
- **EXIF orientation:** the thumbnail and media responses are extended to return
  `orig_width`, `orig_height` and `orientation`. Each label set has a **label space**:
  - `auto` (default): if the record's `width`/`height` match the upright size, the boxes
    are upright; if they match the raw size, they are raw.
  - `upright`
  - `raw`

  The overlay then transforms raw boxes to upright. When this decides anything, the Issues
  tab says so.
- **Category ids:** COCO ids are arbitrary and YOLO's are 0-based indexes. Each set's ids
  are mapped to one shared category table by **name**, and the user can edit the mapping, so
  ground truth "Fish" (id 1) and predictions `0: fish` line up.
- **Pure helpers** in `lib/review.js` do these conversions: units, orientation and the
  viewBox. They are unit-tested.

---

## 9. Scale and cost

Target: **1 M images and 10 M annotations** in one review, on an ordinary laptop.

- **Parsing:** serde with typed structs. Fields the app doesn't use are kept as
  `Box<RawValue>` (enable the `raw_value` feature of `serde_json`), so they cost little
  memory and still export exactly. An annotation's core data fits in a compact struct of
  about 40 bytes. Large files are read with `BufReader`; gzip or zip are decompressed as a
  stream.
- **Indexes:** annotations are sorted by image and each image keeps a `Range<u32>` into
  them. There is a per-class bitmap/index for fast filters, and `rayon` is used for stats
  and evaluation.
- **The UI only receives pages.** Nothing ships the whole dataset to the webview.
- **Image sizes:** COCO and kwcoco usually include them. When they're missing (YOLO), an
  opt-in **"Measure image sizes"** job reads only the header (a JPEG SOF or PNG IHDR in the
  first 64 KB) about 16 at a time, with progress, Stop, and caching in the review. Pixel-size
  stats and checks say *"needs image sizes"* until it has run.
- **Network cost** goes through the existing guards: the thumbnail cap, the cold-storage
  prompt, the transfer limit and the 4-at-once thumbnail slots.

---

## 10. Architecture

### Rust engine: `desktop/transfer/src/review/`

| File | Responsibility |
|---|---|
| `mod.rs` | `Review` (images, categories, videos, label sets, sites, join report), `ImageRec`, `Ann`, `LabelSet` |
| `formats/coco.rs` | COCO, kwcoco and COCO results: read and write, keeping fields it doesn't know |
| `formats/yolo.rs` | YOLO detect, segment, OBB and pose; `data.yaml`; folder or zip; read and write |
| `formats/sniff.rs` | Format detection from the first 64 KB |
| `sites.rs` | Site CSV/JSON/GeoJSON, column detection, EXIF GPS |
| `join.rs` | The matching strategies and the match report |
| `query.rs` | Filters and sorts for Browse (`ReviewQuery`) |
| `stats.rs` | Overview numbers |
| `issues.rs` | QA checks |
| `eval.rs` | Matching, P/R/AP and the confusion matrix |
| `edits.rs` | Edit ops, applying them, undo and redo |
| `store.rs` | The SQLite review file |
| `export.rs` | Format writers, the edit-log CSV, the subset catalog |

`thumbs.rs` changes: return `orig_width`, `orig_height` and `orientation`; read EXIF GPS during
the probe; add a header-only dimension probe.

The engine CLI (`jetstream-transfer`) gets `review stats|issues|convert|eval` subcommands, so
the same code works headless and in CI.

### Tauri layer: `desktop/src-tauri/src/review.rs`

`main.rs` is already 1,556 lines, so this follows the `mounts.rs` precedent and goes in its
own module. It holds open reviews in `Core` like `catalogs`, a few at a time.

`review_sniff`, `review_open` *(progress, cancel)*, `review_rejoin`, `review_query`,
`review_image`, `review_stats`, `review_issues`, `review_edit`, `review_undo`, `review_redo`,
`review_set_state`, `review_categories`, `review_map`, `review_evaluate`, `review_export`,
`review_measure_sizes` *(progress, cancel)*, `review_list`, `review_delete`, `review_close`;
plus the `jsmedia://` scheme registration.

### Svelte UI: `desktop/app/src/`

| File | Role |
|---|---|
| `views/ReviewView.svelte` | Tab shell, the recent-reviews landing page |
| `components/review/SourcesSheet.svelte` | Sources, format detection, join options |
| `components/review/ReviewOverview.svelte` | Cards and charts (reuses `BarList`, `Donut`) |
| `components/review/ReviewGrid.svelte` + `AnnotatedTile.svelte` | Grid; `ThumbTile` + overlay |
| `components/review/BoxOverlay.svelte` | SVG or canvas boxes, polygons, keypoints, labels |
| `components/review/ImageViewer.svelte` | Zoom, pan and editing |
| `components/review/VideoPlayer.svelte` | `<video>` or frame sequence, with the overlay |
| `components/review/IssuesList.svelte`, `SiteMap.svelte`, `EvalPanel.svelte`, `CategoryPanel.svelte` | The other tabs |
| `lib/review.svelte.js` | The open review, filters, selection, keyboard |
| `lib/review.js` + `review.test.mjs` | Pure helpers: coordinates, class colors, query building |
| `lib/reviewReport.js` | The printable report |
| `lib/platform.js` | `review*` invoke wrappers |
| `Sidebar.svelte`, `App.svelte`, `CommandPalette.svelte`, `CloudView.svelte`, `CatalogView.svelte` | Entry points |

**New dependency:** `leaflet`, plus the bundled `ne_110m_land.geojson`. No other front-end
dependencies are needed.

---

## 11. Phases

| Phase | Delivers | Size |
|---|---|---|
| **0. Spike** | Parse a real COCO, kwcoco and YOLO sample; match them to a bucket listing; draw an SVG overlay on the existing thumbnails; check how EXIF orientation behaves; check `jsmedia://` video seek on Windows, macOS and Linux CI builds. | S |
| **1. Read-only reviewer (MVP)** | The sidebar entry and other ways in; the Sources sheet (catalog, saved catalog or prefix + ground truth + optional predictions, local or `gs://`); the match report; Overview; Browse with overlays, filters and a score slider; the full-view image viewer; Issues (integrity checks); saved reviews. | L |
| **2. Corrector** | Box edit tools, review states and tags, category tools; the edit log in SQLite with undo/redo; exports (same or other format, edit log, subset catalog, report); Save to bucket (no overwrite); quarantine through cloud ops. | L |
| **3. Sites and map** | Site metadata import; EXIF GPS; the map with clusters and an offline basemap; filtering by site; a per-site section in the report. | M |
| **4. Video** | The `jsmedia://` protocol; frame-sequence and video-file players with overlays; track colors; poster thumbnails; fps and frame-offset controls; messages when a codec can't play. | M–L |
| **5. Model evaluation** | Several prediction runs; P/R/AP and mAP; confusion matrix; sorting by errors; comparing runs; accepting and rejecting predictions in bulk. | M |
| Later | Local image folders; polygon and keypoint editing; VOC, CVAT, Label Studio and MOT import; optional ffmpeg frame extraction; multi-user review with a merged edit log; similarity search with embeddings (would need a model, so it's out of the native core). | |

Each phase ends with:

- a `CHANGELOG.md` entry;
- a guide page in `website/docs/guides/` (`dataset-review.md`);
- screenshots.

---

## 12. Testing

- **Rust unit tests** with small fixtures in `transfer/tests/fixtures/review/` (COCO, kwcoco
  with a video, COCO results, YOLO detect/seg/OBB, site CSV):
  - parse → export → parse round trips (unknown fields kept, ids stable);
  - every matching strategy and ambiguity;
  - every QA check;
  - the edit log and undo;
  - orientation and unit conversions.
- **Parity test** `tests/test_review_eval_parity.py`, like `test_catalog_parity.py`: compare
  `eval.rs` AP numbers with **pycocotools** on a fixture. It is skipped when pycocotools isn't
  installed.
- **Emulator tests** (`transfer/tests/emulator.rs`): matching against a real listing, and
  `jsmedia://` range responses (206, `Content-Range`, a range at the end of the file, a cold
  object refused).
- **UI tests** (`npm run test:ui`): `review.test.mjs` for the coordinate, color and query
  helpers.
- **Manual pass** with a test bucket:
  - a COCO val2017 subset;
  - a YOLO dataset with ground truth and Ultralytics predictions;
  - `kwcoco toydata` with videos;
  - a NOAA survey folder with a site CSV;
  - phone photos with EXIF rotation.

---

## 13. Open questions (defaults proposed)

1. **Where do corrected labels go?** *Default:* local review first, then an explicit **Save to
   bucket** that writes a new file next to the original and never overwrites.
2. **Online map tiles?** *Default:* offline land basemap; tiles only if a URL is set in
   Settings. Which provider is allowed?
3. **Multi-user review** of the same dataset. *Default:* single user in v1. The edit log
   records the account, so logs can be merged later.
4. **Is polygon and keypoint editing needed in v1,** or is viewing them enough?
5. **Linux video:** is it acceptable to require GStreamer plugins, or should ffmpeg be bundled
   later?
6. **Naming:** "Dataset review" in the Cloud group, or a new **Datasets** group with
   *Catalogs* moved into it?

### Decided

1. Corrections are kept locally (`reviews/<id>/review.db` in JetStream's data folder) and saved
   as numbered versions in `reviews/<id>/versions/`. Each version can be saved anywhere on the
   computer or uploaded to gs:// (beside the original by default) with no-clobber.
2. Online Leaflet tiles: OpenStreetMap, Esri World Imagery and Esri Ocean (Settings › Dataset
   review). Leaflet loads only when the Map tab opens.
3. One reviewer per dataset. The same images and label files reopen the same review
   (matched by a fingerprint of the sources).
4. Box and outline editing (move, resize, points, draw) is in v1; keypoints are shown only.
5. Video playback is an opt-in add-on (Settings › Dataset review), needing GStreamer on Linux.
   Without it, a video's labelled frames are shown on a blank picture.
6. A new **Datasets** group holds Catalogs (moved from Cloud) and Dataset review. The review
   view is loaded on first use, so it adds nothing to start-up for people who don't use it.
