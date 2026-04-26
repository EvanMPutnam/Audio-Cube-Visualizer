# audio-vis-blocks

A Rust audio visualizer that turns a WAV file into a rotating 3D field of blocks.

![Visualizer screenshot](images/image.png)

The app:

- Loads a mono or multi-channel WAV file
- Mixes audio to mono for analysis and playback
- Computes FFT frames with a Hann window
- Buckets the spectrum logarithmically into an `8 x 8` grid
- Plays the audio back in sync with the visualization
- Renders the result with `nannou`

## Requirements

- Rust and Cargo
- A working default audio output device
- A `.wav` file to play

## Run

Run with a specific WAV file:

```bash
cargo run --release -- path/to/song.wav
```

If the file cannot be loaded, the app will print an error.

## Controls

- `Space`: pause or resume audio playback
- `Up` / `Down`: increase or decrease visualization gain
- `Left` / `Right`: seek backward or forward by 5 seconds
- `R`: toggle scene rotation
- `S`: save a screenshot

The HUD at the top of the window shows the loaded file and current gain.

## How It Works

### Audio analysis

The audio pipeline lives in [src/vis/audio.rs](/Users/evanputnam/workplace/audio-vis-blocks/src/vis/audio.rs):

- WAV data is loaded with `hound`
- Samples are windowed with a Hann window
- FFTs are computed with `realfft`
- Energy is grouped into `64` logarithmic buckets
- Frames are normalized and gamma-adjusted before display

Core analysis constants live in [src/vis/common.rs](/Users/evanputnam/workplace/audio-vis-blocks/src/vis/common.rs):

- `FFT_SIZE = 2048`
- `HOP_SIZE = 512`
- `N_BUCKETS = 64`
- `GRID_SIZE = 8`

### Playback

Audio playback also lives in [src/vis/audio.rs](/Users/evanputnam/workplace/audio-vis-blocks/src/vis/audio.rs) and uses `cpal`.

- Samples are shared with the output callback through `Arc<Vec<f32>>`
- Playback state is shared through `Arc<PlaybackState>`
- Atomics are used for playhead, pause, and seek coordination so the real-time audio callback does not need a mutex

## Project Layout

```text
src/
  main.rs         # entry point
  vis/
    app.rs        # nannou app, input handling, rendering
    audio.rs      # wav loading, fft analysis, playback
    common.rs     # shared constants
    mod.rs
```

## Dependencies

- `nannou` for the creative coding window and 3D drawing
- `hound` for WAV decoding
- `realfft` for frequency analysis
- `cpal` for audio output

## Notes

- This project currently targets WAV input rather than compressed formats like MP3.
- Playback loops when the audio reaches the end.
- `cargo build` succeeds on the current codebase. There is an existing upstream future-incompatibility warning from `noise v0.7.0` through the dependency tree.

![Example](images/image.png)
