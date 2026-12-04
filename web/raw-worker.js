import loadLibRaw from './vendor/libraw/libraw.js';

const decoder = loadLibRaw();

self.onmessage = async ({ data: source }) => {
  let raw;
  try {
    const module = await decoder;
    raw = new module.LibRaw();

    const start = performance.now();
    raw.open(new Uint8Array(source), { halfSize: true, useCameraWb: true, outputBps: 8, outputColor: 1 });
    const output = raw.imageData();
    const decodeMs = performance.now() - start;

    const metadata = raw.metadata(false);
    const { width, height, colors, bits, data } = output;
    if (!width || !height || bits !== 8 || ![1, 3].includes(colors) || data.length !== width * height * colors) {
      throw new Error('The decoder produced an unsupported pixel format.');
    }

    // Sample into a bounded canvas so the review cache never holds full sensor images.
    const scale = Math.min(1, 2400 / Math.max(width, height));
    const canvas = new OffscreenCanvas(Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale)));
    const context = canvas.getContext('2d', { alpha: false });
    const preview = context.createImageData(canvas.width, canvas.height);
    for (let y = 0; y < canvas.height; y++) {
      const sourceRow = Math.floor(y * height / canvas.height) * width;
      for (let x = 0; x < canvas.width; x++) {
        const from = (sourceRow + Math.floor(x * width / canvas.width)) * colors;
        const to = (y * canvas.width + x) * 4;
        preview.data[to] = data[from];
        preview.data[to + 1] = data[from + (colors === 3 ? 1 : 0)];
        preview.data[to + 2] = data[from + (colors === 3 ? 2 : 0)];
        preview.data[to + 3] = 255;
      }
    }
    context.putImageData(preview, 0, 0);
    const image = await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.9 });
    const make = metadata.camera_make?.trim() || '';
    const model = metadata.camera_model?.trim() || '';
    const camera = model.toLowerCase().startsWith(`${make.toLowerCase()} `) ? model : [make, model].filter(Boolean).join(' ');
    self.postMessage({ image, decodeMs, camera, width: canvas.width, height: canvas.height });
  } catch (error) {
    self.postMessage({ error: error?.message || 'The RAW decoder could not read this file.' });
  } finally {
    raw?.delete();
  }
};
