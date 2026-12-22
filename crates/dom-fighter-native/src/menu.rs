//! Start menu: a title screen (pick local 2P or 1P vs CPU) followed by a character select screen
//! that shows each department's stats and special move. Left/right picks the department and
//! up/down switches between its art versions (purely cosmetic).

use crate::draw::{
    fade, fill_and_stroke_rect, fill_circle, fill_rect, line, mono, prop, rgb, rgba, stroke_rect,
    textured_rect, with_alpha, with_clip, Align, Border, Fonts, RectExt, Stroke, FULL_UV, WHITE,
};
use crate::render::{department_palette, draw_fighter_preview, StageTextures, StageTransform};
use dom_fighter_core::fighter::{Department, Facing, FighterState, FighterStats, VARIANT_COUNT};
use dom_fighter_core::math::Vec2 as CoreVec2;
use macroquad::prelude::{vec2, Color, Rect, Vec2};

/// Frames between both players locking in and the match starting.
const LAUNCH_DELAY_FRAMES: u16 = 50;

const P1_COLOR: Color = rgb(80, 215, 255);
const P2_COLOR: Color = rgb(255, 115, 125);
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

/// What the menu wants the app to do after this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuOutcome {
    Stay,
    StartMatch {
        departments: [Department; 2],
        /// 0-based art version per player (`FighterState::variant`).
        variants: [u8; 2],
        vs_cpu: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Screen {
    Title,
    Select {
        cursor: [usize; 2],
        /// Art version each player has chosen (0-based).
        variant: [u8; 2],
        locked: [bool; 2],
        launch_in: Option<u16>,
    },
}

#[derive(Debug, Clone)]
pub struct Menu {
    screen: Screen,
    vs_cpu: bool,
    /// Departments the cursors start on when the select screen opens.
    initial: [Department; 2],
    /// Art versions the players start on when the select screen opens.
    initial_variants: [u8; 2],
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
    pub fn title(departments: [Department; 2], variants: [u8; 2], vs_cpu: bool) -> Self {
        Self {
            screen: Screen::Title,
            vs_cpu,
            initial: departments,
            initial_variants: variants.map(|v| v % VARIANT_COUNT),
            tick: 0,
        }
    }

    /// Opens straight on the character select screen (e.g. when leaving a match).
    pub fn select(departments: [Department; 2], variants: [u8; 2], vs_cpu: bool) -> Self {
        let mut m = Self::title(departments, variants, vs_cpu);
        m.open_select();
        m
    }

    fn open_select(&mut self) {
        self.screen = Screen::Select {
            cursor: [dept_index(self.initial[0]), dept_index(self.initial[1])],
            variant: self.initial_variants,
            locked: [false; 2],
            launch_in: None,
        };
    }

    pub fn update(&mut self, input: [MenuInput; 2]) -> MenuOutcome {
        self.tick = self.tick.wrapping_add(1);
        let vs_cpu = self.vs_cpu;
        match &mut self.screen {
            Screen::Title => {
                let any = input[0].merge(input[1]);
                if any.up || any.down || any.left || any.right {
                    self.vs_cpu = !self.vs_cpu;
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
                if vs_cpu {
                    // P1 picks their own fighter, then the CPU's. Either controller may drive it.
                    let inp = input[0].merge(input[1]);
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
                    for slot in 0..2 {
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
                        steer(inp, &mut cursor[slot], &mut variant[slot], &mut locked[slot]);
                    }
                }

                if locked[0] && locked[1] {
                    let left = launch_in.get_or_insert(LAUNCH_DELAY_FRAMES);
                    *left = left.saturating_sub(1);
                    if *left == 0 {
                        let departments = cursor.map(|i| Department::ALL[i]);
                        let outcome = MenuOutcome::StartMatch {
                            departments,
                            variants: *variant,
                            vs_cpu,
                        };
                        // Coming back to the menu later reopens the select screen unlocked.
                        self.initial = departments;
                        self.initial_variants = *variant;
                        *locked = [false; 2];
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

    pub fn draw(&self, fonts: &Fonts, avail: Rect, textures: &StageTextures, stage_title: &str) {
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
                fonts, avail, textures, s, *cursor, *variant, *locked, *launch_in,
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
        fonts.draw("DOM FIGHTER", vec2(c.x, title_y), Align::Center, title_font, WHITE);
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
        let options = [("2 PLAYERS (LOCAL)", false), ("1P VS CPU", true)];
        let opt_y = avail.top() + avail.h * 0.47;
        for (i, (label, cpu)) in options.iter().enumerate() {
            let y = opt_y + i as f32 * 52.0 * s;
            let selected = self.vs_cpu == *cpu;
            let rect = Rect::from_center_size(vec2(c.x, y), vec2(380.0 * s, 42.0 * s));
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
                *label,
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
                vec2(c.x, opt_y + 120.0 * s),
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
        cursor: [usize; 2],
        variant: [u8; 2],
        locked: [bool; 2],
        launch_in: Option<u16>,
    ) {
        let c = avail.center();
        fonts.draw(
            "SELECT YOUR DEPARTMENT",
            vec2(c.x, avail.top() + 34.0 * s),
            Align::Center,
            mono(34.0 * s),
            WHITE,
        );
        let mode = if self.vs_cpu { "1P VS CPU" } else { "LOCAL 2 PLAYERS" };
        let prompt = if self.vs_cpu && locked[0] && !locked[1] {
            format!("{mode}  ·  now pick the CPU's department")
        } else {
            mode.to_string()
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
        let show_p2 = !self.vs_cpu || locked[0];
        for (i, dept) in Department::ALL.iter().enumerate() {
            let rect = Rect::from_min_size(
                vec2(row_left + i as f32 * (card.x + gap), row_top),
                card,
            );
            let (suit, _, aura) = department_palette(*dept);
            fill_rect(rect, 8.0, PANEL_FILL);
            fill_rect(Rect::from_min_size(rect.min(), vec2(rect.w, 5.0 * s)), 2.0, suit);
            let p1_here = cursor[0] == i;
            let p2_here = show_p2 && cursor[1] == i;
            // A card shows the version the player hovering it has chosen.
            let card_variant = if p1_here {
                variant[0]
            } else if p2_here {
                variant[1]
            } else {
                0
            };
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
                Rect::from_min_max(
                    vec2(rect.left(), rect.bottom() - 24.0 * s),
                    rect.max(),
                ),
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
            let mut border = Stroke::new(1.0, with_alpha(aura, 90));
            if p1_here && p2_here {
                stroke_rect(rect, 8.0, Stroke::new(3.0 * s, P1_COLOR), Border::Outside);
                border = Stroke::new(3.0 * s, P2_COLOR);
            } else if p1_here {
                border = Stroke::new(3.0 * s, fade(P1_COLOR, if locked[0] { 1.0 } else { pulse }));
            } else if p2_here {
                border = Stroke::new(3.0 * s, fade(P2_COLOR, if locked[1] { 1.0 } else { pulse }));
            }
            stroke_rect(rect, 8.0, border, Border::Inside);
            let tag_font = mono(13.0 * s);
            if p1_here {
                fonts.draw(
                    "P1",
                    vec2(rect.left() + 8.0 * s, rect.top() + 10.0 * s),
                    Align::LeftTop,
                    tag_font,
                    P1_COLOR,
                );
            }
            if p2_here {
                fonts.draw(
                    if self.vs_cpu { "CPU" } else { "P2" },
                    vec2(rect.right() - 8.0 * s, rect.top() + 10.0 * s),
                    Align::RightTop,
                    tag_font,
                    P2_COLOR,
                );
            }
        }

        // Detail panels
        let panel_top = row_top + card.y + 18.0 * s;
        let panel_bottom = avail.bottom() - 34.0 * s;
        let margin = (avail.w - row_w).max(0.0) * 0.5;
        let half_gap = 10.0 * s;
        let p1_rect = Rect::from_min_max(
            vec2(avail.left() + margin.min(40.0 * s).max(10.0 * s), panel_top),
            vec2(c.x - half_gap, panel_bottom),
        );
        let p2_rect = Rect::from_min_max(
            vec2(c.x + half_gap, panel_top),
            vec2(avail.right() - margin.min(40.0 * s).max(10.0 * s), panel_bottom),
        );
        let p2_label = if self.vs_cpu { "CPU" } else { "PLAYER 2" };
        self.draw_detail_panel(
            fonts,
            textures,
            p1_rect,
            s,
            0,
            "PLAYER 1",
            Department::ALL[cursor[0]],
            variant[0],
            locked[0],
            true,
        );
        self.draw_detail_panel(
            fonts,
            textures,
            p2_rect,
            s,
            1,
            p2_label,
            Department::ALL[cursor[1]],
            variant[1],
            locked[1],
            show_p2,
        );

        if let Some(left) = launch_in {
            let t = 1.0 - left as f32 / LAUNCH_DELAY_FRAMES as f32;
            let size = 70.0 * s * (1.0 + (1.0 - t) * 0.6);
            fill_rect(Rect::from_center_size(c, vec2(avail.w, 120.0 * s)), 0.0, rgba(0, 0, 0, 150));
            fonts.draw("FIGHT!", c, Align::Center, mono(size), rgb(255, 215, 90));
        }

        let hint = if self.vs_cpu {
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
        let accent = if slot == 0 { P1_COLOR } else { P2_COLOR };
        let (suit, _, aura) = department_palette(dept);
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
        fill_circle(vec2(preview.center().x, preview.bottom() - 40.0 * s), preview_w * 0.42, glow);
        let figure_scale = ((preview.h - 70.0 * s) / 110.0).clamp(0.5 * s, 2.4 * s);
        with_clip(preview.shrink(2.0), || {
            draw_dept_fighter(
                fonts,
                textures,
                dept,
                variant,
                vec2(preview.center().x, preview.bottom() - 24.0 * s),
                figure_scale,
                if slot == 0 { Facing::Right } else { Facing::Left },
                self.tick,
                Some((slot, slot == 1 && self.vs_cpu)),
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
        let mut y = info.top();
        fonts.draw(
            dept.display_name(),
            vec2(info.left(), y),
            Align::LeftTop,
            mono(28.0 * s),
            WHITE,
        );
        y += 34.0 * s;
        fonts.draw(dept.subtitle(), vec2(info.left(), y), Align::LeftTop, prop(14.0 * s), DIM_TEXT);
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
            fill_rect(Rect::from_min_size(track.min(), vec2(fill_w, bar_h)), 3.0, suit);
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
        line(vec2(avail.left(), y), vec2(avail.right(), y), Stroke::new(1.0, rgba(0, 0, 0, 40)));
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

    fn run_until_start(menu: &mut Menu) -> MenuOutcome {
        for _ in 0..(LAUNCH_DELAY_FRAMES as usize + 2) {
            let out = menu.update([MenuInput::default(); 2]);
            if out != MenuOutcome::Stay {
                return out;
            }
        }
        MenuOutcome::Stay
    }

    #[test]
    fn two_players_pick_their_own_departments() {
        let mut m = Menu::title([Department::Engineering, Department::Finance], [0, 0], false);
        m.update([press(|m| m.confirm = true), MenuInput::default()]);
        // P1 moves right twice (Engineering -> Finance -> Sales), P2 moves left once (Finance -> Engineering).
        m.update([press(|m| m.right = true), press(|m| m.left = true)]);
        m.update([press(|m| m.right = true), MenuInput::default()]);
        m.update([press(|m| m.confirm = true), press(|m| m.confirm = true)]);
        assert_eq!(
            run_until_start(&mut m),
            MenuOutcome::StartMatch {
                departments: [Department::Sales, Department::Engineering],
                variants: [0, 0],
                vs_cpu: false,
            }
        );
    }

    #[test]
    fn vs_cpu_has_player_one_pick_both_and_back_undoes_a_pick() {
        let mut m = Menu::title([Department::Engineering, Department::Finance], [0, 0], false);
        // Switch the title option to 1P vs CPU, then confirm.
        m.update([press(|m| m.down = true), MenuInput::default()]);
        m.update([press(|m| m.confirm = true), MenuInput::default()]);
        m.update([press(|m| m.confirm = true), MenuInput::default()]); // P1 = Engineering
        m.update([press(|m| m.back = true), MenuInput::default()]); // undo
        m.update([press(|m| m.left = true), MenuInput::default()]); // wraps to Marketing
        m.update([press(|m| m.confirm = true), MenuInput::default()]); // P1 = Marketing
        m.update([press(|m| m.right = true), MenuInput::default()]); // CPU: Finance -> Sales
        m.update([press(|m| m.confirm = true), MenuInput::default()]);
        assert_eq!(
            run_until_start(&mut m),
            MenuOutcome::StartMatch {
                departments: [Department::Marketing, Department::Sales],
                variants: [0, 0],
                vs_cpu: true,
            }
        );
    }

    #[test]
    fn back_from_an_unlocked_select_returns_to_the_title() {
        let mut m = Menu::select([Department::Sales, Department::HrLegal], [0, 0], false);
        m.update([MenuInput::default(), press(|m| m.back = true)]);
        assert_eq!(m.screen, Screen::Title);
    }

    #[test]
    fn up_down_switch_versions_without_moving_the_cursor() {
        let mut m = Menu::select([Department::Engineering, Department::Finance], [0, 1], false);
        // P1 flips to version 2; P2 flips back to version 1 (wrapping either way).
        m.update([press(|m| m.down = true), press(|m| m.up = true)]);
        m.update([press(|m| m.confirm = true), press(|m| m.confirm = true)]);
        assert_eq!(
            run_until_start(&mut m),
            MenuOutcome::StartMatch {
                departments: [Department::Engineering, Department::Finance],
                variants: [1, 0],
                vs_cpu: false,
            }
        );
        // Reopening the select screen keeps the chosen versions.
        m.open_select();
        assert!(matches!(m.screen, Screen::Select { variant: [1, 0], .. }));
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
