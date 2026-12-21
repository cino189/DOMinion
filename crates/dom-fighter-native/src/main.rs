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
use egui::{ColorImage, Context as EguiContext, Key, TextureOptions};
use image::{imageops::FilterType, DynamicImage};
use gamepad::Gamepads;
use fighter_sprites::FighterSprites;
use menu::{Menu, MenuInput, MenuOutcome};
use render::{draw_match, StageTextures};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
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

fn color_image_fitted(img: DynamicImage, max_side: usize) -> ColorImage {
    let limit = (max_side.max(64)) as u32;
    let fitted = if img.width() > limit || img.height() > limit {
        img.resize(limit, limit, FilterType::Triangle)
    } else {
        img
    };
    let rgba = fitted.into_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let pixels = rgba.into_raw();
    ColorImage::from_rgba_unmultiplied(size, &pixels)
}

struct PendingStageImages {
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

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([win_w, win_h]),
        ..Default::default()
    };

    let debug_hitboxes = args.debug_hitboxes;
    let variants = [args.p1_version - 1, args.p2_version - 1];
    state.fighters[0].variant = variants[0];
    state.fighters[1].variant = variants[1];
    let menu = (!args.quick).then(|| Menu::title([p1_dept, p2_dept], variants, args.cpu));
    let pending_images = PendingStageImages {
        bg_image,
        raw_sprites,
        object_sub_uvs,
    };

    eframe::run_native(
        "DOM Fighter",
        native_options,
        Box::new(move |_cc| {
            // Defer GPU texture upload to the first `App::ui` pass so `egui_winit` has populated
            // `ctx.input(|i| i.max_texture_side)` with the real wgpu device limit (e.g. 8192)
            // instead of egui's pre-frame default of 2048.
            Ok(Box::new(DomFighterApp {
                state,
                pending_images: Some(pending_images),
                textures: StageTextures {
                    background: None,
                    object_sprites: HashMap::new(),
                    object_sub_uvs: HashMap::new(),
                    fighters: None,
                },
                debug_hitboxes,
                menu,
                gamepads: Gamepads::new(),
                last_instant: Instant::now(),
                accumulator: 0.0,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe window loop error: {e}"))
}

fn upload_textures(ctx: &EguiContext, pending: PendingStageImages) -> StageTextures {
    let max_side = ctx.input(|i| i.max_texture_side).max(64);
    let background = pending.bg_image.map(|img| {
        let ci = color_image_fitted(img, max_side);
        ctx.load_texture("stage_background", ci, TextureOptions::LINEAR)
    });
    let mut object_sprites = HashMap::with_capacity(pending.raw_sprites.len());
    for (id, img) in pending.raw_sprites {
        let ci = color_image_fitted(img, max_side);
        let tex = ctx.load_texture(format!("prop_{id}"), ci, TextureOptions::LINEAR);
        object_sprites.insert(id, tex);
    }
    let fighters = match FighterSprites::load(ctx) {
        Ok(sprites) => Some(sprites),
        Err(e) => {
            eprintln!("fighter sprites unavailable, using procedural fighters: {e:#}");
            None
        }
    };
    StageTextures {
        background,
        object_sprites,
        object_sub_uvs: pending.object_sub_uvs,
        fighters,
    }
}

struct DomFighterApp {
    state: MatchState,
    pending_images: Option<PendingStageImages>,
    textures: StageTextures,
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
    fn update_menu(&mut self, ctx: &EguiContext) {
        let mut keys = [MenuInput::default(); 2];
        ctx.input(|i| {
            let p = |k: Key| i.key_pressed(k);
            keys[0] = MenuInput {
                left: p(Key::A),
                right: p(Key::D),
                up: p(Key::W),
                down: p(Key::S),
                confirm: p(Key::J) || p(Key::Enter) || p(Key::Space),
                back: p(Key::K) || p(Key::Escape) || p(Key::Backspace),
            };
            keys[1] = MenuInput {
                left: p(Key::ArrowLeft),
                right: p(Key::ArrowRight),
                up: p(Key::ArrowUp),
                down: p(Key::ArrowDown),
                confirm: p(Key::Comma) || p(Key::Num1),
                back: p(Key::Period) || p(Key::Num2),
            };
        });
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

    fn poll_inputs_and_hotkeys(&mut self, ctx: &EguiContext) -> (RawInput, RawInput) {
        let mut p1 = RawInput::default();
        let mut p2 = RawInput::default();

        let mut to_menu = false;
        ctx.input(|i| {
            if i.key_pressed(Key::Escape) {
                to_menu = true;
            }
            if i.key_pressed(Key::F2) {
                self.state.p2_ai_enabled = !self.state.p2_ai_enabled;
            }
            if i.key_pressed(Key::F3) {
                self.debug_hitboxes = !self.debug_hitboxes;
            }
            if i.key_pressed(Key::F4) {
                let next_p1 = cycle_dept(self.state.fighters[0].department);
                let next_p2 = if i.modifiers.shift {
                    cycle_dept(self.state.fighters[1].department)
                } else {
                    self.state.fighters[1].department
                };
                self.state.restart_match(next_p1, next_p2);
            }
            if i.key_pressed(Key::F5) {
                let p1_d = self.state.fighters[0].department;
                let next_p2 = cycle_dept(self.state.fighters[1].department);
                self.state.restart_match(p1_d, next_p2);
            }
            if i.key_pressed(Key::R) {
                let d0 = self.state.fighters[0].department;
                let d1 = self.state.fighters[1].department;
                self.state.restart_match(d0, d1);
            }

            // Player 1 keyboard layout: WASD + J/K/L + U/E
            p1.left = i.key_down(Key::A);
            p1.right = i.key_down(Key::D);
            p1.up = i.key_down(Key::W) || i.key_down(Key::Space);
            p1.down = i.key_down(Key::S);
            p1.light = i.key_down(Key::J);
            p1.heavy = i.key_down(Key::K);
            p1.special = i.key_down(Key::L);
            p1.grab = i.key_down(Key::U) || i.key_down(Key::E);

            // Player 2 split-keyboard layout: Arrow Keys + , . / ; (or Numpad 1/2/3/4)
            p2.left = i.key_down(Key::ArrowLeft);
            p2.right = i.key_down(Key::ArrowRight);
            p2.up = i.key_down(Key::ArrowUp);
            p2.down = i.key_down(Key::ArrowDown);
            p2.light = i.key_down(Key::Comma) || i.key_down(Key::Num1);
            p2.heavy = i.key_down(Key::Period) || i.key_down(Key::Num2);
            p2.special = i.key_down(Key::Slash) || i.key_down(Key::Num3);
            p2.grab = i.key_down(Key::Semicolon) || i.key_down(Key::Num4);
        });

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

impl eframe::App for DomFighterApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(pending) = self.pending_images.take() {
            self.textures = upload_textures(&ctx, pending);
        }
        let now = Instant::now();
        let elapsed = (now - self.last_instant).as_secs_f32().min(0.1);
        self.last_instant = now;
        self.accumulator += elapsed;

        if self.menu.is_some() {
            self.update_menu(&ctx);
        }
        if let Some(menu) = &self.menu {
            self.accumulator = 0.0;
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    let avail = ui.max_rect();
                    let painter = ui.painter_at(avail);
                    menu.draw(&painter, avail, &self.textures, &self.state.manifest.title);
                });
            ctx.request_repaint();
            return;
        }

        let (p1_in, p2_in) = self.poll_inputs_and_hotkeys(&ctx);

        let mut steps = 0;
        while self.accumulator >= FIXED_DT && steps < 5 {
            self.state.tick(p1_in, p2_in);
            self.accumulator -= FIXED_DT;
            steps += 1;
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ui, |ui| {
                let avail = ui.max_rect();
                let painter = ui.painter_at(avail);
                draw_match(
                    &painter,
                    avail,
                    &self.state,
                    &self.textures,
                    self.debug_hitboxes,
                );
            });

        // Drive smooth 60fps arcade loop
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    #[test]
    fn color_image_fitted_preserves_images_within_limit_and_downscales_oversized() {
        let hi_dpi = DynamicImage::ImageRgba8(RgbaImage::new(3840, 2012));

        // On wgpu (max_texture_side = 8192), 3840x2012 stays at full native resolution
        let full = color_image_fitted(hi_dpi.clone(), 8192);
        assert_eq!(full.size, [3840, 2012]);

        // On a 2048-capped backend, 3840x2012 scales cleanly inside 2048 without panicking
        let clamped = color_image_fitted(hi_dpi, 2048);
        assert!(clamped.size[0] <= 2048 && clamped.size[1] <= 2048);
        assert_eq!(clamped.size[0], 2048);
    }
}
