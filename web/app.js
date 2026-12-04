'use strict';

const byId = (id) => document.getElementById(id);
const storageKey = 'stillroom-web-reviews-v1';
const rawExtensions = '3fr ari arw bay cap cr2 cr3 crw dcs dcr dng drf eip erf fff gpr iiq k25 kdc mdc mef mos mrw nef nrw orf pef ptx pxn raf raw rwl rw2 rwz sr2 srf srw x3f'.split(' ');
const rawSamples = [
  ['Canon EOS 350D', 'canon-eos-350d.cr2', 10586467],
  ['Nikon D70s', 'nikon-d70s.nef', 5193213],
  ['Sony α7S II', 'sony-a7s-ii.arw', 13271040],
  ['Fujifilm FinePix X10', 'fujifilm-x10.raf', 19768592],
  ['Panasonic Lumix LX7', 'panasonic-lx7.rw2', 9702912],
].map(([title, name, size]) => ({
  id: `raw-sample:${name}`, title, name, size,
  format: name.split('.').pop().toUpperCase(),
  sampleUrl: `assets/raw/${name}`, raw: true,
}));
const samples = [
  ['last-light', 'Last Light', 'Sunset over sea stacks and a rugged coastal headland'],
  ['fern-trail', 'Fern Trail', 'Mossy evergreen forest with ferns and filtered light'],
  ['basalt-swell', 'Basalt Swell', 'Turquoise waves breaking against a basalt cliff'],
  ['low-tide', 'Low Tide', 'A walker on a reflective beach under a stormy sky'],
].map(([name, title, alt]) => ({
  id: `sample:${name}`,
  url: `assets/${name}.jpg`,
  name: `${name}.jpg`,
  title,
  alt,
  format: 'JPEG',
  width: 768,
  height: 512,
}));

let reviews = new Map();
try {
  reviews = new Map(JSON.parse(localStorage.getItem(storageKey) || '[]'));
} catch {
  byId('review-storage').textContent = 'Saved reviews could not be read';
}

let photos = samples;
let selected = samples[0];
let visible = [];
let importRun = 0;
let actualSize = false;
let rawJob = null;
const rawPreviewCache = new Set();

const list = byId('collection-list');
const filter = byId('filter');
const stage = byId('stage');
const preview = byId('preview-image');
const shortcuts = byId('shortcuts');
const stars = [...byId('stars').querySelectorAll('button')];
const emptyReview = Object.freeze({ rating: 0, picked: false, rejected: false });
const reviewFor = (photo) => reviews.get(photo.id) || emptyReview;
const formatTime = (ms) => ms < 1000 ? `${ms.toFixed(1)} ms` : `${(ms / 1000).toFixed(2)} s`;
const formatSize = (bytes) => `${(bytes / 1e6).toFixed(1)} MB`;

const matches = {
  all: () => true,
  unrated: (review) => !review.rating && !review.rejected,
  rated: (review) => review.rating > 0,
  picked: (review) => review.picked,
  rejected: (review) => review.rejected,
};

function setZoom(zoom) {
  actualSize = zoom;
  stage.classList.toggle('actual', zoom);
  stage.scrollTo(0, 0);
  byId('zoom-fit').setAttribute('aria-pressed', String(!zoom));
  byId('zoom-actual').setAttribute('aria-pressed', String(zoom));
}

function renderDetails() {
  const index = visible.indexOf(selected);
  const hasImage = Boolean(selected?.url);
  byId('image-position').textContent = `${index + 1} / ${visible.length}`;
  byId('previous').disabled = index <= 0;
  byId('next').disabled = index < 0 || index === visible.length - 1;
  const message = byId('empty-viewer');
  message.hidden = hasImage;
  message.textContent = !selected ? 'No photos match this filter.' : selected.error || 'Developing RAW preview…';
  byId('empty-details').hidden = Boolean(selected);
  byId('inspector-body').hidden = !selected;
  byId('zoom-fit').disabled = !hasImage;
  byId('zoom-actual').disabled = !hasImage;
  preview.hidden = !hasImage;

  if (!hasImage) preview.removeAttribute('src');
  if (!selected) return;

  if (hasImage && preview.getAttribute('src') !== selected.url) {
    preview.width = selected.width;
    preview.height = selected.height;
    preview.alt = selected.alt || selected.name;
    preview.src = selected.url;
    stage.scrollTo(0, 0);
  }

  const review = reviewFor(selected);
  byId('image-kind').textContent = selected.raw ? 'Camera RAW' : photos === samples ? 'Sample photo' : 'Local photo';
  byId('image-title').textContent = selected.title;
  byId('image-filename').textContent = selected.name;
  byId('image-dimensions').textContent = hasImage ? `${selected.width} × ${selected.height}` : '—';
  byId('image-format').textContent = selected.format;
  byId('image-source').textContent = selected.raw ? (selected.sampleUrl ? 'RAW sample' : 'Local RAW file') : photos === samples ? 'Sample collection' : 'Local file';
  byId('raw-camera-row').hidden = !selected.raw;
  byId('raw-time-row').hidden = !selected.raw;
  byId('raw-actions').hidden = !selected.raw;
  byId('raw-camera').textContent = selected.camera || (selected.sampleUrl ? selected.title : '—');
  const processing = rawJob?.photo === selected;
  byId('raw-time').textContent = processing ? 'Running…' : selected.error ? 'Unavailable' : selected.decodeMs == null ? '—' : formatTime(selected.decodeMs);
  const retry = byId('reprocess-raw');
  retry.disabled = processing;
  retry.textContent = selected.decodeMs == null ? 'Process RAW' : 'Run again';
  byId('rating-status').textContent = review.rating ? `${review.rating} / 5` : 'Unrated';
  byId('pick').setAttribute('aria-pressed', String(review.picked));
  byId('reject').setAttribute('aria-pressed', String(review.rejected));

  for (const star of stars) {
    const rating = Number(star.dataset.rating);
    star.setAttribute('aria-pressed', String(rating === review.rating));
    star.classList.toggle('filled', rating <= review.rating);
  }
}

function selectPhoto(photo, reveal = false) {
  list.querySelector('[aria-current="true"]')?.removeAttribute('aria-current');
  selected = photo;
  const row = list.children[visible.indexOf(photo)]?.firstElementChild;
  row?.setAttribute('aria-current', 'true');
  if (row && reveal) row.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  if (rawJob && rawJob.photo !== photo) stopRawJob();
  if (photo?.raw && !photo.url && !photo.error && !rawJob) void processRaw(photo);
  renderDetails();
}

function navigate(offset) {
  const destination = visible[visible.indexOf(selected) + offset];
  if (destination) selectPhoto(destination, true);
}

function photoRow(photo) {
  const item = document.createElement('li');
  const button = document.createElement('button');
  const thumbnail = document.createElement(photo.url ? 'img' : 'span');
  const text = document.createElement('span');
  const name = document.createElement('span');
  const filename = document.createElement('span');
  const mark = document.createElement('span');
  const review = reviewFor(photo);

  button.type = 'button';
  button.className = 'photo-row';
  button.title = photo.name;
  button.addEventListener('click', () => selectPhoto(photo));
  if (photo.url) {
    thumbnail.alt = '';
    thumbnail.loading = 'lazy';
    thumbnail.src = photo.url;
  } else {
    thumbnail.className = 'raw-placeholder';
    thumbnail.textContent = photo.format;
    thumbnail.setAttribute('aria-hidden', 'true');
  }
  text.className = 'row-text';
  name.className = 'row-name';
  name.textContent = photo.title;
  filename.className = 'row-filename';
  filename.textContent = photo.raw ? `${photo.format} · ${formatSize(photo.size)}` : photo.name;
  mark.className = 'row-rating';
  const marks = [];
  if (review.picked) marks.push(['✓', 'Picked']);
  if (review.rejected) marks.push(['×', 'Rejected']);
  if (review.rating) marks.push([`★${review.rating}`, `${review.rating} stars`]);
  if (photo.decodeMs != null && !marks.length) marks.push([formatTime(photo.decodeMs), 'Processing time']);
  mark.textContent = marks.map(([symbol]) => symbol).join(' ');
  mark.setAttribute('aria-label', marks.map(([, label]) => label).join(', '));
  text.append(name, filename);
  button.append(thumbnail, text, mark);
  item.append(button);
  return item;
}

function renderCollection() {
  const previousIndex = Math.max(0, visible.indexOf(selected));
  const focusedRow = list.contains(document.activeElement);
  visible = photos.filter((photo) => matches[filter.value](reviewFor(photo)));
  if (!visible.includes(selected)) {
    selected = visible[Math.min(previousIndex, visible.length - 1)] || null;
  }

  const scrollLeft = list.scrollLeft;
  const scrollTop = list.scrollTop;
  const rows = document.createDocumentFragment();
  for (const photo of visible) rows.append(photoRow(photo));
  list.replaceChildren(rows);
  list.scrollTo(scrollLeft, scrollTop);
  byId('photo-total').textContent = photos.length;
  byId('collection-summary').textContent = `${visible.length} of ${photos.length} photos`;
  selectPhoto(selected, focusedRow);
  if (focusedRow) (list.querySelector('[aria-current="true"]') || filter).focus();
}

function showStatus(message) {
  const status = byId('import-status');
  status.textContent = message;
  status.hidden = !message;
}

function setCollection(nextPhotos, name) {
  stopRawJob();
  if (photos !== samples && photos !== rawSamples) {
    for (const photo of photos) {
      if (photo.url) URL.revokeObjectURL(photo.url);
      rawPreviewCache.delete(photo);
    }
  }
  photos = nextPhotos;
  selected = photos[0];
  filter.value = 'all';
  setZoom(false);

  const usingSamples = photos === samples;
  const usingRawSamples = photos === rawSamples;
  const title = byId('collection-title');
  title.textContent = name;
  if (usingSamples) {
    const accent = document.createElement('span');
    accent.textContent = 'Northwest';
    title.replaceChildren('Pacific ', accent);
  }
  byId('collection-type').textContent = usingSamples || usingRawSamples ? 'Sample collection' : 'Your collection';
  byId('collection-description').textContent = usingSamples
    ? 'Review your own RAW photos or compare processing times across camera brands.'
    : usingRawSamples ? 'Choose a camera to develop its RAW file and measure processing time.'
    : 'Rate and flag the photos in this collection.';
  byId('show-samples').hidden = usingSamples;
  byId('show-raw-samples').disabled = usingRawSamples;
  byId('raw-credits').hidden = !usingRawSamples;
  renderCollection();
  list.scrollTo(0, 0);
}

function updateReview(action, rating) {
  if (!selected) return;
  const review = { ...reviewFor(selected) };
  if (action === 'rate') {
    review.rating = review.rating === rating ? 0 : rating;
    review.rejected = false;
  } else if (action === 'pick') {
    review.picked = !review.picked;
  } else if (action === 'reject') {
    review.rejected = !review.rejected;
    if (review.rejected) review.rating = 0;
  }

  if (review.rating || review.picked || review.rejected) reviews.set(selected.id, review);
  else reviews.delete(selected.id);

  try {
    localStorage.setItem(storageKey, JSON.stringify([...reviews]));
    byId('review-storage').textContent = 'Reviews saved on this device';
  } catch {
    byId('review-storage').textContent = 'Reviews available for this session only';
  }
  renderCollection();
}

const imageExtensions = /\.(jpe?g|png|webp|avif|gif|bmp|ico)$/i;
const extension = (name) => /\.([^.]+)$/.exec(name)?.[1].toLowerCase() || '';

function stopRawJob() {
  rawJob?.abort();
  rawJob = null;
}

function decodeRaw(buffer, signal) {
  return new Promise((resolve, reject) => {
    const worker = new Worker('raw-worker.js', { type: 'module' });
    const finish = (error, result) => {
      clearTimeout(timeout);
      signal.removeEventListener('abort', cancel);
      worker.terminate();
      if (error) reject(error);
      else resolve(result);
    };
    const cancel = () => finish(signal.reason);
    const timeout = setTimeout(() => finish(new Error('RAW processing took too long. Try a smaller RAW file.')), 90000);
    signal.addEventListener('abort', cancel, { once: true });
    worker.onmessage = ({ data }) => finish(data.error ? new Error(data.error) : null, data);
    worker.onerror = () => finish(new Error('The browser could not start or run the RAW decoder.'));
    try {
      worker.postMessage(buffer, [buffer]);
    } catch (error) {
      finish(error);
    }
  });
}

async function processRaw(photo) {
  stopRawJob();
  const job = new AbortController();
  job.photo = photo;
  rawJob = job;
  delete photo.error;
  renderDetails();

  try {
    if (!crossOriginIsolated || typeof OffscreenCanvas === 'undefined') {
      throw new Error(location.protocol === 'file:'
        ? 'Start the local preview with python web/serve.py to open RAW files.'
        : 'RAW processing needs a browser with WebAssembly workers and a cross-origin isolated page.');
    }
    if (photo.size > 256 * 1024 * 1024) throw new Error('Choose a RAW file under 256 MiB.');
    const source = photo.file || await fetch(photo.sampleUrl, { signal: job.signal });
    if (photo.sampleUrl && !source.ok) throw new Error('The RAW sample could not be downloaded.');
    const buffer = await source.arrayBuffer();
    job.signal.throwIfAborted();
    const { image, ...details } = await decodeRaw(buffer, job.signal);
    job.signal.throwIfAborted();
    if (photo.url) URL.revokeObjectURL(photo.url);
    Object.assign(photo, details, { url: URL.createObjectURL(image) });
    rawPreviewCache.delete(photo);
    rawPreviewCache.add(photo);
    if (rawPreviewCache.size > 8) {
      const oldest = rawPreviewCache.values().next().value;
      URL.revokeObjectURL(oldest.url);
      delete oldest.url;
      rawPreviewCache.delete(oldest);
    }
  } catch (error) {
    if (job.signal.aborted) return;
    photo.error = error.message || 'This RAW file could not be developed.';
  } finally {
    if (rawJob === job) {
      rawJob = null;
      renderCollection();
    }
  }
}

async function readPhoto(file) {
  const path = file.webkitRelativePath || file.name;
  const ext = extension(file.name);
  const photo = { id: JSON.stringify([path, file.size, file.lastModified]), name: path, title: file.name, format: ext === 'jpg' ? 'JPEG' : ext.toUpperCase() || 'Image' };
  if (rawExtensions.includes(ext)) return { ...photo, raw: true, file, size: file.size };
  const url = URL.createObjectURL(file);
  const image = new Image();
  image.src = url;
  try {
    await image.decode();
  } catch {
    URL.revokeObjectURL(url);
    return null;
  }
  return { ...photo, url, width: image.naturalWidth, height: image.naturalHeight };
}

async function openFiles(files) {
  if (!files.length) return;
  const thisRun = ++importRun;
  showStatus('Opening photos…');
  const compatible = files.filter((file) => file.type.startsWith('image/') || imageExtensions.test(file.name) || rawExtensions.includes(extension(file.name)));
  compatible.sort((a, b) => (a.webkitRelativePath || a.name).localeCompare(b.webkitRelativePath || b.name, undefined, { numeric: true }));
  const imported = [];

  // Limit simultaneous decodes when a folder contains large images.
  for (let offset = 0; offset < compatible.length && thisRun === importRun; offset += 4) {
    const batch = await Promise.all(compatible.slice(offset, offset + 4).map(readPhoto));
    imported.push(...batch.filter(Boolean));
  }

  if (thisRun !== importRun) {
    for (const photo of imported) if (photo.url) URL.revokeObjectURL(photo.url);
    return;
  }
  if (!imported.length) {
    showStatus('No readable photos found. Try a camera RAW file, JPEG, PNG, or WebP.');
    return;
  }
  const folderName = files[0].webkitRelativePath.split('/')[0];
  setCollection(imported, folderName || 'Local photos');
  const skipped = files.length - imported.length;
  showStatus(skipped ? `Opened ${imported.length} photos. Skipped ${skipped} unreadable or unsupported files.` : '');
}

function connectPicker(buttonId, inputId) {
  const input = byId(inputId);
  byId(buttonId).addEventListener('click', () => input.click());
  input.addEventListener('change', () => {
    void openFiles([...input.files]);
    input.value = '';
  });
}

byId('photos-input').accept = ['image/*', ...rawExtensions.map((ext) => `.${ext}`)].join(',');
connectPicker('open-photos', 'photos-input');
connectPicker('open-folder', 'folder-input');
byId('show-raw-samples').addEventListener('click', () => {
  importRun++;
  setCollection(rawSamples, 'RAW camera samples');
  showStatus('');
  filter.focus();
});
byId('reprocess-raw').addEventListener('click', () => {
  if (selected?.raw) void processRaw(selected);
});
byId('show-samples').addEventListener('click', () => {
  importRun++;
  setCollection(samples, 'Pacific Northwest');
  showStatus('');
  filter.focus();
});
byId('previous').addEventListener('click', () => navigate(-1));
byId('next').addEventListener('click', () => navigate(1));
byId('zoom-fit').addEventListener('click', () => setZoom(false));
byId('zoom-actual').addEventListener('click', () => setZoom(true));
byId('show-shortcuts').addEventListener('click', () => shortcuts.showModal());
byId('pick').addEventListener('click', () => updateReview('pick'));
byId('reject').addEventListener('click', () => updateReview('reject'));
filter.addEventListener('change', renderCollection);
for (const star of stars) {
  star.addEventListener('click', () => updateReview('rate', Number(star.dataset.rating)));
}

document.addEventListener('keydown', (event) => {
  if (shortcuts.open || event.altKey || event.ctrlKey || event.metaKey || event.target.matches('select, input, textarea, [contenteditable]')) return;
  const key = event.key.toLowerCase();
  if (key === 'arrowleft' || key === 'arrowright') {
    if (actualSize && stage.contains(document.activeElement)) return;
    event.preventDefault();
    navigate(key === 'arrowleft' ? -1 : 1);
    return;
  }
  if (event.repeat) return;
  if (/^[0-5]$/.test(key)) updateReview('rate', Number(key));
  if (key === 'p') updateReview('pick');
  if (key === 'x') updateReview('reject');
  if (key === '?') shortcuts.showModal();
});

setCollection(samples, 'Pacific Northwest');
