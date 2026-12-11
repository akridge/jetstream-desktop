import { test } from 'node:test';
import assert from 'node:assert/strict';
import { apply, boxToSet, compose, dragBox, frame, inRing, invert, mapBox, mediaUrl, nearestEdge, orientMatrix, ringBounds, setFromPath, splitGs, tidy, toGs, uprightSize } from './review.js';

const close = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 1e-9);

test('orientation matrices turn stored pixels upright', () => {
  // A 40×30 photo the camera turned 90° clockwise (orientation 6) shows as 30×40.
  const m = orientMatrix(6, 40, 30);
  // The stored top-left corner ends up top-right; the stored top-right ends up bottom-right.
  assert.deepEqual(apply(m, 0, 0), [30, 0]);
  assert.deepEqual(apply(m, 40, 0), [30, 40]);
  for (const o of [1, 2, 3, 4, 5, 6, 7, 8]) {
    const mm = orientMatrix(o, 40, 30);
    const back = apply(invert(mm), ...apply(mm, 7, 11));
    assert.ok(close(back, [7, 11]), `orientation ${o}`);
    // Every corner lands inside the shown picture.
    const [w, h] = o >= 5 ? [30, 40] : [40, 30];
    for (const [x, y] of [[0, 0], [40, 0], [0, 30], [40, 30]]) {
      const [X, Y] = apply(mm, x, y);
      assert.ok(X >= -1e-9 && X <= w + 1e-9 && Y >= -1e-9 && Y <= h + 1e-9, `orientation ${o} corner ${x},${y}`);
    }
  }
  assert.ok(close(compose(invert(m), m), [1, 0, 0, 1, 0, 0]));
});

test('frames for each kind of label', () => {
  const turned = { probe: { width: 40, height: 30, orientation: 6 }, width: 40, height: 30 };
  assert.deepEqual(uprightSize(turned), [30, 40]);
  // Auto: the label file's size is the stored size, so the labels are on the stored pixels.
  const f = frame(turned, { units: 'pixels', label_space: 'auto' });
  assert.equal(f.raw, true);
  assert.deepEqual(mapBox(f.matrix, [0, 0, 10, 5]), [25, 0, 5, 10]);
  // Upright on purpose.
  assert.equal(frame(turned, { units: 'pixels', label_space: 'upright' }).raw, false);
  // YOLO on an upright picture: 0–1 times the shown size.
  const plain = { probe: { width: 200, height: 100, orientation: 1 } };
  const y = frame(plain, { units: 'normalized' });
  assert.deepEqual(mapBox(y.matrix, [0.25, 0.5, 0.5, 0.25]), [50, 50, 100, 25]);
  // Pixel labels made on a half-size copy are fitted to the picture.
  const half = { probe: { width: 200, height: 100, orientation: 1 }, width: 100, height: 50 };
  assert.deepEqual(mapBox(frame(half, { units: 'pixels' }).matrix, [10, 10, 10, 10]), [20, 20, 20, 20]);
  // No size anywhere: pixel labels can't be placed until the viewer loads the picture.
  assert.equal(frame({}, { units: 'pixels' }), null);
  assert.deepEqual(frame({}, { units: 'pixels' }, [64, 48]).size, [64, 48]);
});

test('editing in shown pixels comes back in label units', () => {
  const turned = { probe: { width: 40, height: 30, orientation: 6 }, width: 40, height: 30 };
  const f = frame(turned, { units: 'pixels', label_space: 'raw' });
  const stored = [3, 4, 10, 6];
  const shown = mapBox(f.matrix, stored);
  assert.ok(close(boxToSet(f, shown), stored));
  // Clamped to the picture.
  assert.deepEqual(boxToSet(frame({ width: 100, height: 100 }, { units: 'pixels' }), [-10, 90, 30, 30]), [0, 90, 20, 10]);
  const yolo = frame({ probe: { width: 200, height: 100, orientation: 1 } }, { units: 'normalized' });
  assert.deepEqual(tidy(boxToSet(yolo, [50, 50, 100, 25]), 'normalized'), [0.25, 0.5, 0.5, 0.25]);
});

test('box handles and outline helpers', () => {
  assert.deepEqual(dragBox([10, 10, 20, 20], 'se', 5, -5), [10, 10, 25, 15]);
  assert.deepEqual(dragBox([10, 10, 20, 20], 'w', 20, 0), [30, 10, 0, 20]);
  assert.deepEqual(dragBox([10, 10, 20, 20], 'w', 40, 0), [30, 10, 20, 20]);
  assert.deepEqual(dragBox([10, 10, 20, 20], 'move', 1, 2), [11, 12, 20, 20]);
  const square = [0, 0, 10, 0, 10, 10, 0, 10];
  assert.ok(inRing(square, 5, 5));
  assert.ok(!inRing(square, 15, 5));
  assert.deepEqual(ringBounds([square]), [0, 0, 10, 10]);
  const e = nearestEdge(square, 5, -2);
  assert.equal(e.index, 0);
  assert.deepEqual([e.x, e.y, e.dist], [5, 0, 2]);
});

test('paths, media URLs and new label sets', () => {
  assert.deepEqual(splitGs('gs://b/x/y.json'), { bucket: 'b', path: 'x/y.json' });
  assert.equal(splitGs('/tmp/x'), null);
  const url = mediaUrl('jsmedia://localhost/', { bucket: 'b', path: 'survey/a b.mp4', size: 10, generation: '7', storage_class: 'COLDLINE' }, { allowCold: true });
  assert.equal(url, 'jsmedia://localhost/b/survey%2Fa%20b.mp4?size=10&gen=7&sc=COLDLINE&cold=1');
  assert.deepEqual(setFromPath('gs://b/ann/instances_val.json', { format: 'coco' }), { name: 'instances_val', role: 'ground_truth', path: 'gs://b/ann/instances_val.json', format: 'coco', label_space: 'auto' });
  const preds = setFromPath('/runs/detect/predictions.json', { format: 'coco_results' });
  assert.equal(preds.role, 'predictions');
  assert.equal(setFromPath('C:\\data\\train.kwcoco.json', { format: 'unknown' }).format, null);
  assert.equal(setFromPath('C:\\data\\train.kwcoco.json', null).name, 'train');
  // VIAME CSV: a model's boxes (scores below 1) are predictions whatever the file is called.
  const dive = setFromPath('gs://b/dive/annotations/clip_tracks.csv', { format: 'viame_csv', predictions: true });
  assert.deepEqual([dive.name, dive.role, dive.format], ['clip_tracks', 'predictions', 'viame_csv']);
  assert.equal(setFromPath('gs://b/dive/clip.csv', { format: 'viame_csv' }).role, 'ground_truth');
});

test('bucket links people paste become gs:// paths', () => {
  assert.equal(toGs(' gs://b/survey/ '), 'gs://b/survey/');
  assert.equal(toGs('https://console.cloud.google.com/storage/browser/b/survey/site%201?project=p'), 'gs://b/survey/site 1');
  assert.equal(toGs('https://console.cloud.google.com/storage/browser/_details/b/lists/images.json;tab=live_object'), 'gs://b/lists/images.json');
  assert.equal(toGs('https://storage.googleapis.com/b/a/1.jpg'), 'gs://b/a/1.jpg');
  assert.equal(toGs('https://storage.cloud.google.com/b/a/1.jpg?authuser=0'), 'gs://b/a/1.jpg');
  assert.equal(toGs('C:\\data\\labels.json'), null);
  assert.equal(toGs('b/survey/'), null);
});
