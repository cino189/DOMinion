mod draw;
mod gamepad;
mod fighter_sprites;
mod menu;
mod render;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use dom_fighter_capture::{run_capture, CaptureArgs};
use dom_fighter_core::{
    Department, MatchState, RawInput, Rect as CoreRect, RoundPhase, StageManifest, FIXED_DT,
};
use draw::{max_texture_side, rgb, upload_texture, Fonts};
use image::{imageops::FilterType, DynamicImage, RgbaImage};
use macroquad::miniquad;
use macroquad::prelude::{
    clear_background, is_key_down, is_key_pressed, next_frame, request_new_screen_size,
    screen_dpi_scale, screen_height, screen_width, KeyCode, Rect,
};
use gamepad::Gamepads;
use fighter_sprites::FighterSprites;
use menu::{Menu, MenuInput, MenuOutcome};
use render::{draw_match, StageTextures};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

#[derive(Debug, Parser)]
#[command(
    name = "dom-fighter",
    version,
    about = "DOM Fighter — 2D arcade fighting game using any web page DOM as the arena"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Capture a web page (headless, interactive login for SPAs, or attached CDP tab) into a stage bundle
    Capture {
        #[command(flatten)]
        args: CaptureArgs,

        /// Immediately launch the native fighting game on the captured stage bundle
        #[arg(long)]
        play: bool,
    },
    /// Play DOM Fighter on a captured stage bundle directory
    Play(PlayArgs),
}

#[derive(Debug, Clone, clap::Args)]
struct PlayArgs {
    /// Path to the stage bundle directory containing manifest.json, background.png, and sprites/
    #[arg(default_value = "stages/demo_stage")]
    stage_bundle: PathBuf,

    /// Player 1 department (engineering, finance, sales, hr_legal, corporate, marketing).
    /// Preselected on the character select screen.
    #[arg(long, default_value = "engineering")]
    p1: String,

    /// Player 2 / CPU department (engineering, finance, sales, hr_legal, corporate, marketing).
    /// Preselected on the character select screen.
    #[arg(long, default_value = "finance")]
    p2: String,

    /// Player 1 art version (1 or 2). Preselected on the character select screen.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=2))]
    p1_version: u8,

    /// Player 2 / CPU art version (1 or 2). Preselected on the character select screen.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(1..=2))]
    p2_version: u8,

    /// Preselect 1P vs CPU mode instead of local 2-player (also toggleable with F2 / Back)
    #[arg(long)]
    cpu: bool,

    /// Skip the start menu and go straight into a match with --p1 / --p2
    #[arg(long)]
    quick: bool,

    /// Show live AABB hitboxes, hurtboxes, and DOM platform colliders (also toggleable with F3)
    #[arg(long)]
    debug_hitboxes: bool,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Capture { args, play } => {
            run_capture(&args)?;
            if play {
                launch_native_game(PlayArgs {
                    stage_bundle: args.output,
                    p1: "engineering".to_string(),
                    p2: "finance".to_string(),
                    p1_version: 1,
                    p2_version: 1,
                    cpu: false,
                    quick: false,
                    debug_hitboxes: false,
                })?;
            }
            Ok(())
        }
        Commands::Play(play_args) => launch_native_game(play_args),
    }
}

fn load_dynamic_image(path: &Path) -> Result<DynamicImage> {
    image::open(path).with_context(|| format!("failed to load image {}", path.display()))
}

/// Shrinks an image so neither side exceeds `max_side`, keeping its aspect ratio.
fn fit_image(img: DynamicImage, max_side: u32) -> RgbaImage {
    if img.width() > max_side || img.height() > max_side {
        img.resize(max_side, max_side, FilterType::Triangle)
            .into_rgba8()
    } else {
        img.into_rgba8()
    }
}

struct StageImages {
    bg_image: Option<DynamicImage>,
    raw_sprites: Vec<(u32, DynamicImage)>,
    object_sub_uvs: HashMap<u32, (u32, CoreRect)>,
}

fn launch_native_game(args: PlayArgs) -> Result<()> {
    let manifest_path = args.stage_bundle.join("manifest.json");
    let raw_manifest = fs::read_to_string(&manifest_path).with_context(|| {
        format!(
            "Could not read stage manifest at '{}'. Run `dom-fighter capture <url> -o {}` first!",
            manifest_path.display(),
            args.stage_bundle.display()
        )
    })?;
    let mut manifest =
        StageManifest::from_json_str(&raw_manifest).context("invalid stage manifest.json")?;

    let p1_dept = Department::from_slug(&args.p1).unwrap_or(Department::Engineering);
    let p2_dept = Department::from_slug(&args.p2).unwrap_or(Department::Finance);

    let bg_path = args.stage_bundle.join(&manifest.background_path);
    let bg_image = load_dynamic_image(&bg_path).ok();

    let mut raw_sprites: Vec<(u32, DynamicImage)> = Vec::new();
    let mut container_rgba: HashMap<u32, image::RgbaImage> = HashMap::new();
    for obj in &manifest.objects {
        if let Some(ref rel) = obj.sprite_path {
            let full = args.stage_bundle.join(rel);
            if let Ok(img) = load_dynamic_image(&full) {
                if obj.is_destructible_container() {
                    container_rgba.insert(obj.id, img.to_rgba8());
                }
                raw_sprites.push((obj.id, img));
            }
        }
    }

    // Backfill UV-cropped table cells / text boxes for pre-existing stage bundles or canvas tables
    manifest.populate_missing_container_cells(|cid| {
        container_rgba
            .get(&cid)
            .map(|rgba| (rgba.as_raw().as_slice(), rgba.width(), rgba.height()))
    });

    let mut object_sub_uvs: HashMap<u32, (u32, CoreRect)> = HashMap::new();
    for obj in &manifest.objects {
        if obj.sprite_source_id.is_some() || obj.sprite_uv.is_some() {
            let src_id = obj.sprite_source_id.unwrap_or(obj.id);
            let uv = obj
                .sprite_uv
                .unwrap_or_else(|| CoreRect::new(0.0, 0.0, 1.0, 1.0));
            object_sub_uvs.insert(obj.id, (src_id, uv));
        }
    }

    let mut state = MatchState::new(manifest, p1_dept, p2_dept, args.cpu);
    let win_w = state.manifest.viewport_width.clamp(960.0, 1440.0);
    let win_h = state.manifest.viewport_height.clamp(600.0, 900.0);
    let title = format!("DOM Fighter — {}", state.manifest.title);

    let debug_hitboxes = args.debug_hitboxes;
    let variants = [args.p1_version - 1, args.p2_version - 1];
    state.fighters[0].variant = variants[0];
    state.fighters[1].variant = variants[1];
    let menu = (!args.quick).then(|| Menu::title([p1_dept, p2_dept], variants, args.cpu));
    let images = StageImages {
        bg_image,
        raw_sprites,
        object_sub_uvs,
    };

    let conf = macroquad::conf::Conf {
        miniquad_conf: miniquad::conf::Conf {
            window_title: title,
            window_width: win_w as i32,
            window_height: win_h as i32,
            high_dpi: true,
            // Shapes have no built-in anti-aliasing.
            sample_count: 4,
            window_resizable: true,
            platform: miniquad::conf::Platform {
                linux_wm_class: "dom-fighter",
                ..Default::default()
            },
            ..Default::default()
        },
        // Every switch between text, sprites and shapes starts a draw call with buffers this big;
        // the defaults are meant for far larger meshes.
        draw_call_vertex_capacity: 4096,
        draw_call_index_capacity: 6144,
        ..Default::default()
    };
    // `Window::from_config` returns nothing, so a startup error is carried out through this cell.
    let startup_error = Rc::new(RefCell::new(None));
    let error_out = startup_error.clone();
    macroquad::Window::from_config(conf, async move {
        // miniquad sizes X11 windows in physical pixels, which is too small on HiDPI displays.
        if cfg!(target_os = "linux") && screen_dpi_scale() > 1.0 {
            request_new_screen_size(win_w, win_h);
        }
        let fonts = match Fonts::load() {
            Ok(fonts) => fonts,
            Err(e) => {
                *error_out.borrow_mut() = Some(e);
                return;
            }
        };
        let mut app = DomFighterApp {
            state,
            textures: upload_textures(images),
            fonts,
            debug_hitboxes,
            menu,
            gamepads: Gamepads::new(),
            last_instant: Instant::now(),
            accumulator: 0.0,
        };
        loop {
            app.frame();
            next_frame().await;
        }
    });
    startup_error.take().map_or(Ok(()), Err)
}

fn upload_textures(images: StageImages) -> StageTextures {
    let max_side = max_texture_side();
    let upload = |name: &str, img: DynamicImage| {
        upload_texture(&fit_image(img, max_side), false)
            .inspect_err(|e| eprintln!("skipping {name}: {e:#}"))
            .ok()
    };
    let background = images
        .bg_image
        .and_then(|img| upload("stage background", img));
    let object_sprites = images
        .raw_sprites
        .into_iter()
        .filter_map(|(id, img)| Some((id, upload(&format!("sprite {id}"), img)?)))
        .collect();
    let fighters = match FighterSprites::load() {
        Ok(sprites) => Some(sprites),
        Err(e) => {
            eprintln!("fighter sprites unavailable, using procedural fighters: {e:#}");
            None
        }
    };
    StageTextures {
        background,
        object_sprites,
        object_sub_uvs: images.object_sub_uvs,
        fighters,
    }
}

/// Whether any of `keys` was pressed this frame.
fn pressed(keys: &[KeyCode]) -> bool {
    keys.iter().any(|&k| is_key_pressed(k))
}

/// Whether any of `keys` is held.
fn held(keys: &[KeyCode]) -> bool {
    keys.iter().any(|&k| is_key_down(k))
}

struct DomFighterApp {
    state: MatchState,
    textures: StageTextures,
    fonts: Fonts,
    debug_hitboxes: bool,
    /// `Some` while the title / character select screen is showing instead of the match.
    menu: Option<Menu>,
    gamepads: Gamepads,
    last_instant: Instant,
    accumulator: f32,
}

impl DomFighterApp {
    fn open_character_select(&mut self) {
        let [f0, f1] = &self.state.fighters;
        self.menu = Some(Menu::select(
            [f0.department, f1.department],
            [f0.variant, f1.variant],
            self.state.p2_ai_enabled,
        ));
    }

    /// Runs one frame of the start menu and starts the match once both picks are locked in.
    fn update_menu(&mut self) {
        let keys = [
            MenuInput {
                left: pressed(&[KeyCode::A]),
                right: pressed(&[KeyCode::D]),
                up: pressed(&[KeyCode::W]),
                down: pressed(&[KeyCode::S]),
                confirm: pressed(&[KeyCode::J, KeyCode::Enter, KeyCode::KpEnter, KeyCode::Space]),
                back: pressed(&[KeyCode::K, KeyCode::Escape, KeyCode::Backspace]),
            },
            MenuInput {
                left: pressed(&[KeyCode::Left]),
                right: pressed(&[KeyCode::Right]),
                up: pressed(&[KeyCode::Up]),
                down: pressed(&[KeyCode::Down]),
                confirm: pressed(&[KeyCode::Comma, KeyCode::Key1, KeyCode::Kp1]),
                back: pressed(&[KeyCode::Period, KeyCode::Key2, KeyCode::Kp2]),
            },
        ];
        let (_, pad) = self.gamepads.poll();
        let input = [keys[0].merge(pad.menu[0]), keys[1].merge(pad.menu[1])];
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        if let MenuOutcome::StartMatch {
            departments: [p1, p2],
            variants,
            vs_cpu,
        } = menu.update(input)
        {
            self.menu = None;
            self.state.p2_ai_enabled = vs_cpu;
            self.state.fighters[0].variant = variants[0];
            self.state.fighters[1].variant = variants[1];
            self.state.restart_match(p1, p2);
            self.accumulator = 0.0;
        }
    }

    fn poll_inputs_and_hotkeys(&mut self) -> (RawInput, RawInput) {
        let mut p1 = RawInput::default();
        let mut p2 = RawInput::default();

        let mut to_menu = false;
        if pressed(&[KeyCode::Escape]) {
            to_menu = true;
        }
        if pressed(&[KeyCode::F2]) {
            self.state.p2_ai_enabled = !self.state.p2_ai_enabled;
        }
        if pressed(&[KeyCode::F3]) {
            self.debug_hitboxes = !self.debug_hitboxes;
        }
        if pressed(&[KeyCode::F4]) {
            let next_p1 = cycle_dept(self.state.fighters[0].department);
            let next_p2 = if held(&[KeyCode::LeftShift, KeyCode::RightShift]) {
                cycle_dept(self.state.fighters[1].department)
            } else {
                self.state.fighters[1].department
            };
            self.state.restart_match(next_p1, next_p2);
        }
        if pressed(&[KeyCode::F5]) {
            let p1_d = self.state.fighters[0].department;
            let next_p2 = cycle_dept(self.state.fighters[1].department);
            self.state.restart_match(p1_d, next_p2);
        }
        if pressed(&[KeyCode::R]) {
            let d0 = self.state.fighters[0].department;
            let d1 = self.state.fighters[1].department;
            self.state.restart_match(d0, d1);
        }

        // Player 1 keyboard layout: WASD + J/K/L + U/E
        p1.left = held(&[KeyCode::A]);
        p1.right = held(&[KeyCode::D]);
        p1.up = held(&[KeyCode::W, KeyCode::Space]);
        p1.down = held(&[KeyCode::S]);
        p1.light = held(&[KeyCode::J]);
        p1.heavy = held(&[KeyCode::K]);
        p1.special = held(&[KeyCode::L]);
        p1.grab = held(&[KeyCode::U, KeyCode::E]);

        // Player 2 split-keyboard layout: Arrow Keys + , . / ; (or Numpad 1/2/3/4)
        p2.left = held(&[KeyCode::Left]);
        p2.right = held(&[KeyCode::Right]);
        p2.up = held(&[KeyCode::Up]);
        p2.down = held(&[KeyCode::Down]);
        p2.light = held(&[KeyCode::Comma, KeyCode::Key1, KeyCode::Kp1]);
        p2.heavy = held(&[KeyCode::Period, KeyCode::Key2, KeyCode::Kp2]);
        p2.special = held(&[KeyCode::Slash, KeyCode::Key3, KeyCode::Kp3]);
        p2.grab = held(&[KeyCode::Semicolon, KeyCode::Key4, KeyCode::Kp4]);

        let ([pad1, pad2], pad_hotkeys) = self.gamepads.poll();
        // After a match, Ⓑ / Back on either controller returns to character select.
        let match_over = matches!(self.state.phase, RoundPhase::MatchOver { .. });
        if match_over && pad_hotkeys.menu.iter().any(|m| m.back) {
            to_menu = true;
        } else if pad_hotkeys.toggle_ai {
            self.state.p2_ai_enabled = !self.state.p2_ai_enabled;
        }
        if pad_hotkeys.rematch {
            let d0 = self.state.fighters[0].department;
            let d1 = self.state.fighters[1].department;
            self.state.restart_match(d0, d1);
        }

        if to_menu {
            self.open_character_select();
            return (RawInput::default(), RawInput::default());
        }
        (gamepad::merge(p1, pad1), gamepad::merge(p2, pad2))
    }
}

fn cycle_dept(current: Department) -> Department {
    let idx = Department::ALL
        .iter()
        .position(|&d| d == current)
        .unwrap_or(0);
    Department::ALL[(idx + 1) % Department::ALL.len()]
}

impl DomFighterApp {
    /// Advances the game by the time since the last frame and draws it.
    fn frame(&mut self) {
        let now = Instant::now();
        let elapsed = (now - self.last_instant).as_secs_f32().min(0.1);
        self.last_instant = now;
        self.accumulator += elapsed;

        clear_background(rgb(12, 15, 22));
        let screen = Rect::new(0.0, 0.0, screen_width(), screen_height());

        if self.menu.is_some() {
            self.update_menu();
        }
        if let Some(menu) = &self.menu {
            self.accumulator = 0.0;
            let title = &self.state.manifest.title;
            menu.draw(&self.fonts, screen, &self.textures, title);
            return;
        }

        let (p1_in, p2_in) = self.poll_inputs_and_hotkeys();

        let mut steps = 0;
        while self.accumulator >= FIXED_DT && steps < 5 {
            self.state.tick(p1_in, p2_in);
            self.accumulator -= FIXED_DT;
            steps += 1;
        }

        draw_match(
            &self.fonts,
            screen,
            &self.state,
            &self.textures,
            self.debug_hitboxes,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_image_preserves_images_within_limit_and_downscales_oversized() {
        let hi_dpi = DynamicImage::ImageRgba8(RgbaImage::new(3840, 2012));

        // With an 8192 px texture limit, 3840x2012 stays at full native resolution
        let full = fit_image(hi_dpi.clone(), 8192);
        assert_eq!(full.dimensions(), (3840, 2012));

        // On a GPU capped at 2048, 3840x2012 scales cleanly inside 2048 without panicking
        let clamped = fit_image(hi_dpi, 2048);
        assert!(clamped.width() <= 2048 && clamped.height() <= 2048);
        assert_eq!(clamped.width(), 2048);
    }
}
