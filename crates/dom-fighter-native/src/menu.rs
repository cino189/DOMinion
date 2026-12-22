//! Start menu: a title screen (pick 1P vs CPU or 2 to 4 local players) followed by a character
//! select screen that shows each department's stats and special move. Left/right picks the department and
//! up/down switches between its art versions (purely cosmetic).

use crate::draw::{
    Align, Border, FULL_UV, Fonts, RectExt, Stroke, WHITE, fade, fill_and_stroke_rect, fill_circle,
    fill_rect, line, mono, prop, rgb, rgba, stroke_rect, textured_rect, with_alpha, with_clip,
};
use crate::render::{
    StageTextures, StageTransform, department_palette, draw_fighter_preview, player_color,
    player_tag,
};
use dom_fighter_core::MAX_PLAYERS;
use dom_fighter_core::fighter::{Department, Facing, FighterState, FighterStats, VARIANT_COUNT};
use dom_fighter_core::math::Vec2 as CoreVec2;
use macroquad::prelude::{Color, Rect, Vec2, vec2};

/// Frames between all players locking in and the match starting.
const LAUNCH_DELAY_FRAMES: u16 = 50;

const PANEL_FILL: Color = rgba(16, 22, 34, 225);
const DIM_TEXT: Color = rgb(150, 160, 180);

/// One-shot menu presses for one player this frame (keyboard and controller merged).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MenuInput {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub confirm: bool,
    pub back: bool,
}

impl MenuInput {
    pub fn merge(self, o: Self) -> Self {
        Self {
            left: self.left || o.left,
            right: self.right || o.right,
            up: self.up || o.up,
            down: self.down || o.down,
            confirm: self.confirm || o.confirm,
            back: self.back || o.back,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    VsCpu,
    /// Two to `MAX_PLAYERS` people on this machine.
    Local(usize),
}

impl GameMode {
    /// In the order they are listed on the title screen.
    const ALL: [Self; 4] = [Self::VsCpu, Self::Local(2), Self::Local(3), Self::Local(4)];

    /// Number of fighters, counting the CPU.
    pub fn players(self) -> usize {
        match self {
            Self::VsCpu => 2,
            Self::Local(n) => n,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::VsCpu => "1P VS CPU",
            Self::Local(2) => "2 PLAYERS (LOCAL)",
            Self::Local(3) => "3 PLAYERS (LOCAL)",
            Self::Local(_) => "4 PLAYERS (LOCAL)",
        }
    }

    fn step(self, delta: isize) -> Self {
        let i = Self::ALL.iter().position(|&m| m == self).unwrap_or(0) as isize;
        Self::ALL[(i + delta).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

/// What the menu wants the app to do after this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuOutcome {
    Stay,
    StartMatch {
        /// Only the first `mode.players()` entries are in the match.
        departments: [Department; MAX_PLAYERS],
        /// 0-based art version per player (`FighterState::variant`).
        variants: [u8; MAX_PLAYERS],
        mode: GameMode,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Screen {
    Title,
    Select {
        cursor: [usize; MAX_PLAYERS],
        /// Art version each player has chosen (0-based).
        variant: [u8; MAX_PLAYERS],
        locked: [bool; MAX_PLAYERS],
        launch_in: Option<u16>,
    },
}

#[derive(Debug, Clone)]
pub struct Menu {
    screen: Screen,
    mode: GameMode,
    /// Departments the cursors start on when the select screen opens.
    initial: [Department; MAX_PLAYERS],
    /// Art versions the players start on when the select screen opens.
    initial_variants: [u8; MAX_PLAYERS],
    tick: u32,
}

fn dept_index(d: Department) -> usize {
    Department::ALL.iter().position(|&x| x == d).unwrap_or(0)
}

fn step_cursor(idx: usize, delta: isize) -> usize {
    let n = Department::ALL.len() as isize;
    (idx as isize + delta).rem_euclid(n) as usize
}

fn step_variant(v: u8, delta: i8) -> u8 {
    (v as i8 + delta).rem_euclid(VARIANT_COUNT as i8) as u8
}

/// Applies one player's select-screen presses to their cursor and version, unless locked.
fn steer(inp: MenuInput, cursor: &mut usize, variant: &mut u8, locked: &mut bool) {
    if *locked {
        return;
    }
    if inp.left {
        *cursor = step_cursor(*cursor, -1);
    }
    if inp.right {
        *cursor = step_cursor(*cursor, 1);
    }
    if inp.up {
        *variant = step_variant(*variant, -1);
    }
    if inp.down {
        *variant = step_variant(*variant, 1);
    }
    if inp.confirm {
        *locked = true;
    }
}

impl Menu {
    /// Opens on the title screen.
    pub fn title(
        departments: [Department; MAX_PLAYERS],
        variants: [u8; MAX_PLAYERS],
        mode: GameMode,
    ) -> Self {
        Self {
            screen: Screen::Title,
            mode,
            initial: departments,
            initial_variants: variants.map(|v| v % VARIANT_COUNT),
            tick: 0,
        }
    }

    /// Opens straight on the character select screen (e.g. when leaving a match).
    pub fn select(
        departments: [Department; MAX_PLAYERS],
        variants: [u8; MAX_PLAYERS],
        mode: GameMode,
    ) -> Self {
        let mut m = Self::title(departments, variants, mode);
        m.open_select();
        m
    }

    pub fn mode(&self) -> GameMode {
        self.mode
    }

    fn open_select(&mut self) {
        self.screen = Screen::Select {
            cursor: self.initial.map(dept_index),
            variant: self.initial_variants,
            locked: [false; MAX_PLAYERS],
            launch_in: None,
        };
    }

    /// `input` is per player; `any` merges every device, including controllers that have no
    /// player in the current mode.
    pub fn update(&mut self, input: [MenuInput; MAX_PLAYERS], any: MenuInput) -> MenuOutcome {
        self.tick = self.tick.wrapping_add(1);
        let mode = self.mode;
        match &mut self.screen {
            Screen::Title => {
                if any.up || any.left {
                    self.mode = mode.step(-1);
                } else if any.down || any.right {
                    self.mode = mode.step(1);
                }
                if any.confirm {
                    self.open_select();
                }
                MenuOutcome::Stay
            }
            Screen::Select {
                cursor,
                variant,
                locked,
                launch_in,
            } => {
                if mode == GameMode::VsCpu {
                    // P1 picks their own fighter, then the CPU's. Any controller may drive it.
                    let inp = any;
                    let active = if locked[0] { 1 } else { 0 };
                    if inp.back {
                        if locked[1] {
                            locked[1] = false;
                        } else if locked[0] {
                            locked[0] = false;
                        } else {
                            self.screen = Screen::Title;
                            return MenuOutcome::Stay;
                        }
                    } else {
                        steer(
                            inp,
                            &mut cursor[active],
                            &mut variant[active],
                            &mut locked[active],
                        );
                    }
                } else {
                    for slot in 0..mode.players() {
                        let inp = input[slot];
                        if inp.back {
                            if locked[slot] {
                                locked[slot] = false;
                            } else {
                                self.screen = Screen::Title;
                                return MenuOutcome::Stay;
                            }
                            continue;
                        }
                        steer(
                            inp,
                            &mut cursor[slot],
                            &mut variant[slot],
                            &mut locked[slot],
                        );
                    }
                }

                if locked[..mode.players()].iter().all(|&l| l) {
                    let left = launch_in.get_or_insert(LAUNCH_DELAY_FRAMES);
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        let departments = cursor.map(|i| Department::ALL[i]);
                        let outcome = MenuOutcome::StartMatch {
                            departments,
                            variants: *variant,
                            mode,
                        };
                        // Coming back to the menu later reopens the select screen unlocked.
                        self.initial = departments;
                        self.initial_variants = *variant;
                        *locked = [false; MAX_PLAYERS];
                        *launch_in = None;
                        return outcome;
                    }
                } else {
                    *launch_in = None;
                }
                MenuOutcome::Stay
            }
        }
    }

    /// `pads` tells which player slots have a controller.
    pub fn draw(
        &self,
        fonts: &Fonts,
        avail: Rect,
        textures: &StageTextures,
        stage_title: &str,
        pads: [bool; MAX_PLAYERS],
    ) {
        let s = (avail.w / 1280.0).min(avail.h / 720.0).max(0.3);
        draw_backdrop(avail, textures);
        match &self.screen {
            Screen::Title => self.draw_title(fonts, avail, textures, stage_title, s),
            Screen::Select {
                cursor,
                variant,
                locked,
                launch_in,
            } => self.draw_select(
                fonts, avail, textures, s, *cursor, *variant, *locked, *launch_in, pads,
            ),
        }
    }

    fn draw_title(
        &self,
        fonts: &Fonts,
        avail: Rect,
        textures: &StageTextures,
        stage_title: &str,
        s: f32,
    ) {
        let c = avail.center();
        let title_y = avail.top() + avail.h * 0.2;
        let title_font = mono(88.0 * s);
        // Chromatic offset shadow for an arcade look.
        let wobble = ((self.tick as f32) * 0.07).sin() * 3.0 * s;
        fonts.draw(
            "DOM FIGHTER",
            vec2(c.x - 4.0 * s + wobble, title_y + 3.0 * s),
            Align::Center,
            title_font,
            rgba(255, 60, 120, 170),
        );
        fonts.draw(
            "DOM FIGHTER",
            vec2(c.x + 4.0 * s - wobble, title_y - 3.0 * s),
            Align::Center,
            title_font,
            rgba(60, 200, 255, 170),
        );
        fonts.draw(
            "DOM FIGHTER",
            vec2(c.x, title_y),
            Align::Center,
            title_font,
            WHITE,
        );
        fonts.draw(
            "Office politics, settled on the page itself",
            vec2(c.x, title_y + 62.0 * s),
            Align::Center,
            prop(20.0 * s),
            DIM_TEXT,
        );
        fonts.draw(
            format!("STAGE: {stage_title}"),
            vec2(c.x, title_y + 92.0 * s),
            Align::Center,
            mono(15.0 * s),
            rgb(255, 215, 90),
        );

        // Mode options
        let opt_y = avail.top() + avail.h * 0.41;
        for (i, option) in GameMode::ALL.iter().enumerate() {
            let y = opt_y + i as f32 * 46.0 * s;
            let selected = self.mode == *option;
            let rect = Rect::from_center_size(vec2(c.x, y), vec2(380.0 * s, 40.0 * s));
            if selected {
                let pulse = 0.75 + 0.25 * ((self.tick as f32) * 0.12).sin();
                fill_and_stroke_rect(
                    rect,
                    6.0,
                    rgba(255, 215, 90, (60.0 * pulse) as u8),
                    Stroke::new(2.0 * s, rgb(255, 215, 90)),
                    Border::Inside,
                );
                fonts.draw(
                    "▶",
                    vec2(rect.left() + 18.0 * s, y),
                    Align::LeftCenter,
                    prop(20.0 * s),
                    rgb(255, 215, 90),
                );
            }
            fonts.draw(
                option.label(),
                vec2(c.x, y),
                Align::Center,
                mono(24.0 * s),
                if selected { WHITE } else { DIM_TEXT },
            );
        }

        // The roster lined up along the bottom.
        let n = Department::ALL.len() as f32;
        let floor_y = avail.bottom() - 70.0 * s;
        let span = (avail.w * 0.8).min(1000.0 * s);
        for (i, dept) in Department::ALL.iter().enumerate() {
            let x = c.x - span * 0.5 + span * (i as f32 + 0.5) / n;
            let facing = if (i as f32) < n * 0.5 {
                Facing::Right
            } else {
                Facing::Left
            };
            draw_dept_fighter(
                fonts,
                textures,
                *dept,
                (i % VARIANT_COUNT as usize) as u8,
                vec2(x, floor_y),
                1.25 * s,
                facing,
                self.tick + i as u32 * 7,
                None,
            );
        }

        let blink = (self.tick / 30).is_multiple_of(2);
        if blink {
            fonts.draw(
                "PRESS  ENTER / J / Ⓐ  TO START",
                vec2(c.x, opt_y + 184.0 * s),
                Align::Center,
                mono(18.0 * s),
                WHITE,
            );
        }
        draw_footer(
            fonts,
            avail,
            s,
            "Up/Down (W/S, arrows, stick) change mode  ·  Enter / J / Ⓐ confirm",
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_select(
        &self,
        fonts: &Fonts,
        avail: Rect,
        textures: &StageTextures,
        s: f32,
        cursor: [usize; MAX_PLAYERS],
        variant: [u8; MAX_PLAYERS],
        locked: [bool; MAX_PLAYERS],
        launch_in: Option<u16>,
        pads: [bool; MAX_PLAYERS],
    ) {
        let c = avail.center();
        fonts.draw(
            "SELECT YOUR DEPARTMENT",
            vec2(c.x, avail.top() + 34.0 * s),
            Align::Center,
            mono(34.0 * s),
            WHITE,
        );
        let vs_cpu = self.mode == GameMode::VsCpu;
        let players = self.mode.players();
        let mode = match self.mode {
            GameMode::Local(n) if n > 2 => format!("{n} PLAYERS  ·  FREE-FOR-ALL"),
            m => m.label().to_string(),
        };
        let prompt = if vs_cpu && locked[0] && !locked[1] {
            format!("{mode}  ·  now pick the CPU's department")
        } else {
            mode
        };
        fonts.draw(
            prompt,
            vec2(c.x, avail.top() + 64.0 * s),
            Align::Center,
            mono(15.0 * s),
            rgb(255, 215, 90),
        );

        // Roster row
        let n = Department::ALL.len();
        let card = vec2(150.0 * s, 132.0 * s);
        let gap = 14.0 * s;
        let row_w = card.x * n as f32 + gap * (n as f32 - 1.0);
        let row_top = avail.top() + 86.0 * s;
        let row_left = c.x - row_w * 0.5;
        // In CPU mode only the cursor being moved is shown until P1 locks in.
        let shown = |slot: usize| slot != 1 || !vs_cpu || locked[0];
        for (i, dept) in Department::ALL.iter().enumerate() {
            let rect =
                Rect::from_min_size(vec2(row_left + i as f32 * (card.x + gap), row_top), card);
            let (suit, _, aura) = department_palette(*dept);
            fill_rect(rect, 8.0, PANEL_FILL);
            fill_rect(
                Rect::from_min_size(rect.min(), vec2(rect.w, 5.0 * s)),
                2.0,
                suit,
            );
            let here: Vec<usize> = (0..players)
                .filter(|&slot| cursor[slot] == i && shown(slot))
                .collect();
            // A card shows the version the first player hovering it has chosen.
            let card_variant = here.first().map_or(0, |&slot| variant[slot]);
            // Clip the mini fighter to the card so tall art doesn't spill over the title.
            with_clip(rect.shrink(2.0), || {
                draw_dept_fighter(
                    fonts,
                    textures,
                    *dept,
                    card_variant,
                    vec2(rect.center().x, rect.bottom() - 28.0 * s),
                    0.95 * s,
                    Facing::Right,
                    self.tick + i as u32 * 5,
                    None,
                );
            });
            fill_rect(
                Rect::from_min_max(vec2(rect.left(), rect.bottom() - 24.0 * s), rect.max()),
                6.0,
                rgba(0, 0, 0, 170),
            );
            fonts.draw(
                dept.display_name(),
                vec2(rect.center().x, rect.bottom() - 12.0 * s),
                Align::Center,
                mono(13.0 * s),
                WHITE,
            );

            let pulse = 0.6 + 0.4 * ((self.tick as f32) * 0.15).sin().abs();
            if here.is_empty() {
                stroke_rect(
                    rect,
                    8.0,
                    Stroke::new(1.0, with_alpha(aura, 90)),
                    Border::Inside,
                );
            }
            // One ring per player on this card, nested outward, and a tag in their own corner.
            for (k, &slot) in here.iter().rev().enumerate() {
                let color = player_color(slot as u8);
                let steady = locked[slot] || here.len() > 1;
                stroke_rect(
                    rect.expand(k as f32 * 3.0 * s),
                    8.0,
                    Stroke::new(3.0 * s, fade(color, if steady { 1.0 } else { pulse })),
                    Border::Inside,
                );
                let y = rect.top() + (10.0 + 18.0 * (slot / 2) as f32) * s;
                let (x, align) = if slot % 2 == 0 {
                    (rect.left() + 8.0 * s, Align::LeftTop)
                } else {
                    (rect.right() - 8.0 * s, Align::RightTop)
                };
                fonts.draw(
                    player_tag(slot as u8, vs_cpu && slot == 1),
                    vec2(x, y),
                    align,
                    mono(13.0 * s),
                    color,
                );
            }
        }

        // Detail panels
        let panel_top = row_top + card.y + 18.0 * s;
        let panel_bottom = avail.bottom() - 34.0 * s;
        let margin = ((avail.w - row_w).max(0.0) * 0.5)
            .min(40.0 * s)
            .max(10.0 * s);
        let gap = if players > 2 { 12.0 * s } else { 20.0 * s };
        let panel_w = (avail.w - margin * 2.0 - gap * (players - 1) as f32) / players as f32;
        for slot in 0..players {
            let rect = Rect::from_min_max(
                vec2(
                    avail.left() + margin + slot as f32 * (panel_w + gap),
                    panel_top,
                ),
                vec2(
                    avail.left() + margin + slot as f32 * (panel_w + gap) + panel_w,
                    panel_bottom,
                ),
            );
            let label = if vs_cpu && slot == 1 {
                "CPU".to_string()
            } else {
                format!("PLAYER {}", slot + 1)
            };
            let dept = Department::ALL[cursor[slot]];
            if players > 2 {
                self.draw_compact_panel(
                    fonts,
                    textures,
                    rect,
                    s,
                    slot as u8,
                    &label,
                    dept,
                    variant[slot],
                    locked[slot],
                    pads[slot],
                );
            } else {
                self.draw_detail_panel(
                    fonts,
                    textures,
                    rect,
                    s,
                    slot as u8,
                    &label,
                    dept,
                    variant[slot],
                    locked[slot],
                    shown(slot),
                );
            }
        }

        if let Some(left) = launch_in {
            let t = 1.0 - left as f32 / LAUNCH_DELAY_FRAMES as f32;
            let size = 70.0 * s * (1.0 + (1.0 - t) * 0.6);
            fill_rect(
                Rect::from_center_size(c, vec2(avail.w, 120.0 * s)),
                0.0,
                rgba(0, 0, 0, 150),
            );
            fonts.draw("FIGHT!", c, Align::Center, mono(size), rgb(255, 215, 90));
        }

        let hint = if players > 2 {
            "Pad: stick ←/→ choose · ↑/↓ version · Ⓐ select · Ⓑ back    P1 keys: A/D · W/S · J · K    P2 keys: ←/→ · ↑/↓ · , · ."
        } else if vs_cpu {
            "←/→ (A/D, stick, D-pad) choose  ·  ↑/↓ (W/S) version  ·  J / Enter / Ⓐ select  ·  K / Esc / Ⓑ back"
        } else {
            "P1: A/D choose · W/S version · J/Enter select · K/Esc back    P2: ←/→ choose · ↑/↓ version · , select · . back    Pad: stick ←/→ choose · ↑/↓ version · Ⓐ select · Ⓑ back"
        };
        draw_footer(fonts, avail, s, hint);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_detail_panel(
        &self,
        fonts: &Fonts,
        textures: &StageTextures,
        rect: Rect,
        s: f32,
        slot: u8,
        label: &str,
        dept: Department,
        variant: u8,
        locked: bool,
        active: bool,
    ) {
        let accent = player_color(slot);
        let (_, _, aura) = department_palette(dept);
        fill_and_stroke_rect(
            rect,
            10.0,
            PANEL_FILL,
            Stroke::new(if locked { 3.0 * s } else { 1.5 * s }, accent),
            Border::Inside,
        );
        fonts.draw(
            label,
            vec2(rect.left() + 14.0 * s, rect.top() + 10.0 * s),
            Align::LeftTop,
            mono(14.0 * s),
            accent,
        );
        if !active {
            fonts.draw(
                "waiting for Player 1…",
                rect.center(),
                Align::Center,
                mono(16.0 * s),
                DIM_TEXT,
            );
            return;
        }

        // Big preview on the outer side of the panel.
        let preview_w = (rect.w * 0.34).min(210.0 * s);
        let preview = if slot == 0 {
            Rect::from_min_max(rect.min(), vec2(rect.left() + preview_w, rect.bottom()))
        } else {
            Rect::from_min_max(vec2(rect.right() - preview_w, rect.top()), rect.max())
        };
        let glow = with_alpha(aura, 40);
        fill_circle(
            vec2(preview.center().x, preview.bottom() - 40.0 * s),
            preview_w * 0.42,
            glow,
        );
        let figure_scale = ((preview.h - 70.0 * s) / 110.0).clamp(0.5 * s, 2.4 * s);
        with_clip(preview.shrink(2.0), || {
            draw_dept_fighter(
                fonts,
                textures,
                dept,
                variant,
                vec2(preview.center().x, preview.bottom() - 24.0 * s),
                figure_scale,
                if slot == 0 {
                    Facing::Right
                } else {
                    Facing::Left
                },
                self.tick,
                Some((slot, slot == 1 && self.mode == GameMode::VsCpu)),
            );
        });
        if locked {
            fonts.draw(
                "READY!",
                vec2(preview.center().x, preview.top() + 40.0 * s),
                Align::Center,
                mono(22.0 * s),
                accent,
            );
        }
        // Version picker under the figure: "▲ VERSION 1 ▼" while choosing.
        let version = format!("VERSION {}", variant + 1);
        let version_text = if locked {
            version
        } else {
            format!("▲ {version} ▼")
        };
        fonts.draw(
            version_text,
            vec2(preview.center().x, preview.bottom() - 10.0 * s),
            Align::Center,
            mono(12.0 * s),
            if locked { DIM_TEXT } else { accent },
        );

        // Info column
        let info = if slot == 0 {
            Rect::from_min_max(
                vec2(preview.right() + 8.0 * s, rect.top() + 30.0 * s),
                vec2(rect.right() - 16.0 * s, rect.bottom() - 12.0 * s),
            )
        } else {
            Rect::from_min_max(
                vec2(rect.left() + 16.0 * s, rect.top() + 30.0 * s),
                vec2(preview.left() - 8.0 * s, rect.bottom() - 12.0 * s),
            )
        };
        draw_dept_info(fonts, info, s, dept);
    }

    /// Narrow version of the detail panel for 3 and 4 players: the figure on top, the department's
    /// info below, and which device plays this slot.
    #[allow(clippy::too_many_arguments)]
    fn draw_compact_panel(
        &self,
        fonts: &Fonts,
        textures: &StageTextures,
        rect: Rect,
        s: f32,
        slot: u8,
        label: &str,
        dept: Department,
        variant: u8,
        locked: bool,
        has_pad: bool,
    ) {
        let accent = player_color(slot);
        let (_, _, aura) = department_palette(dept);
        fill_and_stroke_rect(
            rect,
            10.0,
            PANEL_FILL,
            Stroke::new(if locked { 3.0 * s } else { 1.5 * s }, accent),
            Border::Inside,
        );
        let pad = 12.0 * s;
        fonts.draw(
            label,
            vec2(rect.left() + pad, rect.top() + 10.0 * s),
            Align::LeftTop,
            mono(14.0 * s),
            accent,
        );
        let device = match (has_pad, slot) {
            (true, 0 | 1) => "PAD / KEYS",
            (true, _) => "PAD",
            (false, 0) => "KEYS: WASD",
            (false, 1) => "KEYS: ARROWS",
            (false, _) => "NO CONTROLLER",
        };
        let playable = has_pad || slot < 2;
        fonts.draw(
            device,
            vec2(rect.right() - pad, rect.top() + 11.0 * s),
            Align::RightTop,
            mono(11.0 * s),
            if playable {
                DIM_TEXT
            } else {
                rgb(255, 170, 90)
            },
        );
        if !playable {
            fonts.draw(
                "connect a controller",
                rect.center(),
                Align::Center,
                mono(15.0 * s),
                DIM_TEXT,
            );
            return;
        }

        let preview = Rect::from_min_max(
            vec2(rect.left(), rect.top() + 26.0 * s),
            vec2(rect.right(), rect.top() + rect.h * 0.40),
        );
        fill_circle(
            vec2(preview.center().x, preview.bottom() - 40.0 * s),
            preview.h * 0.4,
            with_alpha(aura, 40),
        );
        let figure_scale = ((preview.h - 40.0 * s) / 110.0).clamp(0.4 * s, 2.0 * s);
        with_clip(preview.shrink(2.0), || {
            draw_dept_fighter(
                fonts,
                textures,
                dept,
                variant,
                vec2(preview.center().x, preview.bottom() - 20.0 * s),
                figure_scale,
                Facing::Right,
                self.tick,
                None,
            );
        });
        if locked {
            fonts.draw(
                "READY!",
                vec2(preview.right() - pad, preview.top() + 22.0 * s),
                Align::RightCenter,
                mono(18.0 * s),
                accent,
            );
        }
        let version = format!("VERSION {}", variant + 1);
        fonts.draw(
            if locked {
                version
            } else {
                format!("▲ {version} ▼")
            },
            vec2(preview.center().x, preview.bottom() - 8.0 * s),
            Align::Center,
            mono(12.0 * s),
            if locked { DIM_TEXT } else { accent },
        );

        let info = Rect::from_min_max(
            vec2(rect.left() + pad, preview.bottom() + 6.0 * s),
            vec2(rect.right() - pad, rect.bottom() - 10.0 * s),
        );
        draw_dept_info(fonts, info, s * 0.85, dept);
    }
}

/// Name, stat bars and special move of `dept`, filling `info` from the top.
fn draw_dept_info(fonts: &Fonts, info: Rect, s: f32, dept: Department) {
    let (suit, _, aura) = department_palette(dept);
    let mut y = info.top();
    fonts.draw(
        dept.display_name(),
        vec2(info.left(), y),
        Align::LeftTop,
        mono(28.0 * s),
        WHITE,
    );
    y += 34.0 * s;
    fonts.draw(
        dept.subtitle(),
        vec2(info.left(), y),
        Align::LeftTop,
        prop(14.0 * s),
        DIM_TEXT,
    );
    y += 28.0 * s;

    let st = dept.stats();
    let label_w = 92.0 * s;
    let value_w = 56.0 * s;
    let bar_h = 9.0 * s;
    let row_h = 21.0 * s;
    for row in stat_rows(&st) {
        fonts.draw(
            row.label,
            vec2(info.left(), y + bar_h * 0.5),
            Align::LeftCenter,
            mono(12.0 * s),
            DIM_TEXT,
        );
        let track = Rect::from_min_max(
            vec2(info.left() + label_w, y),
            vec2(info.right() - value_w, y + bar_h),
        );
        fill_rect(track, 3.0, rgb(36, 42, 58));
        let fill_w = track.w * row.fill;
        fill_rect(
            Rect::from_min_size(track.min(), vec2(fill_w, bar_h)),
            3.0,
            suit,
        );
        fonts.draw(
            row.value,
            vec2(info.right(), y + bar_h * 0.5),
            Align::RightCenter,
            mono(12.0 * s),
            WHITE,
        );
        y += row_h;
    }

    // Special move box
    y += 8.0 * s;
    let special_rect = Rect::from_min_max(vec2(info.left(), y), info.max());
    if special_rect.h < 40.0 * s {
        return;
    }
    fill_and_stroke_rect(
        special_rect,
        6.0,
        with_alpha(aura, 26),
        Stroke::new(1.0, with_alpha(aura, 140)),
        Border::Inside,
    );
    let pad = 10.0 * s;
    let mut sy = special_rect.top() + pad;
    fonts.draw(
        "SPECIAL",
        vec2(special_rect.left() + pad, sy),
        Align::LeftTop,
        mono(11.0 * s),
        aura,
    );
    let cooldown_s = dept.special_cooldown_frames() as f32 / 60.0;
    fonts.draw(
        format!("COOLDOWN {cooldown_s:.1}s").replace(".0s", "s"),
        vec2(special_rect.right() - pad, sy),
        Align::RightTop,
        mono(11.0 * s),
        DIM_TEXT,
    );
    sy += 16.0 * s;
    fonts.draw(
        dept.special_name(),
        vec2(special_rect.left() + pad, sy),
        Align::LeftTop,
        mono(19.0 * s),
        WHITE,
    );
    sy += 26.0 * s;
    let text_rect = Rect::from_min_max(
        vec2(special_rect.left() + pad, sy),
        vec2(special_rect.right() - pad, special_rect.bottom() - 4.0),
    );
    fonts.draw_wrapped(
        dept.special_summary(),
        text_rect,
        prop(13.5 * s),
        rgb(215, 222, 235),
    );
}

struct StatRow {
    label: &'static str,
    fill: f32,
    value: String,
}

/// Bars are scaled between the weakest and strongest department so differences stand out.
fn relative_fill(value: f32, pick: fn(&FighterStats) -> f32) -> f32 {
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for d in Department::ALL {
        let v = pick(&d.stats());
        lo = lo.min(v);
        hi = hi.max(v);
    }
    if (hi - lo).abs() < f32::EPSILON {
        return 1.0;
    }
    0.25 + 0.75 * ((value - lo) / (hi - lo)).clamp(0.0, 1.0)
}

fn stat_rows(st: &FighterStats) -> [StatRow; 5] {
    [
        StatRow {
            label: "HEALTH",
            fill: relative_fill(st.max_hp, |s| s.max_hp),
            value: format!("{:.0}", st.max_hp),
        },
        StatRow {
            label: "WALK",
            fill: relative_fill(st.walk_speed, |s| s.walk_speed),
            value: format!("{:.0}", st.walk_speed),
        },
        StatRow {
            label: "DASH",
            fill: relative_fill(st.dash_speed, |s| s.dash_speed),
            value: format!("{:.0}", st.dash_speed),
        },
        StatRow {
            label: "JUMP",
            fill: relative_fill(st.jump_speed, |s| s.jump_speed),
            value: format!("{:.0}", st.jump_speed),
        },
        StatRow {
            label: "METER GAIN",
            fill: relative_fill(st.damage_taken_meter_mult, |s| s.damage_taken_meter_mult),
            value: format!("x{:.2}", st.damage_taken_meter_mult),
        },
    ]
}

/// Draws an idle fighter of `dept` in art version `variant` with its feet at `feet`. `scale` is screen pixels per stage
/// unit. `tag` is `(slot, is_cpu)` to show a P1/P2/CPU tag above the head.
#[allow(clippy::too_many_arguments)]
fn draw_dept_fighter(
    fonts: &Fonts,
    textures: &StageTextures,
    dept: Department,
    variant: u8,
    feet: Vec2,
    scale: f32,
    facing: Facing,
    tick: u32,
    tag: Option<(u8, bool)>,
) {
    let (slot, is_cpu) = tag.unwrap_or((0, false));
    let mut f = FighterState::new(slot, dept, CoreVec2::new(0.0, 0.0), facing);
    f.anim_tick = tick;
    f.variant = variant;
    let tf = StageTransform {
        canvas_rect: Rect::from_min_size(feet, Vec2::ZERO),
        scale,
        shake_offset: Vec2::ZERO,
    };
    draw_fighter_preview(fonts, &tf, &f, textures, is_cpu, tag.is_some());
}

fn draw_backdrop(avail: Rect, textures: &StageTextures) {
    fill_rect(avail, 0.0, rgb(10, 13, 22));
    if let Some(bg) = &textures.background {
        // The captured page, faded right back, so the menu still feels like "this website".
        textured_rect(bg, avail, FULL_UV, rgba(255, 255, 255, 38));
    }
    // Scanlines
    let step = 4.0;
    let mut y = avail.top();
    while y < avail.bottom() {
        line(
            vec2(avail.left(), y),
            vec2(avail.right(), y),
            Stroke::new(1.0, rgba(0, 0, 0, 40)),
        );
        y += step;
    }
}

fn draw_footer(fonts: &Fonts, avail: Rect, s: f32, text: &str) {
    let h = 24.0 * s;
    let rect = Rect::from_min_max(vec2(avail.left(), avail.bottom() - h), avail.max());
    fill_rect(rect, 0.0, rgba(10, 14, 22, 220));
    fonts.draw(text, rect.center(), Align::Center, mono(12.0 * s), DIM_TEXT);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(f: impl Fn(&mut MenuInput)) -> MenuInput {
        let mut m = MenuInput::default();
        f(&mut m);
        m
    }

    const E: Department = Department::Engineering;
    const F: Department = Department::Finance;
    const S: Department = Department::Sales;
    const M: Department = Department::Marketing;

    /// One frame with the given per-player presses.
    fn step(menu: &mut Menu, inputs: &[MenuInput]) -> MenuOutcome {
        let mut all = [MenuInput::default(); MAX_PLAYERS];
        all[..inputs.len()].copy_from_slice(inputs);
        let any = all.iter().fold(MenuInput::default(), |a, &b| a.merge(b));
        menu.update(all, any)
    }

    fn run_until_start(menu: &mut Menu) -> MenuOutcome {
        for _ in 0..(LAUNCH_DELAY_FRAMES as usize + 2) {
            let out = step(menu, &[]);
            if out != MenuOutcome::Stay {
                return out;
            }
        }
        MenuOutcome::Stay
    }

    #[test]
    fn two_players_pick_their_own_departments() {
        let mut m = Menu::title([E, F, S, M], [0; 4], GameMode::Local(2));
        step(&mut m, &[press(|m| m.confirm = true), MenuInput::default()]);
        // P1 moves right twice (Engineering -> Finance -> Sales), P2 moves left once (Finance -> Engineering).
        step(
            &mut m,
            &[press(|m| m.right = true), press(|m| m.left = true)],
        );
        step(&mut m, &[press(|m| m.right = true), MenuInput::default()]);
        step(
            &mut m,
            &[press(|m| m.confirm = true), press(|m| m.confirm = true)],
        );
        assert_eq!(
            run_until_start(&mut m),
            MenuOutcome::StartMatch {
                departments: [S, E, S, M],
                variants: [0; 4],
                mode: GameMode::Local(2),
            }
        );
    }

    #[test]
    fn vs_cpu_has_player_one_pick_both_and_back_undoes_a_pick() {
        let mut m = Menu::title([E, F, S, M], [0; 4], GameMode::Local(2));
        // Switch the title option to 1P vs CPU, then confirm.
        step(&mut m, &[press(|m| m.up = true), MenuInput::default()]);
        step(&mut m, &[press(|m| m.confirm = true), MenuInput::default()]);
        step(&mut m, &[press(|m| m.confirm = true), MenuInput::default()]); // P1 = Engineering
        step(&mut m, &[press(|m| m.back = true), MenuInput::default()]); // undo
        step(&mut m, &[press(|m| m.left = true), MenuInput::default()]); // wraps to Marketing
        step(&mut m, &[press(|m| m.confirm = true), MenuInput::default()]); // P1 = Marketing
        step(&mut m, &[press(|m| m.right = true), MenuInput::default()]); // CPU: Finance -> Sales
        step(&mut m, &[press(|m| m.confirm = true), MenuInput::default()]);
        assert_eq!(
            run_until_start(&mut m),
            MenuOutcome::StartMatch {
                departments: [M, S, S, M],
                variants: [0; 4],
                mode: GameMode::VsCpu,
            }
        );
    }

    #[test]
    fn four_players_start_only_once_everyone_is_locked_in() {
        let mut m = Menu::title([E, F, S, M], [0; 4], GameMode::Local(2));
        // A controller without a seat can still pick the mode.
        for _ in 0..2 {
            m.update([MenuInput::default(); 4], press(|m| m.down = true));
        }
        assert_eq!(m.mode(), GameMode::Local(4));
        let ok = press(|m| m.confirm = true);
        step(&mut m, &[ok]);
        // P3 and P4 steer their own cursors.
        step(
            &mut m,
            &[
                MenuInput::default(),
                MenuInput::default(),
                press(|m| m.left = true),
                press(|m| m.down = true),
            ],
        );
        step(&mut m, &[ok, ok, ok]);
        assert_eq!(
            run_until_start(&mut m),
            MenuOutcome::Stay,
            "P4 is still choosing"
        );
        step(
            &mut m,
            &[
                MenuInput::default(),
                MenuInput::default(),
                MenuInput::default(),
                ok,
            ],
        );
        assert_eq!(
            run_until_start(&mut m),
            MenuOutcome::StartMatch {
                departments: [E, F, F, M],
                variants: [0, 0, 0, 1],
                mode: GameMode::Local(4),
            }
        );
    }

    #[test]
    fn back_from_an_unlocked_select_returns_to_the_title() {
        let mut m = Menu::select([S, Department::HrLegal, E, F], [0; 4], GameMode::Local(2));
        step(&mut m, &[MenuInput::default(), press(|m| m.back = true)]);
        assert_eq!(m.screen, Screen::Title);
    }

    #[test]
    fn up_down_switch_versions_without_moving_the_cursor() {
        let mut m = Menu::select([E, F, S, M], [0, 1, 0, 0], GameMode::Local(2));
        // P1 flips to version 2; P2 flips back to version 1 (wrapping either way).
        step(&mut m, &[press(|m| m.down = true), press(|m| m.up = true)]);
        step(
            &mut m,
            &[press(|m| m.confirm = true), press(|m| m.confirm = true)],
        );
        assert_eq!(
            run_until_start(&mut m),
            MenuOutcome::StartMatch {
                departments: [E, F, S, M],
                variants: [1, 0, 0, 0],
                mode: GameMode::Local(2),
            }
        );
        // Reopening the select screen keeps the chosen versions.
        m.open_select();
        assert!(matches!(
            m.screen,
            Screen::Select {
                variant: [1, 0, 0, 0],
                ..
            }
        ));
    }

    #[test]
    fn stat_bars_stay_within_range() {
        for d in Department::ALL {
            for row in stat_rows(&d.stats()) {
                assert!((0.25..=1.0).contains(&row.fill), "{d:?} {}", row.label);
            }
        }
    }
}
