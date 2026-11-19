<p align="center">
  <img src="assets/icon-1024.png" alt="ICU icon" width="160">
</p>

<h2 align="center">ICU</h2>

<p align="center">
  <strong>Image Converter Ultra</strong>
</p>

<p align="center">
  A Rust toolkit for inspecting, previewing, and converting images and fonts.
</p>

<p align="center">
  <a href="https://github.com/W-Mai/icu/actions"><img src="https://github.com/W-Mai/icu/actions/workflows/release.yml/badge.svg" alt="CI"></a>
  <a href="https://crates.io/crates/icu_tool"><img src="https://img.shields.io/crates/v/icu_tool?style=flat-square" alt="Crates.io version"></a>
  <a href="https://crates.io/crates/icu_lib"><img src="https://img.shields.io/crates/v/icu_lib?style=flat-square" alt="icu_lib version"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg?style=flat-square" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/rust-1.85%2B-orange.svg?style=flat-square" alt="Rust 1.85+">
</p>

<p align="center">
  <a href="#installation">Installation</a> ·
  <a href="#command-line-interface">CLI</a> ·
  <a href="#viewer">Viewer</a> ·
  <a href="#library">Library</a>
</p>

<p align="center">
  <img src="static/snapshots/snapshot_1.png" alt="ICU image viewer" width="820">
</p>

Image Converter Ultra (ICU) provides a native command-line interface, an `egui` desktop viewer, a WebAssembly viewer, and the reusable [`icu_lib`](icu_lib/) crate.

## Features

- Decode, inspect, preview, and convert common raster image formats.
- Read and write LVGL v8/v9 image data with configurable color format, stride, dithering, and compression.
- Read and write MIRX flat images and inspect MIRX vector, indexed-image, and font chunks.
- Import and export SVG scene data.
- Inspect TTF, OTF, and TTC fonts and individual glyph outlines; WOFF and WOFF2 signatures are recognized for format detection.
- Bake TTF/OTF glyphs into MIRX SDF or grayscale font atlases.
- Merge multiple MIRX font files into one bundle.
- Compare images and glyphs in the desktop and web viewer.
- Generate shell completion scripts for Bash, Zsh, Fish, Elvish, and PowerShell.

## Installation

### Homebrew

```shell
brew install W-Mai/homebrew-cellar/icu_tool
```

Alternatively, add the tap first:

```shell
brew tap W-Mai/homebrew-cellar
brew install icu_tool
```

### Shell installer

```shell
curl -fsSL https://i.to01.icu/install.sh | sh
```

### PowerShell installer

```powershell
powershell -c "irm https://github.com/W-Mai/icu/releases/latest/download/icu_tool-installer.ps1 | iex"
```

### Windows MSI

Download the latest MSI installer from the [releases page](https://github.com/W-Mai/icu/releases/latest).

### Cargo

```shell
cargo install icu_tool
```

The installed executable is named `icu`.

## Command-line interface

Run `icu --help` or `icu <command> --help` for the complete, version-specific option list.

| Command | Purpose |
| --- | --- |
| `icu info <FILE>` | Print detected file metadata as YAML. |
| `icu show [FILES]...` | Open the native viewer. With no files, it opens an empty viewer. |
| `icu convert <INPUTS>... -F <FORMAT>` | Convert files or a directory to another format. |
| `icu encode-frames <INPUT> -O <OUTPUT>` | Encode an animated GIF, APNG, or WebP as a MIRX FRAMES timeline. |
| `icu convert <MODEL.obj> -F mirx` | Slice an OBJ into a layered MIRX sprite. |
| `icu convert <LAYERS.png>... -F mirx --layers` | Pack PNG layers in bottom-to-top order. |
| `icu bake-font <TTF>` | Bake a TTF/OTF font into a MIRX SDF or grayscale atlas. |
| `icu merge-fonts <INPUTS>... -O <OUTPUT>` | Merge MIRX font files into one multi-font bundle. |

Increase log verbosity with `-v`, `-vv`, or `-vvv` before the subcommand.

### Inspect and preview

ICU auto-detects supported input formats by default.

```shell
icu info res/img_0.png
icu show res/img_0.png res/img_0.bin
```

Use `--input-format common` or `--input-format lvgl-v9` only when automatic detection is not appropriate.

### Convert images

Convert one or more files:

```shell
icu convert res/img_0.png res/img_0.jpeg -F webp
```

Convert a directory recursively while preserving its relative directory structure:

```shell
icu convert res -O output -F jpeg -r
```

Important conversion options include:

- `-F, --output-format`: `png`, `apng`, `jpeg`, `bmp`, `gif`, `tiff`, `webp`, `ico`, `pbm`, `pgm`, `ppm`, `pam`, `lvgl`, or `mirx`.
- `-O, --output-folder`: write output under a different directory.
- `-r, --override-output`: replace existing output files.
- `-C, --output-color-format`: select an LVGL or MIRX pixel format.
- `-S, --output-stride-align`: align output rows; the default is `1`.
- `--dither`: set indexed-color quantization from `1` to `30`.
- `--output-compressed-method`: select `none`, `rle`, or LVGL v9 raw-block `lz4` compression.
- `--lvgl-version`: select LVGL `v8` or `v9`; the default is `v9`.
- `--png-mode`: select `rgba`, `rgb`, `preserve`, `indexed1`, `indexed2`, `indexed4`, or `indexed8`; the default is `rgba`.
- `--png-compression`: select `fast`, `balanced`, or `best`; the default is `balanced`.
- `--quality`: set JPEG quality from `1` to `100`; the default is `85`.
- `--background`: set the JPEG alpha-flattening color as `#RRGGBB`; the default is white.
- `--stdout`: write one converted result to standard output.

LVGL output requires an explicit color format:

```shell
icu convert res/img_0.png -O output -F lvgl -C i8 --lvgl-version v9
```

Compress an LVGL v9 image with the raw-block LZ4 format used by LVGL:

```shell
icu convert res/img_0.png -O output -F lvgl -C i8 \
  --lvgl-version v9 --output-compressed-method lz4
```

LZ4 compression is available for LVGL v9. The payload uses an LVGL 12-byte compression header followed by a raw LZ4 block; LZ4 frame files are not used. ICU also decodes LVGL v9 LZ4 images produced by LVGL's image tooling.

MIRX flat-image output accepts `rgb565`, `rgb565-swapped`, `rgb888`, `rgba8888`, `bgra8888`, and `xrgb8888` pixel formats:

```shell
icu convert res/img_0.png -O output -F mirx -C rgba8888
```

MIRX chunk-image output supports native pixel, RLE, LZ4, reversible frequency, and quantized frequency coding. Frequency coding accepts `rgb888`, `rgba8888`, `bgra8888`, and `i8`; quantized output keeps alpha and indexes exact. `--mirx-quality` is valid only with `frequency-quantized` and defaults to 75.

```shell
icu convert res/img_0.png -O output -F mirx -C rgba8888 --mirx-coding frequency-reversible
icu convert res/img_0.png -O output -F mirx -C rgba8888 --mirx-coding frequency-quantized --mirx-quality 75
```

Encode a complete animation timeline while retaining source frame timing:

```shell
icu encode-frames motion.webp -O motion.mirx --format rgba8888 --input-align 64
```

MIRX FRAMES output compares RAW, native pixel, RLE, LZ4, reversible frequency, frame residual, omitted-frame, and sparse-tile representations by their complete stored size. `--quality 1..100` explicitly admits quantized frequency candidates; without it, every selected representation is lossless. `--max-delta-frames` bounds recovery work, `--tile WIDTHxHEIGHT` controls sparse regions, and `--tile none` disables them. `--input-align` aligns encoded DATA addresses independently from the runtime output stride and address requirements.

A zero source-frame duration uses `--default-duration`; positive durations are converted to `--timebase` ticks and remain at least one tick. `--play-count 0` means unbounded repetition.

The Viewer imports animated WebP and exports multi-frame sources or workspace groups as lossless animated WebP. The same pure-Rust path is used on native and WebAssembly builds. CLI `convert` processes WebP inputs as static files, while `encode-frames` preserves an animated timeline.

`--output-category c-array` is reserved by the CLI but is not implemented.

### Bake and merge fonts

Bake an SDF atlas from an inline character set:

```shell
icu bake-font path/to/font.ttf \
  --charset "Hello 世界" \
  --size 32 \
  --bit-depth 8 \
  --min-ppem 16 \
  --max-ppem 64 \
  --format sdf \
  -O output
```

Use `--charset-file <FILE>` to read the character set from a UTF-8 text file. SDF atlases use 8-bit samples; grayscale atlases accept `1`, `2`, `4`, and `8`. `--min-ppem` and `--max-ppem` define the representation's selection range.

Merge multiple baked font files:

```shell
icu merge-fonts output/latin_sdf_32.mirx output/cjk_sdf_32.mirx \
  -O output/fonts.mirx
```

### Shell completion

Add the matching command to the shell startup file.

```shell
# Bash
source <(icu -I bash)

# Zsh
eval "$(icu -I zsh)"

# Fish
icu -I fish | source
```

PowerShell and Elvish are also supported; run `icu -I <shell>` to emit the completion script.

## Viewer

The ICU application includes the [sprite-stack extension](extensions/sprite-stack). It provides model slicing and preview on top of the public MIRX image API.

Open an OBJ to inspect its shape and adjust the slice resolution. Open the exported MIRX to rotate the layered model, spread the layers apart, or inspect the underlying image atlas.

```shell
icu convert car.obj -F mirx --resolution 48 --lod 1,2,4
icu convert base.png body.png roof.png -F mirx --layers
icu convert jet.mirx -F mirx -O baked --lod 1,2 --material-ramps 1-16,17-32,33-48,49-64
icu show car.mirx
```

Model resolution sets the number of cells on the longest axis (1–128, default 32). The importer accepts polygonal OBJ geometry with optional RGB vertex colors in the range 0–1. Uncolored vertices use neutral gray. MTL materials and texture maps are not baked. Closed components have a filled interior and open surfaces retain their shell.

With `--layers`, the first PNG supplies the output name. Use `-O` to select its directory and `-r` to replace an existing file. Multiple images supplied without `--layers` each produce their own output. PNG slices share one canvas and use fully opaque or fully transparent pixels. A transparent layer retains its height. The viewer accepts RGBA8888 and indexed MIRX atlases with binary transparency. The optional sprite descriptor stores the ordered layer rectangles, pivot and spacing.

`--lod 1,2,4` stores additional sparse slices at the requested sampling steps. Each step samples the original layers. By default the most frequent opaque color wins each block, resolving ties in scan order. Indexed materials can specify ordered palette intervals with `--material-ramps`. Baking an existing sprite preserves its image, palette and metadata. In `icu show`, select a level or enable automatic selection by projected pixel size to compare the stack or exploded view, or edit the steps and material ramps under **Bake detail levels** before exporting.

The viewer is implemented with `egui`/`eframe` and runs as a native application or in a browser. It supports drag-and-drop and file selection, raster and animated-image preview, image diffing, MIRX scene inspection, indexed-image inspection, font atlas and glyph-grid views, glyph outline inspection, and font comparison.

Open the native viewer with:

```shell
icu show
```

The WebAssembly build starts the same viewer without the native CLI layer.

Viewer export uses two explicit actions:

- `Convert` exports the selected logical source to one file. Native builds show an editable save-file dialog; WebAssembly starts one browser download.
- `Convert All` expands selected entries, Groups, and animation frames. Native builds write into a selected output directory; WebAssembly downloads one ZIP archive while preserving relative paths.

Native file and folder inputs are recursively enumerated in stable path order. WebAssembly supports multi-file and directory selection, preserves browser-provided relative paths, and recursively reads dropped directories when the browser exposes a directory-entry or file-system-handle API. APNG output is available only for multi-frame sources; a static source is rejected instead of producing a still PNG with an `.apng` suffix.

## Build from source

The repository pins its Rust toolchain in [`rust-toolchain.toml`](rust-toolchain.toml).

```shell
git clone https://github.com/W-Mai/icu.git
cd icu
cargo build --release
```

The native executable is written to `target/release/icu` on Unix-like systems or `target/release/icu.exe` on Windows.

### WebAssembly

Install the target and [Trunk](https://trunkrs.dev/), then build the web application:

```shell
rustup target add wasm32-unknown-unknown
cargo install trunk
trunk build --release
```

Use `trunk serve` for local development.

## Library

Add the reusable library crate with:

```shell
cargo add icu_lib
```

The library converts external formats through the shared `MiData` model:

```text
input bytes -> EnDecoder::decode -> MiData -> EnDecoder::encode -> output bytes
```

`MiData` represents RGBA images, grayscale images, vector scenes, fonts, and indexed images. Animation timelines use `endecoder::common::animation`; MIRX FRAMES authoring uses `endecoder::mirui::frames`. Format-specific implementations live under [`icu_lib/src/endecoder`](icu_lib/src/endecoder), while [`icu_lib/src/midata`](icu_lib/src/midata) defines the static intermediate model. See [`icu_lib/README.md`](icu_lib/README.md) for library examples.

## Repository layout

```text
src/                    Native CLI and egui/eframe viewer
icu_lib/                Reusable encoders, decoders, and intermediate data
locales/                English and Simplified Chinese UI translations
assets/                 Fonts and web assets
res/                    Sample conversion inputs
.github/workflows/      Release, website, and WebAssembly automation
```

Development conventions and the required quality gate are documented in [`CONTRIBUTING.md`](CONTRIBUTING.md).

## License

ICU is available under the [MIT License](LICENSE).
