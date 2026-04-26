use nannou::prelude::*;
use std::env;

use crate::vis::audio::{AudioPlayback, build_spectrum_frames, load_wav_mono};
use crate::vis::common::{GRID_SIZE, HOP_SIZE, N_BUCKETS};

const APP_FPS: f64 = 60.0;
const WINDOW_WIDTH: u32 = 1280;
const WINDOW_HEIGHT: u32 = 720;
const WINDOW_TITLE: &str = "Block Audio Visualizer";
const DEFAULT_AUDIO_PATH: &str = "audio.wav";
const DEFAULT_GAIN: f32 = 260.0;
const GAIN_STEP: f32 = 1.1;
const SEEK_SECONDS: f32 = 5.0;
const SMOOTHING_ATTACK: f32 = 0.35;
const SMOOTHING_RELEASE: f32 = 0.08;
const ROTATION_SPEED: f32 = 0.12;
const CAMERA_X_RADIANS: f32 = -0.95;
const CAMERA_Z_RADIANS: f32 = -0.70;
const SCENE_SCALE: f32 = 0.85;
const PLANE_SIZE: f32 = 560.0;
const PLANE_THICKNESS: f32 = 6.0;
const BLOCK_SIZE_RATIO: f32 = 0.72;
const MIN_BLOCK_HEIGHT: f32 = 8.0;
const PLANE_COLOR: [f32; 4] = [0.06, 0.07, 0.09, 1.0];
const HUE_START: f32 = 0.56;
const HUE_END: f32 = 0.88;
const BLOCK_SATURATION: f32 = 0.85;
const BRIGHTNESS_BASE: f32 = 0.35;
const BRIGHTNESS_RANGE: f32 = 0.65;
const HUD_X_PADDING: f32 = 24.0;
const HUD_Y_PADDING: f32 = 28.0;
const HUD_FONT_SIZE: u32 = 14;
const HUD_HEIGHT: f32 = 24.0;

struct Model {
    frames: Vec<[f32; N_BUCKETS]>,
    display: [f32; N_BUCKETS],
    frame_hz: f32,
    duration_seconds: f32,
    playhead_seconds: f32,
    gain: f32,
    paused: bool,
    rotate: bool,
    path: String,
    audio_playback: AudioPlayback,
}

pub fn run_application() {
    nannou::app(model).update(update).run();
}

fn model(app: &App) -> Model {
    app.set_loop_mode(LoopMode::rate_fps(APP_FPS));

    app.new_window()
        .size(WINDOW_WIDTH, WINDOW_HEIGHT)
        .title(WINDOW_TITLE)
        .view(view)
        .event(event)
        .build()
        .unwrap();

    let path = env::args()
        .nth(1)
        .unwrap_or_else(|| DEFAULT_AUDIO_PATH.to_string());

    let (samples, sample_rate) = match load_wav_mono(&path) {
        Ok(result) => result,
        Err(err) => {
            panic!(
                "Could not load '{}'. Pass a WAV file path, like:\n\n    cargo run --release -- song.wav\n\nError: {}",
                path, err
            )
        }
    };

    let frames = build_spectrum_frames(&samples, sample_rate);
    let frame_hz = sample_rate as f32 / HOP_SIZE as f32;
    let audio_playback = match AudioPlayback::new(samples, sample_rate) {
        Ok(playback) => playback,
        Err(err) => panic!("Could not start audio playback for '{}': {}", path, err),
    };
    let duration_seconds = audio_playback.duration_seconds();

    println!("Loaded: {}", path);
    println!("Sample rate: {} Hz", sample_rate);
    println!("Duration: {:.2} seconds", duration_seconds);
    println!("FFT frames: {}", frames.len());
    println!();
    println!("Controls:");
    println!("  Space   pause/resume");
    println!("  Up/Down change gain");
    println!("  Left    seek backward 5 seconds");
    println!("  Right   seek forward 5 seconds");
    println!("  R       toggle rotation");
    println!("  S       save screenshot");

    Model {
        frames,
        display: [0.0; N_BUCKETS],
        frame_hz,
        duration_seconds,
        playhead_seconds: 0.0,
        gain: DEFAULT_GAIN,
        paused: false,
        rotate: true,
        path,
        audio_playback,
    }
}

fn update(_app: &App, model: &mut Model, _update: Update) {
    if model.frames.is_empty() {
        return;
    }

    model.playhead_seconds = model.audio_playback.playhead_seconds();

    let frame_index = ((model.playhead_seconds * model.frame_hz) as usize) % model.frames.len();

    let target = model.frames[frame_index];

    for (display, target_value) in model.display.iter_mut().zip(target.iter()) {
        let smoothing = if *target_value > *display {
            SMOOTHING_ATTACK
        } else {
            SMOOTHING_RELEASE
        };

        *display = *display * (1.0 - smoothing) + *target_value * smoothing;
    }
}

fn event(app: &App, model: &mut Model, event: WindowEvent) {
    if let WindowEvent::KeyPressed(key) = event {
        match key {
            Key::Space => {
                model.paused = !model.paused;
                model.audio_playback.set_paused(model.paused);
            }
            Key::Up => {
                model.gain *= GAIN_STEP;
            }
            Key::Down => {
                model.gain /= GAIN_STEP;
            }
            Key::Left => {
                model.playhead_seconds = (model.playhead_seconds - SEEK_SECONDS).max(0.0);
                model.audio_playback.seek_to_seconds(model.playhead_seconds);
            }
            Key::Right => {
                model.playhead_seconds =
                    (model.playhead_seconds + SEEK_SECONDS).rem_euclid(model.duration_seconds);
                model.audio_playback.seek_to_seconds(model.playhead_seconds);
            }
            Key::R => {
                model.rotate = !model.rotate;
            }
            Key::S => {
                let filename = format!("spectral-plane-{:.0}.png", app.time);
                app.main_window().capture_frame(filename);
            }
            _ => {}
        }
    }
}

fn view(app: &App, model: &Model, frame: Frame) {
    frame.clear(BLACK);

    let draw = app.draw();

    let rotation = if model.rotate {
        app.time * ROTATION_SPEED
    } else {
        0.0
    };

    let scene = draw
        .x_radians(CAMERA_X_RADIANS)
        .z_radians(CAMERA_Z_RADIANS + rotation)
        .scale(SCENE_SCALE);

    let plane = Cuboid::from_x_y_z_w_h_d(
        0.0,
        0.0,
        -PLANE_THICKNESS / 2.0,
        PLANE_SIZE,
        PLANE_SIZE,
        PLANE_THICKNESS,
    );

    let plane_points = plane.triangles_iter().flat_map(geom::Tri::vertices);

    scene.mesh().points(plane_points).color(rgba(
        PLANE_COLOR[0],
        PLANE_COLOR[1],
        PLANE_COLOR[2],
        PLANE_COLOR[3],
    ));

    let spacing = PLANE_SIZE / GRID_SIZE as f32;
    let block_size = spacing * BLOCK_SIZE_RATIO;
    let start = -PLANE_SIZE / 2.0 + spacing / 2.0;

    for row in 0..GRID_SIZE {
        for col in 0..GRID_SIZE {
            let index = row * GRID_SIZE + col;
            let value = model.display[index];

            let height = MIN_BLOCK_HEIGHT + value * model.gain;

            let x = start + col as f32 * spacing;
            let y = start + row as f32 * spacing;
            let z = height / 2.0;

            let block = Cuboid::from_x_y_z_w_h_d(x, y, z, block_size, block_size, height);

            let block_points = block.triangles_iter().flat_map(geom::Tri::vertices);

            let hue = map_range(
                index as f32,
                0.0,
                (N_BUCKETS - 1) as f32,
                HUE_START,
                HUE_END,
            );

            let brightness = BRIGHTNESS_BASE + value * BRIGHTNESS_RANGE;

            scene
                .mesh()
                .points(block_points)
                .color(hsv(hue, BLOCK_SATURATION, brightness));
        }
    }

    let win = app.window_rect();

    let hud = format!(
        "{} | Space pause | gain {:.0} | Left/Right seek | R rotate | S screenshot",
        model.path, model.gain
    );

    draw.text(&hud)
        .w_h(win.w() - HUD_X_PADDING * 2.0, HUD_HEIGHT)
        .x_y(0.0, win.top() - HUD_Y_PADDING)
        .left_justify()
        .font_size(HUD_FONT_SIZE)
        .color(WHITE);

    draw.to_frame(app, &frame).unwrap();
}
