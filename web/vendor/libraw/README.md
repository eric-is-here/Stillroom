# Browser RAW decoder

`libraw.js`, its source map, and `libraw.wasm` are unmodified files from [`libraw-wasm@1.6.0`](https://www.npmjs.com/package/libraw-wasm/v/1.6.0). The package declares ISC for its wrapper.

- [Corresponding wrapper source and build scripts](https://github.com/ybouane/LibRaw-Wasm/tree/v1.6.0)
- [LibRaw 0.22.1 source](https://github.com/LibRaw/LibRaw/tree/0.22.1) and [LGPL 2.1 text](LibRaw-LGPL-2.1.txt)
- [Little CMS 2.19.1 source](https://github.com/mm2/Little-CMS/tree/lcms2.19.1) and [MIT license](Little-CMS-MIT.txt)
- [Emscripten 5.0.7 source and ports](https://github.com/emscripten-core/emscripten/tree/5.0.7) and [Independent JPEG Group notice](libjpeg-IJG.txt)

Stillroom loads the module in `web/raw-worker.js`. Replacing the vendored JavaScript and WASM with builds from the corresponding sources requires no change to the web application when they expose the same LibRaw bindings.
