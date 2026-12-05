# Stillroom Photo Reviewer

A native Rust desktop app for reviewing camera RAW files and ordinary photos. The interface uses egui/eframe. Rawler handles most RAW decoding and development to sRGB; LightCraft’s `craft-raw` handles Sony ARW6 decoding and embedded JPEG extraction. The `image` crate handles JPEG, PNG, TIFF, WebP, BMP, GIF, and PPM.

## Web preview

Try the [public web preview on GitHub Pages](https://eric-is-here.github.io/Stillroom/).

From the repository root, run `python web/serve.py` and open [the local preview](http://127.0.0.1:8000/). Choose **Open photos or RAW** or **Open folder** to review your own files. The browser processes the photos on your device and saves ratings locally when browser storage is available.

Choose **Try RAW samples** to compare files from Canon, Nikon, Sony, Fujifilm, and Panasonic. Each sample downloads when selected. **Run again** repeats half-size RAW sensor development. The timer measures opening the in-memory RAW and producing RGB pixels with the browser’s LibRaw WebAssembly decoder. It excludes file reads, downloads, decoder startup, and preview rendering. It measures the browser workflow. The desktop app uses its own Rust decoders.

The web decoder accepts files up to 256 MiB. Support varies by camera model and compression mode. On GitHub Pages, a same-origin service worker provides the isolation headers needed by the decoder’s worker threads. The browser may reload the page once when the worker first takes control. The local server sets these headers directly. See the [sample credits](web/assets/raw/README.md) and [decoder sources and licenses](web/vendor/libraw/README.md).

## Build and run

Install stable Rust 1.95 or newer. On Windows, install the Visual Studio C++ Build Tools with the Windows SDK, then run:

```powershell
cargo run --release
```

On Windows, `./build.ps1` also finds a standard Rust toolchain and configures the installed C++ linker and Windows SDK for the current process. Use `./build.ps1 test`, `./build.ps1 check`, or `./build.ps1 build` for validation and compilation.

The executable is `target/release/stillroom.exe` on Windows. `cargo build --release` builds without opening the app. Dependencies are pinned in Cargo.lock.

Choose **Open folder** to scan a folder and its subfolders. Thumbnails load in the Collection sidebar as rows come into view. **Fast review** is the default: it shows a camera-rendered embedded image without waiting for sensor development. It maps RAW files without preloading their sensor data and reads only the embedded preview for supported formats. After the current photo loads, the app preloads the next photo in the active filter. Up to eight previews are cached in memory, with a maximum display size of 2400 pixels on the longest side. For a sensor-developed view, select **RAW sensor** in Details; the mode stays selected as you navigate.

The main canvas scales previews to fit the available space while preserving the photo's aspect ratio. A thumbnail-only fallback will appear larger but retains the detail of the embedded thumbnail.

## Review controls

- Left / right arrow: previous / next photo in the active filter.
- 1–5: toggle a star rating; 0 clears it.
- P: toggle pick.
- X: toggle reject; rejecting clears the rating.
- Filters: all, unrated, rated, rejected.

Reviews are saved automatically in `%LOCALAPPDATA%/Stillroom/reviews.json` on Windows, `$XDG_DATA_HOME/Stillroom/reviews.json` on Linux, or `$HOME/.local/share/Stillroom/reviews.json` as a fallback. Original photos are read only. Review identities include the full file path, size, and modification time, so moving or changing a file gives it a new review identity. Browser ratings from the earlier prototype are not migrated.

## RAW compatibility

**Sony A7 V (ILCE-7M5):** Verified sensor decoding on six public 14-bit samples: Compressed, Compressed HQ, and Lossless Compressed in both full-frame and APS-C modes. Rawler 0.8 recognizes ARW6 (TIFF compression 32766) but does not implement its decompressor. [LightCraft’s ARW6 notes](https://github.com/storytold/lightcraft/blob/746a147bee129851ff7a801e670c92366dd974bb/docs/arw6-compression.md) describe its pure-Rust LLVC wavelet decoder; Stillroom uses that implementation through `craft-raw` for Compressed and Compressed HQ. Lossless Compressed still uses Rawler.

Rawler supports many Sony, Canon, Nikon, Fujifilm, Panasonic, Olympus/OM System, Pentax, Leica, and other camera formats, but file extensions do not guarantee support for every model, bit depth, or compression mode. When the fast path cannot find a readable review-sized JPEG, it falls back to the existing sensor decoder and then any available embedded image, even a thumbnail. Details identifies the image actually shown: **RAW sensor · sRGB**, **Embedded preview**, or **Full image**. Embedded dimensions refer to the camera preview, not the sensor. Files without usable sensor data or a readable embedded preview cannot be opened. HEIC/HEIF/AVIF and RAW video are not supported by this build.

For supported Bayer DNG files with only a small embedded thumbnail, Stillroom can create a **Reduced RAW sensor preview** using the file's color metadata. This is a quick, reduced-resolution rendering, and may differ from the camera's rendering. The Phase One IQ4 sample uses this fallback in both preview modes.

The viewer is intended for culling, not color-critical editing: it uses a basic sRGB preview without display ICC color management, HDR rendering, or full-resolution zoom.

The desktop app decodes RAW files on the CPU. OpenGL is used to display the decoded image, not to decode sensor data. Rawler parallelizes parts of CPU sensor development; GPU decoding would require a separate format-specific implementation and is unlikely to speed up embedded-preview loading or compressed-data parsing.

To time the browsing path on your own files, run `cargo run --release -- --inspect-review "C:\Photos\sample.ARW"`. Use `--inspect` instead for the sensor-first path. Both print dimensions, camera, actual source and `decode_ms` as JSON. The timing excludes folder scans, window startup and display. A failure returns a nonzero exit code.

## Checks

```powershell
cargo test --locked
cargo check --locked
```

For the opt-in A7 V regression test, download the CC0 samples from [raw.pixls.us](https://raw.pixls.us/) and save them in one folder:

| Sample ID | Filename |
| --- | --- |
| 8847 | `a7v-compressed.arw` |
| 8846 | `a7v-compressed-hq.arw` |
| 8850 | `a7v-apsc-compressed.arw` |
| 8849 | `a7v-apsc-hq.arw` |
| 8845 | `a7v-lossless.arw` |
| 8848 | `a7v-apsc-lossless.arw` |

```powershell
$env:STILLROOM_RAW_SAMPLES = 'C:\Photos\A7V-Samples'
cargo test --locked --release sony_a7v_compression_modes_decode_sensor_pixels -- --ignored
```

Rawler is licensed under LGPL-2.1; `craft-raw` is licensed under MIT or Apache-2.0. Review dependency licenses before distributing binaries. The desktop regression test uses separately downloaded camera samples.
