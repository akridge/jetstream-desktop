# JetStream Desktop changes

The desktop app has its own version, separate from the `jetstream` Python package.
Each release's notes come from its section here (`## 0.2.0`, ...). Notes written ahead for
the next version are kept by the release bump; otherwise it adds them from commit subjects.

## 0.2.13

### Dataset review (new)
- **A new Datasets section** in the sidebar holds Catalogs (moved from Cloud) and **Dataset review**: look through the images in a bucket folder, catalog or Catalogs listing with their labels and a model's predictions drawn on top. Reads COCO, kwcoco (with videos), COCO results, YOLO (boxes, outlines, rotated boxes, keypoints) and VIAME CSV, from your computer or a bucket, and matches images by path or file name. Right-click a folder in Cloud storage → **Review as a dataset…**, or **Review with labels…** in Catalogs.
- **Overview:** label statistics, classes per set (rename, merge, add), groups, storage, how the files matched, and an HTML report.
- **Browse and correct:** filter and sort the grid, then fix labels in the viewer: move and resize boxes, edit outline points, draw new boxes and outlines, change classes, accept predictions, and mark images reviewed, flagged or excluded, with undo and keyboard shortcuts.
- **Issues:** missing and unmatched images, empty or out-of-picture boxes, duplicates, size mismatches, sideways photos, rare classes and more, each one click from the images.
- **Map:** sites from a site table and images with a location, on an online map.
- **Evaluate:** mAP, precision, recall and F1 per class, precision–recall curves and a clickable confusion matrix.
- **Versions:** changes are kept on this computer as you work; save a corrected label set as a new version (COCO, kwcoco, COCO results or YOLO), save it anywhere, or upload it beside the original without replacing anything.
- **Videos (add-on):** turn on video playback in Settings › Dataset review to play videos with their labelled frames (on Linux this needs the GStreamer plugins).
- **Lists of files:** the files to review (images and videos) can be a list of `gs://` paths: a plain JSON list, `{"images": [...]}`, objects with a path and a site, an OASIS catalog, or a text or CSV file. Links copied from the Cloud console work too.
    - A short list is looked up file by file; a long one is found by listing only the folders it uses.
    - A folder that can't be listed doesn't stop the review.
- **YOLO datasets:** a `labels/` folder or `data.yaml` is read on its own, without `train.txt` lists. Without an image folder, the images are found above `labels/`. The viewer reads each picture's size itself, so labels show without waiting for the full-size picture, and it says why when that picture doesn't load.
- **Predictions without a COCO file:** a model's boxes can name their images (`file_name`, `image`, `path`), with boxes as `bbox`, corners or `xmin`…`ymax`, grouped per image or keyed by image name, in JSON or JSON lines. COCO results with no COCO file are matched by image number.
- **Better name matching:** numbered names match with or without leading zeros (`12` and `000000000012.jpg`), ties go to the image nearest the label file, and Cloud Storage links and web addresses work as names.
- **VIAME CSV:** detections and tracks from VIAME and DIVE (Kitware) can be read as labels or predictions, alongside COCO and YOLO. Rows with a time go with the CSV's video, tracks keep their ids, and other species, outlines, lengths and attributes are kept. A file whose confidences are below 1 is added as predictions. Versions can be saved back as VIAME CSV.
- **Open in the background:** while a review opens, **Continue in background** (or closing the Sources sheet) lets you use the rest of JetStream. A message says when it's open, or why it couldn't be, with **Change sources…** to try again.
- **Faster listing:** bucket folders are listed side by side, and lists that name many folders look them up 16 at a time.
- **No listing again:** going back to Dataset review shows the open review as you left it. Opening a saved review uses the files listed last time; when that listing is old, storage is checked in the background. If files were added, removed or replaced, the Overview offers **Update the review**. It also shows when the files were listed, with **Check for changes**.
- **Says why it didn't open:** the Sources sheet stays open while a review opens, with its progress and a Stop button. If it fails, the reason is shown there and the sources are kept for another try. A bug inside JetStream is reported as such and written to `desktop-crash.log` in the data folder, instead of the open never finishing.
- **Says why names didn't match:** when most labels find no image, the Overview starts with names from the label files next to the closest names in storage, examples of what storage holds, and what to change.
- **Fewer "dangerous file" warnings:** the Windows build's server now uses a PyInstaller launcher compiled for JetStream, not the stock one that virus scanners and browser download checks often flag. The app still isn't signed, so Windows may still warn about it.
- **Startup errors:** when the bundled server can't start, the startup screen says why (not just "Failed to execute script") and has a **Copy the details** button; the details are also saved to `server-crash.log` in the data folder.

## 0.2.12

### macOS
- **Fixed: JetStream failing to start on macOS** with "Failed to load Python shared library … different Team IDs" (server exited with code 255). The bundled server and its Python are now signed consistently and the app no longer (hopefully) turns on the hardened runtime, which only applies to notarized apps.

## 0.2.11

### macOS
- **No more "JetStream is damaged":** the macOS app is now signed ad hoc, so macOS shows its usual unverified-developer warning instead, and **Open Anyway** in Privacy & Security lets you open it. The build is still for Apple silicon Macs only.
- **Finds gcloud when opened from Finder:** JetStream now looks in your shell's `PATH`, Homebrew and `~/google-cloud-sdk`, so Sign in and uploads work without starting it from a terminal.
- **Dock icon reopens the window** after you close it (JetStream keeps running so uploads continue).

## 0.2.10

### Changes
- Pin PyInstaller for desktop builds
- Add live sync breakdowns and reports
- Improve uploads and cloud mappings

## 0.2.9

### Uploads
- **Auto uploads at once:** a new Auto choice in Settings starts with 2 folders at once and adds more (up to 4) only while the total speed keeps rising; if an extra folder doesn't help, it steps back. Settings shows how many it's using now.

### Live view
- **Progress on the taskbar:** the JetStream icon fills as running syncs progress, and clears when they're done.
- **"Seems stuck" warning:** if a running sync uploads nothing for 10 minutes, a message (with Live view) and a desktop notification say so. Paused syncs, dropped connections and syncs still checking files don't count.
- **Files per second** alongside MB/s on the speed graph, so it's clear when lots of small files are what's slowing it down.
- **Events on the graph:** dropped connections, reconnects, pauses and retries are marked where they happened.
- **What's going up:** a donut of the uploaded files by type, and how many fall in each size band (under 1 MB to over 1 GB), filling in as files arrive.
- **Sync report:** when a sync finishes, Save report writes a one-page report (details, verification, speed graph, breakdowns by type, size and folder, largest and failed files) to JetStream's reports folder; Print / PDF prints it or saves it as a PDF; Copy summary copies one line for an email or ticket.

### Mapped in Explorer
- **Reconnects by itself** after JetStream was closed in the middle of downloads ("The operation is only supported on files under a cloud sync root").
- **Reconnect now:** right-click a mapping that isn't connected in the sidebar.
- **Unmap works when a mapping can't connect:** it still checks for files that haven't uploaded, removes the folder from Explorer's navigation pane, and if Windows keeps the folder itself, says where it is so you can delete it.

## 0.2.8

### Changes
- Update .gitignore
- Add live sync view

## 0.2.7

### Live view
- **Watch a sync as it happens:** Live view (on a syncing folder's card, in a job's details, or "Watch the running sync" in Ctrl+K) fills the window with the upload speed over time, the time left, the peak speed, and every file as it reaches the cloud.
- **Large files in flight** (JetStream engine): each one shows its size, how many parallel parts it's going up in, how long it's been going and any retries.
- **Pauses and dropped connections** show as shaded stretches on the speed graph, with a banner while they last.
- **A summary when it's done:** files and data uploaded, average and peak speed, then the receipt's check of every file against the cloud, with View receipt and Open in Cloud storage.
- Split uploads carry on to the next subfolder by themselves.

## 0.2.6

### Bucket insights
- **See what a bucket or cloud folder holds:** total size, objects and folders; storage classes, kinds of file and file types; the biggest folders (click one to analyze it on its own) and the largest objects. Nothing is changed.
- **Cleanup ideas:** temporary and system files (with a shortcut to review them in Cloud cleanup), and Standard objects not replaced for a year that could be cheaper in a colder class.
- **Bucket settings at a glance** as soon as you start: location, default class, Autoclass, versioning, soft delete and retention.
- **Fast on big buckets:** several parts of the bucket are listed at once, results fill in while it scans, and Stop shows what's been counted so far.
- **Past scans are remembered** on this computer, so you can open one again without rescanning.
- **Pick a folder first:** browse into a bucket's folders (recent buckets open the picker) and analyze just the one you want; folders you've analyzed before show their size and when.
- Analyze any folder from Cloud storage (toolbar or right-click), or from Ctrl+K.

### Mapped in Explorer
- **Unmap from the sidebar:** right-click a mapped bucket and choose Unmap. If saved files haven't uploaded yet, Settings opens to ask first.

### Build
- The Map in Explorer test no longer runs on every build; uncomment it in the workflow when the mount code changes.

## 0.2.5

### Changes
- Add Explorer bucket mapping

## 0.2.4

### Changes
- Escape release-note version regex matching
- Update FolderDialog.svelte
- Bump artifact actions in desktop workflows

## 0.2.3

### Changes
- Update FolderDialog.svelte
- Bump artifact actions in desktop workflows

## 0.2.2

### Changes
- Automate desktop patch bump and release prep
- link update
- Revise README for JetStream Desktop introduction
- Match release-note version headings literally, including backslashes and other regular-expression metacharacters.

## 0.2.1

### Catalogs
- Keep large catalog group lists compact and scrollable, so dataset details and export options are easier to reach.

## 0.2.0

The first release of the new desktop app: synced folders, a cloud file manager and a faster
upload engine, in one window.

### Uploads
- **Large files upload in parallel parts** and are joined in the cloud, checked by checksum. Turn it off in Settings if a bucket needs MD5 checksums.
- **Pause and stop take effect at once.** Resuming picks up where it left off, including partly uploaded files.
- **Speed check:** finds out what limits uploads (the disk or share, the network, or per-file overhead) without storing anything in the bucket.
- **Faster on network shares:** folders are listed many at a time.
- **Internet drops are waited out.** Uploads pause while the connection is down and continue when it's back, without failing files.
- **Preview, then upload.** A preview can go straight on to the upload, reusing what it already worked out.
- **Uploads keep file details:** a proper file type (images open in the browser, not as downloads) and the original modified and created dates.
- **Verification receipts** prove that every file reached the cloud intact. They run quietly after each sync and open as a receipt in the app: what's verified, what isn't and how to fix it, earlier receipts, and a printable copy.
- Speed limit, download to this computer, and drop files onto the window to upload them.

### Folders
- **Many folders, easy to manage:** a summary of what's backed up and what needs you, search, filters with counts, tags, hiding finished projects, sorting with problems first, a compact list view and keyboard shortcuts.
- **Search or do anything (Ctrl+K):** jump to any view or run any action on any folder by typing.
- **Upload complete:** a finished sync says what it uploaded, how much and how fast.
- **A friendly start:** three steps to a first verified upload, ticked off as they happen; milestones along the way (1,000 files, 1 TB, …).
- **Activity by day:** "Today · 3 syncs · 1,240 files uploaded · 8.4 GB".
- **Folders always show what's new** and can upload new files on their own after a quiet period.
- **Folders are watched:** new files are noticed within seconds.
- **Add several folders at once**, choose subfolders, and upload all of them from one bar.
- **Compare** a folder with its cloud copy, with live progress.
- Scheduled syncs, and a choice to create a folder named after the source in the destination.

### Cloud storage
- A file manager for buckets: rename, move, copy, delete and restore.
- **Catalogs:** the catalog tool, rebuilt in the app. Images by default and any other kind of file as an option, grouping that updates as you change it, group thumbnails and a gallery, and no 50,000-file limit. The OASIS JSON is identical to the classic tool's; detailed CSV/JSON exports and NOAA InPort / ISO 19115 dataset information are new.
- **Thumbnails** for images (optional), with a size-limited cache.
- **Preview pane:** a larger image, the start of CSV and text files, and every detail of the selected file (original dates, checksums, storage class, custom metadata). Reads only the first 64 KB of big files.
- **Fix file details** adds file types and original dates to files uploaded by older versions, without uploading them again. It shows live progress, before and after for each file, and a summary when it's done.
- **Starred locations** in the sidebar, one click away.
- Folder insights and cloud cleanup.

### Windows
- **Map in Explorer:** show a bucket or folder as a folder in File Explorer (and optionally a drive letter), OneDrive-style. Files download when opened and upload when saved; renames, moves and deletes happen in the bucket; edits that clash with someone else's are kept as conflict copies; downloaded copies stay under a space limit you set. No extra programs or admin rights.
- **Portable build:** unzip and run, no install. Settings and history stay next to the app.
- The app checks for new versions and says when one is available (turn this off in Settings), and shows what's new after an update.
- **Notifications your way:** for every finished job, only for problems, or off, with quiet hours.
