# Dataset review

Look through the images in a bucket with their labels, and a model's predictions, drawn on top. Find problems, correct boxes and outlines, compare the model with the ground truth, and save the corrected labels as a new version. Open **Dataset review** in the sidebar (under **Datasets**), right-click a folder in Cloud storage → **Review as a dataset…**, or build a catalog and choose **Review with labels…**.

## What it reads

- **Files to review:** every picture and video under a bucket folder, a list of files, a listing built in Catalogs, or only the files the label files name.
    - A **list of files** (images and videos) can be on your computer or in a bucket. It can be JSON with `gs://` paths, in any of these forms:
        - a plain list: `["gs://bucket/survey/a.jpg", …]`
        - `{"images": [...]}`
        - objects with a path field, where a `site` or `group` field groups them
        - an OASIS catalog
    - It can also be a text or CSV file with `gs://` paths. Links copied from the Cloud console or `storage.googleapis.com` work too.
    - A list file typed where the folder goes is read as a list. Adding one under **Files…** makes it the images.
    - With **Named by the labels**, the images are looked for next to the label files: the dataset folder above `labels/` for YOLO, and the folder above `annotations/` for COCO and VIAME CSV.
- **Labels and predictions:** COCO, kwcoco (including videos and their frames), a model's predictions, VIAME CSV (from VIAME and DIVE, with tracks), and YOLO (boxes, outlines, rotated boxes and keypoints, with `data.yaml` or `classes.txt`). Each file is either **Ground truth** or **Predictions**; add as many as you like. Files can be on your computer or in a bucket. **Find label files here** looks in the images' folder for you; it pairs a YOLO `labels/` folder with the `data.yaml` next to it. A YOLO set can be the `labels/` folder or the `data.yaml` itself. In a dataset folder, only the `.txt` files under `labels/` are read, not lists such as `train.txt`.
- **Sites (optional):** a CSV or JSON table of sites with latitude and longitude. Images are matched to sites by their catalog group, a folder in their path, part of the file name, a pattern, or a site field in the labels.

Predictions don't need a COCO file with them. JetStream reads:

- COCO results (`[{"image_id", "category_id", "bbox", "score"}, …]`): the image ids are looked up in the COCO or kwcoco file you add with them. Without one, or when most ids aren't in it, they're matched by image number (`12` matches `000000000012.jpg`).
- A list of boxes that each name their image: `file_name`, `image`, `path` or `uri` with `bbox` (x, y, width, height), `box` or `xyxy` (corners), or `xmin`/`ymin`/`xmax`/`ymax`, and `score` or `confidence` and `label` or `class`.
- One entry per image with its boxes (`{"file_name": …, "detections": [...]}`, also torchvision's `boxes`, `scores` and `labels` lists), `{"predictions": [...]}`, or `{"a.jpg": [boxes], …}`. JSON lines (`.jsonl`) work too.

- VIAME CSV, the detection and track files of VIAME and DIVE (Kitware): one row per box, with the image or a time, the frame number, the box corners, the confidence, the length, then species and confidence pairs, outlines (`(poly) x y …`) and attributes (`(atr) …`). It works for labels and predictions alike; a file whose confidences are below 1 is added as predictions.

Boxes whose numbers are all between 0 and 1 are read as fractions of the picture. A version saved from predictions read by name keeps each image's name and the class name.

Images and labels are matched by name: the full path first, then the end of the path, then the file name, then the name without its extension, then the image number. When several images match equally well, the one nearest the label file in the bucket is used (`site1/annotations.json` takes `site1/IMG_0001.JPG`). Names can be `gs://` paths, Cloud Storage links, or paths from another computer (`C:\data\…`).

When opening fails, the Sources sheet stays open and says why, so you can change the sources and try again. When most labels don't find their image, the Overview starts with what went wrong: how many matched, a few names from the label files with the closest name in storage, a few image names from storage, and what to change. **How the files matched** shows how each label file matched, and which records matched nothing or more than one file. If the label files use paths from another computer (`/data/coco/images/…`), set **Remove from the start of label paths** under **Matching names**.

Opening the same images and label files again continues the same review, with its changes.

Listing a large bucket folder can take a while, so you don't have to wait for it: choose **Continue in background** (or close the Sources sheet) and use the rest of JetStream meanwhile. A message says when the review is open, or why it couldn't be; **Change sources…** then brings the sources back. Folders are listed side by side, so big ones are quicker than before.

The files listed are kept with the review. Going back to Dataset review shows it as you left it, and opening it again later uses the files listed last time instead of listing storage again. When that listing is more than a few minutes old, JetStream checks storage in the background. If files were added, removed or replaced, the Overview says so, and **Update the review** opens it with the files as they are now. The Overview also says when the files were listed and has **Check for changes**.

## Overview

Counts, review progress, each label set's statistics (labels per image, object size, shape, confidence and where in the picture objects are), the classes and how many labels each set has of them, groups (sites or folders), storage classes and tags. Click a class, group or tag to browse those images.

- **Rename** or **merge** classes, or **add** one.
- **Read sizes:** YOLO labels are fractions of the picture, so drawing them needs each image's size. JetStream reads only the first few kilobytes of each file (and its EXIF orientation, so sideways phone pictures are shown upright). The viewer also reads the size of each image you open. If it can't, the viewer draws the labels on the preview, or on a blank, and says why.
- **Report…** saves a one-page HTML report: the overview, problems found, the latest model evaluation and the versions saved.

## Browse

A grid of the images with their labels drawn on them: ground truth solid, predictions dashed, one color per class. Filter by text, labels (with labels, labelled empty, not in the labels, with predictions, where labels and model disagree), review state, class, group and tag, and sort by path, number of labels, model mistakes, confidence or size. Hide a label set, hide predictions below a confidence, or turn off **Labels on pictures**.

Select images (click the corner, or Ctrl/Shift-click) to mark them reviewed, flag or exclude them, or tag them all at once. **Select all** selects every image the filters match.

## The image viewer

Click an image to open it full size. Labels can be changed right there:

| Key | |
| --- | --- |
| ← → | Previous and next image (in the Browse order) |
| V | Select: click a label, drag it to move it, drag its handles to resize it |
| B | Draw a box |
| P | Draw an outline: click the points; double-click or Enter to finish |
| H | Pan (or drag the background); the mouse wheel zooms |
| 1–9 | Choose a class (and set the selected label to it) |
| Delete | Delete the selected label |
| A | Accept the selected prediction into the ground truth |
| R | Reviewed, and go to the next image (Shift+R stays) |
| F / X | Flag / exclude (excluded images are left out of versions) |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| 0, +, − | Fit, zoom in, zoom out |
| L | Show or hide confidence on the labels |

Outlines: drag a point to move it, double-click an edge to add one, Alt-click a point to remove it, drag inside to move the whole outline. A mask (RLE) can't be edited point by point; draw an outline to replace it.

The panel shows the image's labels, problems found on it, its size (as the label file says and as stored), file, group, site and location, tags and a note. **Show label record** shows the image's entry in each label file.

Pictures are streamed full size (up to 64 MB); larger files and TIFFs use a 1,024-pixel preview. Files in Nearline, Coldline or Archive storage wait for **Open anyway**, because reading them is charged.

### Videos

A VIAME CSV row that gives a time, or no image, is a frame of the video the CSV is named after: `clip.csv` or `clip_tracks.csv` goes with `clip.mp4`. If there's only one video, it is used. The same object on several rows is a track, and keeps its track id.

kwcoco videos, VIAME CSV rows that give a time, and files named `<video>_<frame>.jpg` are grouped by video, with their labelled frames listed under the picture. Turn on **Settings › Dataset review › Play videos with their labelled frames** to stream the video itself; labels then follow the playing frame (Space plays and pauses, `,` and `.` step a frame). On Linux, video playback needs the GStreamer plugins (`gstreamer1.0-plugins-good`, `-bad` and `gstreamer1.0-libav`). Without it, each frame's labels are shown on a blank picture.

## Issues

Problems found, most serious first: label records with no image, files the catalog lists that are gone, records matching several images, unknown classes, empty boxes, boxes outside the picture, YOLO values outside 0–1, sizes that disagree with the image, labels drawn on unrotated photos, objects labelled twice, tiny boxes, identical files labelled differently, images with no labels, cold storage, rare classes, and classes only in the labels or only in the predictions. Click one to browse the images it touches.

## Map

Sites from the site table, sized by how many images they have and filled in as they're reviewed, and images that carry their own location. Click a site for its details and **Browse these images**; click an image point to open it. Map tiles (OpenStreetMap, Esri satellite or Esri ocean) load from the internet.

## Evaluate

Compare a predictions set with a ground-truth set, the COCO way: **mAP@0.5** and **mAP@0.5:0.95**, and precision, recall and F1 at a confidence threshold, for each class with its precision–recall curve. The **confusion matrix** shows which classes the model mixes up, and what it misses or invents ("background"); click a cell to see those images. Browse can then sort by the most false alarms or misses.

## Versions

Every change is saved as you make it, in the review's own folder on your computer; the original files are never changed. **Save version** writes a label set with your changes as a new file (`labels.v1.json`, `labels.v2.json`, …) in COCO, kwcoco, COCO results, YOLO or VIAME CSV (`tracks.v1.csv`, rows written back with their track ids, times, other species, lengths and attributes), leaving out excluded images if you like. Fields and records JetStream doesn't use are kept as they were.

Each version can be:

- **Saved** anywhere on this computer (a YOLO version is a folder of `.txt` files with `data.yaml`).
- **Uploaded** to a bucket, beside the original label file by default. Uploads never replace a file: if the name is taken, the upload stops.

**Changes** lists every edit (undone ones crossed out). **Export** saves the changes as CSV, a CSV of the images (review state, tags, note, problems and label counts), or an OASIS catalog of the images; the last two follow the filters set in Browse.

One person reviews a dataset at a time: a review lives on the computer it was made on. To hand it on, save a version and share that.
