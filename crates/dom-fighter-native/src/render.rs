use crate::draw::{
    Align, Border, FULL_UV, Fonts, RectExt, Stroke, WHITE, convex_with_outline, fade,
    fill_and_stroke_rect, fill_circle, fill_convex, fill_rect, line, mono, prop, rgb, rgba,
    rotated_quad, stroke_circle, stroke_rect, textured_quad, textured_rect, with_alpha,
};
use crate::fighter_sprites::FighterSprites;
use dom_fighter_core::ObjectRole;
use dom_fighter_core::fighter::{
    COMPLIANCE_TRAINING_FRAMES, Department, FighterState, FighterStatus, HeldProp, HeldPropKind,
    MoveKind, PERFECT_THROW_POWER, Pose, is_perfect_throw_power,
};
use dom_fighter_core::math::{Rect as CoreRect, Vec2 as CoreVec2};
use dom_fighter_core::sim::{
    AdPopup, DomFragment, FIXED_HZ, MatchState, ParticleKind, Projectile, ProjectileVisual,
    RoundPhase, is_ad_debris_id,
};
use macroquad::prelude::{Color, Rect, Texture2D, Vec2, vec2};
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

pub struct StageTextures {
    pub background: Option<Texture2D>,
    pub object_sprites: HashMap<u32, Texture2D>,
    pub object_sub_uvs: HashMap<u32, (u32, CoreRect)>,
    pub fighters: Option<FighterSprites>,
}

impl StageTextures {
    pub fn sprite_for(&self, object_id: u32) -> Option<(&Texture2D, CoreRect)> {
        if let Some(&(src_id, uv)) = self.object_sub_uvs.get(&object_id) {
            let tex = self.object_sprites.get(&src_id)?;
            return Some((tex, uv));
        }
        let tex = self.object_sprites.get(&object_id)?;
        Some((tex, CoreRect::new(0.0, 0.0, 1.0, 1.0)))
    }
}

#[derive(Clone, Copy)]
pub struct StageTransform {
    pub canvas_rect: Rect,
    pub scale: f32,
    pub shake_offset: Vec2,
}

impl StageTransform {
    pub fn from_viewport(
        avail: Rect,
        stage_w: f32,
        stage_h: f32,
        shake_mag: f32,
        tick: u64,
    ) -> Self {
        let scale = (avail.w / stage_w).min(avail.h / stage_h).max(0.1);
        let draw_w = stage_w * scale;
        let draw_h = stage_h * scale;
        let left = avail.center().x - draw_w * 0.5;
        let top = avail.center().y - draw_h * 0.5;

        let shake_offset = if shake_mag > 0.2 {
            let sx = ((tick as f32 * 1.9).sin()) * shake_mag * scale;
            let sy = ((tick as f32 * 2.7).cos()) * shake_mag * 0.7 * scale;
            vec2(sx, sy)
        } else {
            Vec2::ZERO
        };

        Self {
            canvas_rect: Rect::from_min_size(vec2(left, top), vec2(draw_w, draw_h)),
            scale,
            shake_offset,
        }
    }

    pub fn pt(&self, p: CoreVec2) -> Vec2 {
        vec2(
            self.canvas_rect.left() + p.x * self.scale + self.shake_offset.x,
            self.canvas_rect.top() + p.y * self.scale + self.shake_offset.y,
        )
    }

    pub fn rect(&self, r: CoreRect) -> Rect {
        let min = self.pt(CoreVec2::new(r.x, r.y));
        Rect::from_min_size(min, vec2(r.w * self.scale, r.h * self.scale))
    }
}

pub fn draw_match(
    fonts: &Fonts,
    avail: Rect,
    state: &MatchState,
    textures: &StageTextures,
    debug_hitboxes: bool,
) {
    // Letterbox backdrop
    fill_rect(avail, 0.0, rgb(12, 15, 22));

    let tf = StageTransform::from_viewport(
        avail,
        state.manifest.viewport_width,
        state.manifest.viewport_height,
        state.screen_shake,
        state.tick_count,
    );
    let stage_rect = tf.canvas_rect.offset(tf.shake_offset);

    // 1. Captured Page Background
    if let Some(ref bg_tex) = textures.background {
        textured_rect(bg_tex, stage_rect, FULL_UV, WHITE);
    } else {
        fill_rect(stage_rect, 0.0, rgb(24, 30, 44));
    }

    // Subtle arena floor baseline
    let floor_y = state.effective_floor_y();
    let floor_left = tf.pt(CoreVec2::new(0.0, floor_y));
    let floor_right = tf.pt(CoreVec2::new(state.manifest.viewport_width, floor_y));
    line(
        floor_left,
        floor_right,
        Stroke::new(2.0 * tf.scale.max(0.6), rgba(60, 190, 255, 85)),
    );

    // 2. Cropped Static DOM Elements (Platforms, attached ProjectileAmmo, HazardProps) & Ghost Slots
    for obj in &state.objects {
        if obj.locked_in_parent {
            continue;
        }
        let orig_screen_r = tf.rect(obj.original_rect());
        if (!obj.intact || obj.dislodged) && obj.data.parent_id.is_none() {
            // Ghost DOM slot showing where an element was ripped out, dislodged, or smashed!
            fill_and_stroke_rect(
                orig_screen_r,
                3.0,
                rgba(15, 22, 34, 70),
                Stroke::new(1.0, rgba(120, 150, 190, 90)),
                Border::Inside,
            );
        }

        if obj.intact && !obj.dislodged {
            let screen_r = tf.rect(obj.world_rect());
            if let Some((tex, uv)) = textures.sprite_for(obj.data.id) {
                let tint = if obj.data.role == ObjectRole::HazardProp
                    && obj.hp < obj.data.physics.max_hp
                {
                    let ratio = (obj.hp / obj.data.physics.max_hp).clamp(0.25, 1.0);
                    let gb = (255.0 * ratio) as u8;
                    rgb(255, gb, gb)
                } else {
                    WHITE
                };
                textured_rect(tex, screen_r, clamped_uv(uv), tint);
            } else {
                let fill = match obj.data.role {
                    ObjectRole::Platform => rgba(45, 70, 110, 210),
                    ObjectRole::ProjectileAmmo => rgba(50, 175, 145, 220),
                    ObjectRole::HazardProp => rgba(125, 70, 65, 220),
                };
                fill_rect(screen_r, 4.0, fill);
            }

            // Distinct arcade platform rail along the top edge of jumpable DOM elements
            if obj.data.physics.solid {
                let y = screen_r.top();
                let x0 = screen_r.left() + 1.0;
                let x1 = screen_r.right() - 1.0;
                line(
                    vec2(x0, y + 1.0),
                    vec2(x1, y + 1.0),
                    Stroke::new((4.5 * tf.scale).max(2.5), rgba(45, 195, 255, 65)),
                );
                line(
                    vec2(x0, y),
                    vec2(x1, y),
                    Stroke::new((2.2 * tf.scale).max(1.4), rgba(115, 235, 255, 210)),
                );
            }

            // Health bar on damaged HazardProps (e.g., data tables)
            if obj.data.role == ObjectRole::HazardProp && obj.hp < obj.data.physics.max_hp {
                let pct = (obj.hp / obj.data.physics.max_hp).clamp(0.0, 1.0);
                let bar_bg = Rect::from_min_size(
                    vec2(screen_r.left() + 4.0, screen_r.top() - 8.0 * tf.scale),
                    vec2((screen_r.w - 8.0).max(20.0), (5.0 * tf.scale).max(3.0)),
                );
                fill_rect(bar_bg, 2.0, rgba(0, 0, 0, 180));
                let bar_fg = Rect::from_min_size(bar_bg.min(), vec2(bar_bg.w * pct, bar_bg.h));
                fill_rect(bar_fg, 2.0, rgb(255, 115, 70));
            }

            if debug_hitboxes {
                let dbg_color = match obj.data.role {
                    ObjectRole::Platform => rgb(60, 235, 110),
                    ObjectRole::ProjectileAmmo => rgb(255, 220, 65),
                    ObjectRole::HazardProp => rgb(255, 135, 55),
                };
                stroke_rect(screen_r, 0.0, Stroke::new(1.5, dbg_color), Border::Inside);
            }
        }
    }

    // 4. Fighters
    for (slot, f) in state.fighters.iter().enumerate() {
        let opp_x = state.fighters[state.target_of(slot)].pos.x;
        let raw = state.buffers[slot].current();
        let holding_back = if opp_x >= f.pos.x {
            raw.left
        } else {
            raw.right
        };
        draw_fighter(
            fonts,
            &tf,
            f,
            holding_back,
            textures,
            state.is_cpu(slot),
            true,
        );

        if debug_hitboxes {
            if let Some(hurt) = f.hurtbox() {
                stroke_rect(
                    tf.rect(hurt.rect),
                    0.0,
                    Stroke::new(2.0, rgb(70, 155, 255)),
                    Border::Inside,
                );
            }
            if let Some(hb) = f.active_hitbox() {
                let hbr = tf.rect(hb.rect);
                fill_and_stroke_rect(
                    hbr,
                    0.0,
                    rgba(255, 50, 65, 95),
                    Stroke::new(2.0, rgb(255, 60, 75)),
                    Border::Inside,
                );
            }
        }
    }

    // 4b. Dislodged Box2D Rigid-Body DOM Elements (tumbling, stacked, grabbable & swattable!)
    for obj in &state.objects {
        if !obj.intact || !obj.dislodged {
            continue;
        }
        let center = tf.pt(obj.dynamic_pos);
        let draw_size = vec2(
            (obj.dynamic_size.x * tf.scale).max(8.0),
            (obj.dynamic_size.y * tf.scale).max(8.0),
        );
        let rim = if obj.hazard_owner.is_some() {
            Some(rgba(255, 175, 65, 235))
        } else if debug_hitboxes {
            Some(rgb(255, 220, 65))
        } else {
            Some(rgba(145, 230, 255, 155))
        };
        if let Some((tex, uv)) = textures.sprite_for(obj.data.id) {
            draw_rotated_uv_quad(tex, center, draw_size, uv, obj.rotation, WHITE, rim);
        } else {
            let fill = if is_ad_debris_id(obj.data.id) {
                AD_DEBRIS_FILL
            } else {
                rgba(55, 180, 150, 230)
            };
            draw_rotated_solid_quad(center, draw_size, obj.rotation, fill, rim);
        }
    }

    // 5. Projectiles (including spinning cropped UI elements & chart-bar spears!)
    for proj in &state.projectiles {
        draw_projectile(&tf, proj, textures);
        if debug_hitboxes {
            stroke_rect(
                tf.rect(proj.rect()),
                0.0,
                Stroke::new(1.5, rgb(255, 70, 90)),
                Border::Inside,
            );
        }
    }

    // 5b. UV-Sliced Shattered DOM Sprite Fragments (rotating, bouncing sub-quads)
    for frag in &state.fragments {
        draw_dom_fragment(&tf, frag, textures);
    }

    // 5c. Marketing pop-up ads, drawn over everything on the stage.
    for popup in &state.ad_popups {
        draw_ad_popup(fonts, &tf, popup, state.tick_count);
    }

    // 6. Particles & Callouts
    for p in &state.particles {
        draw_particle(&tf, p);
    }

    for c in &state.callouts {
        let [r, g, b, _] = c.color_rgba;
        let alpha = ((c.ttl as f32 / 20.0).clamp(0.0, 1.0) * 255.0) as u8;
        let pos = tf.pt(c.pos);
        let font = mono((18.0 * tf.scale).clamp(13.0, 28.0));
        let ink = with_alpha(SPRITE_INK, alpha);
        let off = (1.8 * tf.scale).max(1.2);
        for d in [
            vec2(-off, 0.0),
            vec2(off, 0.0),
            vec2(0.0, -off),
            vec2(0.0, off),
            vec2(off, off),
        ] {
            fonts.draw(&c.text, pos + d, Align::Center, font, ink);
        }
        fonts.draw(&c.text, pos, Align::Center, font, rgba(r, g, b, alpha));
    }

    // 7. Arcade HUD & Phase Banners
    draw_arcade_hud(fonts, stage_rect, state, tf.scale, debug_hitboxes);
}

/// Pieces of a shattered Marketing pop-up: white-pink ad card stock.
const AD_DEBRIS_FILL: Color = rgb(255, 232, 244);

/// Ad copy and header colour for each pop-up variant.
fn ad_popup_style(variant: u8) -> (&'static str, &'static str, &'static str, Color) {
    match variant % 4 {
        0 => (
            "LIMITED TIME OFFER!",
            "50% OFF SYNERGY",
            "BUY NOW",
            rgb(235, 60, 120),
        ),
        1 => (
            "SUBSCRIBE NOW",
            "Join 10,000+ thought leaders",
            "SUBSCRIBE",
            rgb(70, 120, 235),
        ),
        2 => (
            "CONGRATULATIONS!",
            "You won a free webinar",
            "CLAIM",
            rgb(245, 160, 30),
        ),
        _ => (
            "DON'T MISS OUT",
            "Only 3 seats left!",
            "REGISTER",
            rgb(140, 70, 220),
        ),
    }
}

/// A translucent browser-style ad pop-up with a header, copy, a call-to-action button, the [X]
/// close box (its hit area matches `AdPopup::close_rect`) and a bar showing how long it stays up.
fn draw_ad_popup(fonts: &Fonts, tf: &StageTransform, p: &AdPopup, tick: u64) {
    let s = tf.scale;
    let shake = if p.shake > 0 {
        let k = if tick.is_multiple_of(2) { 1.0 } else { -1.0 };
        vec2(k * p.shake as f32 * 0.6 * s, 0.0)
    } else {
        Vec2::ZERO
    };
    let r = tf.rect(p.rect()).offset(shake);
    // Pop in over 6 frames, fade out over the last 24.
    let age = p.max_ttl.saturating_sub(p.ttl);
    let fade = (age as f32 / 6.0).min(p.ttl as f32 / 24.0).clamp(0.0, 1.0);
    let a = |v: f32| (v * fade).round().clamp(0.0, 255.0) as u8;
    let (title, copy, cta, header_col) = ad_popup_style(p.variant);
    let tinted = |c: Color, al: f32| with_alpha(c, a(al));

    let grow = 0.85 + 0.15 * (age as f32 / 6.0).min(1.0);
    let r = Rect::from_center_size(r.center(), r.size() * grow);

    // Drop shadow, window body, header strip.
    fill_rect(r.offset(Vec2::splat(5.0 * s)), 8.0, rgba(0, 0, 0, a(70.0)));
    fill_and_stroke_rect(
        r,
        8.0,
        rgba(252, 250, 255, a(205.0)),
        Stroke::new((2.0 * s).max(1.2), tinted(header_col, 235.0)),
        Border::Inside,
    );
    let header_h = (30.0 * s).max(14.0);
    let header = Rect::from_min_size(r.min(), vec2(r.w, header_h));
    fill_rect(header, 8.0, tinted(header_col, 225.0));

    let title_font = prop((15.0 * s).clamp(9.0, 24.0));
    fonts.draw(
        title,
        vec2(header.left() + 10.0 * s, header.center().y),
        Align::LeftCenter,
        title_font,
        rgba(255, 255, 255, a(255.0)),
    );

    // [X] close button, matching the sim's close_rect.
    let close = tf.rect(p.close_rect()).offset(shake);
    let close = Rect::from_center_size(
        r.center() + (close.center() - tf.rect(p.rect()).offset(shake).center()) * grow,
        close.size() * grow,
    );
    fill_and_stroke_rect(
        close,
        4.0,
        rgba(255, 255, 255, a(235.0)),
        Stroke::new(1.2, rgba(40, 40, 50, a(220.0))),
        Border::Inside,
    );
    let pad = close.w * 0.28;
    let x_stroke = Stroke::new((2.2 * s).max(1.3), rgba(40, 40, 50, a(255.0)));
    line(
        close.min() + Vec2::splat(pad),
        close.max() - Vec2::splat(pad),
        x_stroke,
    );
    line(
        vec2(close.right() - pad, close.top() + pad),
        vec2(close.left() + pad, close.bottom() - pad),
        x_stroke,
    );

    // Copy and call-to-action.
    let body_top = header.bottom();
    let copy_font = prop((14.0 * s).clamp(8.0, 22.0));
    fonts.draw(
        copy,
        vec2(r.center().x, body_top + (r.bottom() - body_top) * 0.30),
        Align::Center,
        copy_font,
        rgba(35, 35, 50, a(255.0)),
    );
    let btn = Rect::from_center_size(
        vec2(r.center().x, body_top + (r.bottom() - body_top) * 0.66),
        vec2(r.w * 0.46, (26.0 * s).max(12.0)),
    );
    let pulse = 0.85 + 0.15 * ((tick as f32) * 0.25).sin();
    fill_rect(btn, 5.0, tinted(header_col, 240.0 * pulse));
    fonts.draw(
        cta,
        btn.center(),
        Align::Center,
        mono((13.0 * s).clamp(8.0, 20.0)),
        rgba(255, 255, 255, a(255.0)),
    );

    // Time left before the ad goes away by itself.
    let pct = p.ttl as f32 / p.max_ttl.max(1) as f32;
    let bar = Rect::from_min_size(
        vec2(r.left() + 6.0 * s, r.bottom() - 7.0 * s),
        vec2((r.w - 12.0 * s) * pct, (3.0 * s).max(2.0)),
    );
    fill_rect(bar, 1.0, tinted(header_col, 200.0));

    // Cracks once it has taken a hit.
    if p.hp < 2 {
        let crack = Stroke::new((1.6 * s).max(1.0), rgba(60, 60, 70, a(200.0)));
        let c = r.center();
        let pts = [
            c + vec2(-r.w * 0.32, -r.h * 0.05),
            c + vec2(-r.w * 0.08, r.h * 0.08),
            c + vec2(r.w * 0.05, -r.h * 0.12),
            c + vec2(r.w * 0.30, r.h * 0.10),
        ];
        for w in pts.windows(2) {
            line(w[0], w[1], crack);
        }
    }
}

pub(crate) fn department_palette(dept: Department) -> (Color, Color, Color) {
    match dept {
        // (primary outfit, accent/tie/visor, aura)
        Department::Engineering => (rgb(32, 46, 74), rgb(65, 225, 255), rgb(90, 240, 255)),
        Department::Finance => (rgb(28, 68, 52), rgb(95, 240, 150), rgb(245, 210, 85)),
        Department::Sales => (rgb(40, 62, 130), rgb(255, 195, 55), rgb(255, 160, 50)),
        Department::HrLegal => (rgb(54, 42, 62), rgb(245, 85, 110), rgb(200, 150, 255)),
        Department::Corporate => (rgb(30, 31, 38), rgb(230, 190, 90), rgb(255, 215, 120)),
        Department::Marketing => (rgb(215, 70, 45), rgb(245, 245, 245), rgb(255, 95, 160)),
    }
}

/// Each player's colour on the HUD, the tags and the character select screen.
pub(crate) fn player_color(slot: u8) -> Color {
    match slot {
        0 => rgb(80, 215, 255),
        1 => rgb(255, 115, 125),
        2 => rgb(125, 235, 120),
        _ => rgb(205, 145, 255),
    }
}

pub(crate) fn player_tag(slot: u8, is_cpu: bool) -> &'static str {
    match slot {
        _ if is_cpu => "CPU",
        0 => "P1",
        1 => "P2",
        2 => "P3",
        _ => "P4",
    }
}

/// Draws a standalone fighter (sprite or procedural fallback, plus its P1/P2/CPU tag) outside a
/// match, e.g. on the character select screen.
pub(crate) fn draw_fighter_preview(
    fonts: &Fonts,
    tf: &StageTransform,
    f: &FighterState,
    textures: &StageTextures,
    is_cpu: bool,
    show_tag: bool,
) {
    draw_fighter(fonts, tf, f, false, textures, is_cpu, show_tag);
}

fn draw_fighter(
    fonts: &Fonts,
    tf: &StageTransform,
    f: &FighterState,
    holding_back: bool,
    textures: &StageTextures,
    is_cpu: bool,
    show_tag: bool,
) {
    let body = tf.rect(f.body_rect());
    let pose = f.pose(holding_back);
    let (suit_col, accent_col, aura_col) = department_palette(f.department);
    let dir = f.facing.sign();
    let s = tf.scale;

    // Ground drop shadow
    let foot_pt = tf.pt(f.pos);
    fill_rect(
        Rect::from_center_size(
            vec2(foot_pt.x, foot_pt.y + 2.0 * s),
            vec2(body.w * 0.9, (6.0 * s).max(3.0)),
        ),
        4.0,
        rgba(0, 0, 0, 115),
    );

    // Parry / Hit flash override
    let flash_white =
        matches!(f.status, FighterStatus::Hitstun { frames_left } if frames_left % 4 >= 2);
    let main_fill = if flash_white {
        rgb(255, 240, 240)
    } else {
        suit_col
    };

    let sprites = textures.fighters.as_ref().filter(|fs| fs.has(f));
    if let Some(fs) = sprites {
        fs.draw(tf, f, pose, flash_white);
        if pose == Pose::Ko {
            return;
        }
    }

    if pose == Pose::Ko {
        // Knocked down horizontal silhouette
        let ko_rect = Rect::from_center_size(
            vec2(foot_pt.x, foot_pt.y - 14.0 * s),
            vec2(body.h * 0.92, 26.0 * s),
        );
        fill_and_stroke_rect(
            ko_rect,
            6.0,
            main_fill,
            Stroke::new(2.0, accent_col),
            Border::Inside,
        );
        return;
    }

    let bob = match pose {
        _ if sprites.is_some() => 0.0,
        Pose::Idle => ((f.anim_tick as f32 * 0.14).sin()) * 2.5 * s,
        Pose::Move => ((f.anim_tick as f32 * 0.42).sin()).abs() * -4.0 * s,
        _ => 0.0,
    };

    // Torso (suit / tech hoodie)
    let torso_rect = Rect::from_min_max(
        vec2(body.left() + 3.0 * s, body.top() + 24.0 * s + bob),
        vec2(body.right() - 3.0 * s, body.bottom() - 22.0 * s),
    );
    // Head + Department signature accessory
    let head_r = (13.5 * s).max(6.0);
    let head_center = vec2(
        body.center().x + dir * 2.0 * s,
        torso_rect.top() - head_r * 0.78,
    );
    if sprites.is_none() {
        // Legs / stride animation
        let stride = if pose == Pose::Move {
            ((f.anim_tick as f32 * 0.42).sin()) * 10.0 * s
        } else if matches!(pose, Pose::LightAttack | Pose::HeavySpecial) {
            7.0 * s
        } else {
            4.0 * s
        };
        let leg_w = (11.0 * s).max(4.0);
        let leg_h = (28.0 * s).max(8.0);
        for sign in [-1.0f32, 1.0f32] {
            let lx = body.center().x + sign * (8.0 * s + stride * sign * 0.35);
            let leg_rect = Rect::from_min_size(
                vec2(lx - leg_w * 0.5, body.bottom() - leg_h),
                vec2(leg_w, leg_h),
            );
            fill_rect(leg_rect, 3.0, rgb(24, 28, 38));
        }

        fill_and_stroke_rect(
            torso_rect,
            6.0,
            main_fill,
            Stroke::new((2.0 * s).max(1.2), accent_col),
            Border::Inside,
        );

        // Corporate Tie / Tech Zipper strip
        let tie_x = torso_rect.center().x + dir * 4.0 * s;
        fill_rect(
            Rect::from_min_size(
                vec2(tie_x - 3.0 * s, torso_rect.top() + 4.0 * s),
                vec2((6.0 * s).max(2.5), torso_rect.h * 0.65),
            ),
            2.0,
            accent_col,
        );

        let skin = if flash_white {
            WHITE
        } else {
            rgb(238, 206, 182)
        };
        fill_circle(head_center, head_r, skin);
        stroke_circle(head_center, head_r, Stroke::new(1.5, rgb(25, 30, 42)));

        match f.department {
            Department::Engineering => {
                // Hoodie cowl + glowing cyan glasses
                let visor = Rect::from_center_size(
                    vec2(head_center.x + dir * 5.0 * s, head_center.y - 1.0 * s),
                    vec2(13.0 * s, 5.5 * s),
                );
                fill_rect(visor, 2.0, accent_col);
            }
            Department::Finance => {
                // Green banker's visor brim
                let brim = Rect::from_center_size(
                    vec2(head_center.x + dir * 6.0 * s, head_center.y - 5.5 * s),
                    vec2(18.0 * s, 5.0 * s),
                );
                fill_rect(brim, 2.0, rgb(50, 220, 120));
            }
            Department::Sales => {
                // Slick pompadour hair + headset mic
                let hair = Rect::from_center_size(
                    vec2(head_center.x, head_center.y - head_r * 0.82),
                    vec2(head_r * 1.6, 7.0 * s),
                );
                fill_rect(hair, 3.0, rgb(45, 32, 24));
            }
            Department::HrLegal => {
                // Sharp frames + policy badge
                let glasses = Rect::from_center_size(
                    vec2(head_center.x + dir * 5.0 * s, head_center.y - 1.0 * s),
                    vec2(12.0 * s, 4.5 * s),
                );
                stroke_rect(glasses, 1.0, Stroke::new(1.5, accent_col), Border::Inside);
            }
            Department::Corporate => {
                // Slicked-back silver hair
                let hair = Rect::from_center_size(
                    vec2(head_center.x - dir * 2.0 * s, head_center.y - head_r * 0.78),
                    vec2(head_r * 1.9, 6.0 * s),
                );
                fill_rect(hair, 3.0, rgb(185, 190, 200));
            }
            Department::Marketing => {
                // Swept-up brown quiff
                let quiff = Rect::from_center_size(
                    vec2(head_center.x + dir * 3.0 * s, head_center.y - head_r * 0.85),
                    vec2(head_r * 1.7, 8.0 * s),
                );
                fill_rect(quiff, 4.0, rgb(95, 60, 40));
            }
        }

        // Pose-specific arms / guard shield / attack streak
        match pose {
            Pose::Block => {
                let shield_col = rgba(200, 220, 255, 95);
                let guard_rect = Rect::from_center_size(
                    vec2(
                        torso_rect.center().x + dir * 18.0 * s,
                        torso_rect.center().y,
                    ),
                    vec2(14.0 * s, torso_rect.h * 1.15),
                );
                fill_and_stroke_rect(
                    guard_rect,
                    5.0,
                    shield_col,
                    Stroke::new(2.0, aura_col),
                    Border::Inside,
                );
            }
            Pose::LightAttack => {
                let arm_rect = Rect::from_center_size(
                    vec2(
                        torso_rect.center().x + dir * 34.0 * s,
                        torso_rect.top() + 12.0 * s,
                    ),
                    vec2(42.0 * s, 11.0 * s),
                );
                fill_rect(arm_rect, 4.0, accent_col);
            }
            Pose::HeavySpecial => {
                let slash_rect = Rect::from_center_size(
                    vec2(
                        torso_rect.center().x + dir * 42.0 * s,
                        torso_rect.center().y - 4.0 * s,
                    ),
                    vec2(58.0 * s, 24.0 * s),
                );
                fill_and_stroke_rect(
                    slash_rect,
                    6.0,
                    with_alpha(aura_col, 155),
                    Stroke::new(2.0, WHITE),
                    Border::Inside,
                );
            }
            _ => {
                let fist = vec2(
                    torso_rect.center().x + dir * 15.0 * s,
                    torso_rect.center().y + 2.0 * s,
                );
                fill_circle(fist, (5.5 * s).max(2.5), accent_col);
            }
        }
    }

    // If holding a ripped UI element, render chart bars as wielded melee bats or cards overhead!
    if let Some(prop) = f.held_prop {
        draw_held_prop(
            f,
            prop,
            head_center,
            torso_rect,
            dir,
            s,
            accent_col,
            aura_col,
            textures,
        );
    }

    // P1..P4 / CPU tag above fighter (plus melee bat durability pips if wielding a bar)
    let tag = player_tag(f.slot, is_cpu);
    let tag_col = player_color(f.slot);
    let head_top = match sprites {
        Some(fs) => fs.head_top_y(tf, f),
        None => head_center.y - head_r,
    };
    let tag_y = head_top - 10.0 * s;
    if !show_tag {
        return;
    }
    fonts.draw(
        tag,
        vec2(head_center.x, tag_y),
        Align::CenterBottom,
        mono((12.0 * s).clamp(10.0, 16.0)),
        tag_col,
    );
    draw_status_effects(fonts, f, vec2(head_center.x, tag_y), s);
    if let Some(prop) = f.held_prop
        && prop.kind == HeldPropKind::MeleeBar
    {
        let pip_r = (3.0 * s).max(2.0);
        let spacing = 8.5 * s;
        let start_x =
            head_center.x - spacing * (prop.max_durability.saturating_sub(1) as f32) * 0.5;
        let pip_y = tag_y - 14.0 * s;
        for i in 0..prop.max_durability {
            let cx = start_x + i as f32 * spacing;
            let center = vec2(cx, pip_y);
            if i < prop.durability {
                fill_circle(center, pip_r, rgb(105, 250, 175));
            } else {
                stroke_circle(center, pip_r, Stroke::new(1.2, rgba(150, 175, 195, 150)));
            }
        }
    }

    // Worms-style throw power meter while the grab button is held
    if let Some(power) = f.throw_charge_ratio() {
        draw_throw_indicator(
            f,
            power,
            vec2(head_center.x, tag_y - 30.0 * s),
            torso_rect.center(),
            s,
        );
    }
}

/// Dark charcoal-plum ink outline matching the character sprite atlases.
const SPRITE_INK: Color = rgb(22, 18, 30);

/// Returns a 3-tone cel-shaded `(highlight, mid, shadow)` arcade ramp for throw charge `power`.
fn throw_power_palette(power: f32, perfect: bool, tick: u32) -> (Color, Color, Color) {
    if perfect {
        if (tick / 3).is_multiple_of(2) {
            return (rgb(255, 255, 255), rgb(255, 224, 92), rgb(212, 118, 22));
        }
        return (rgb(255, 248, 196), rgb(255, 152, 42), rgb(176, 62, 18));
    }
    let lerp = |a: Color, b: Color, t: f32| -> Color {
        Color::from_vec(a.to_vec().lerp(b.to_vec(), t.clamp(0.0, 1.0)))
    };
    if power < 0.5 {
        let t = power * 2.0;
        (
            lerp(rgb(148, 255, 172), rgb(255, 244, 146), t),
            lerp(rgb(56, 214, 112), rgb(245, 194, 48), t),
            lerp(rgb(26, 122, 66), rgb(168, 108, 18), t),
        )
    } else {
        let t = (power - 0.5) * 2.0;
        (
            lerp(rgb(255, 244, 146), rgb(255, 178, 104), t),
            lerp(rgb(245, 194, 48), rgb(238, 86, 48), t),
            lerp(rgb(168, 108, 18), rgb(148, 34, 28), t),
        )
    }
}

/// Draws a chunky stepped pixel-art box with dark sprite ink border, metallic bevel, and fill.
fn draw_pixel_box(
    rect: Rect,
    px: f32,
    fill: Color,
    bevel_hi: Color,
    bevel_lo: Color,
    outline: Color,
) {
    let outer = rect.expand(px);
    // Stepped octagonal pixel silhouette (notched corners)
    let stepped = |r: Rect, n: f32| -> Vec<Vec2> {
        let n = n.min(r.w * 0.4).min(r.h * 0.4);
        vec![
            vec2(r.left() + n, r.top()),
            vec2(r.right() - n, r.top()),
            vec2(r.right(), r.top() + n),
            vec2(r.right(), r.bottom() - n),
            vec2(r.right() - n, r.bottom()),
            vec2(r.left() + n, r.bottom()),
            vec2(r.left(), r.bottom() - n),
            vec2(r.left(), r.top() + n),
        ]
    };

    // Ink drop shadow offset down-right by 1 pixel unit
    fill_convex(
        &stepped(outer.offset(Vec2::splat(px * 0.9)), px),
        rgba(18, 14, 26, 130),
    );
    // Solid dark ink casing
    fill_convex(&stepped(outer, px), outline);
    // Metallic bevel base (shadow tone) then bright top/left bevel strips
    fill_rect(rect, 0.0, bevel_lo);
    let hi_h = (rect.h * 0.45).max(px);
    fill_rect(
        Rect::from_min_max(rect.min(), vec2(rect.max().x, rect.min().y + hi_h)),
        0.0,
        bevel_hi,
    );
    // Inner recessed cavity
    let cavity = rect.shrink(px * 0.75);
    fill_rect(cavity, 0.0, fill);
}

/// Draws a crisp 4-point pixel sparkle star with a dark ink backing.
fn draw_pixel_sparkle(center: Vec2, r: f32, px: f32, col: Color) {
    let ink_arm = r + px * 0.85;
    let arm_t = (px * 1.15).max(1.5);
    let ink_t = arm_t + px * 1.2;
    fill_rect(
        Rect::from_center_size(center, vec2(ink_arm * 2.0, ink_t)),
        0.0,
        SPRITE_INK,
    );
    fill_rect(
        Rect::from_center_size(center, vec2(ink_t, ink_arm * 2.0)),
        0.0,
        SPRITE_INK,
    );
    fill_rect(
        Rect::from_center_size(center, vec2(r * 2.0, arm_t)),
        0.0,
        col,
    );
    fill_rect(
        Rect::from_center_size(center, vec2(arm_t, r * 2.0)),
        0.0,
        col,
    );
    fill_rect(
        Rect::from_center_size(center, Vec2::splat(arm_t * 1.05)),
        0.0,
        WHITE,
    );
}

/// Arcade pixel-art throw strength gauge, integrated max-power overdrive cap, and aim arrow,
/// styled to match the inked, cel-shaded character sprites.
fn draw_throw_indicator(
    f: &FighterState,
    power: f32,
    bar_center: Vec2,
    chest_center: Vec2,
    s: f32,
) {
    let px = (1.6 * s).max(1.1);
    let perfect = is_perfect_throw_power(power);
    let (hi_col, mid_col, lo_col) = throw_power_palette(power, perfect, f.anim_tick);

    // 1. Chunky segmented arcade power gauge
    let bar_w = 76.0 * s;
    let bar_h = 11.0 * s;
    let bar = Rect::from_center_size(bar_center, vec2(bar_w, bar_h));
    let (bevel_hi, bevel_lo, frame_ink) = if perfect {
        (rgb(255, 224, 96), rgb(196, 98, 22), SPRITE_INK)
    } else {
        (rgb(112, 118, 144), rgb(48, 50, 68), SPRITE_INK)
    };
    draw_pixel_box(bar, px, rgb(24, 20, 34), bevel_hi, bevel_lo, frame_ink);

    let inner = bar.shrink(px * 0.75);
    let fill_w = inner.w * power.clamp(0.0, 1.0);
    let fill_right = inner.left() + fill_w;

    // 2. Max power zone recessed slot tint (right end of the meter, matching PERFECT_THROW_POWER)
    let zone_x = inner.left() + inner.w * PERFECT_THROW_POWER;
    let zone_slot = Rect::from_min_max(vec2(zone_x, inner.top()), inner.max());
    fill_rect(zone_slot, 0.0, rgb(76, 40, 20));

    // Draw discrete cel-shaded energy segments up to the current power level.
    const SEGMENTS: usize = 12;
    let seg_gap = (px * 0.75).max(0.8);
    let seg_step = inner.w / SEGMENTS as f32;
    for i in 0..SEGMENTS {
        let sx0 = inner.left() + i as f32 * seg_step;
        let sx1 = (sx0 + seg_step - seg_gap).min(fill_right);
        if sx1 <= sx0 {
            continue;
        }
        let seg_t = ((i as f32 + 0.5) / SEGMENTS as f32).clamp(0.0, 1.0);
        let (s_hi, s_mid, s_lo) = throw_power_palette(seg_t, perfect, f.anim_tick);
        let sr = Rect::from_min_max(vec2(sx0, inner.top()), vec2(sx1, inner.bottom()));
        let band_hi = (sr.h * 0.30).max(1.0);
        let band_lo = (sr.h * 0.24).max(1.0);
        fill_rect(sr, 0.0, s_mid);
        fill_rect(
            Rect::from_min_max(sr.min(), vec2(sr.max().x, sr.top() + band_hi)),
            0.0,
            s_hi,
        );
        fill_rect(
            Rect::from_min_max(vec2(sr.left(), sr.bottom() - band_lo), sr.max()),
            0.0,
            s_lo,
        );
    }

    // Crisp specular cap on the moving charge edge so the oscillating bar reads clearly.
    if fill_w > px && !perfect {
        let edge_x = (fill_right - px * 0.7).max(inner.left());
        fill_rect(
            Rect::from_min_max(vec2(edge_x, inner.top()), vec2(fill_right, inner.bottom())),
            0.0,
            rgba(255, 255, 240, 210),
        );
    }

    // 3. Flared golden-amber overdrive bracket capping the max power zone
    let cap_hi = if perfect {
        rgb(255, 248, 196)
    } else {
        rgb(255, 206, 62)
    };
    let cap_lo = if perfect {
        rgb(255, 148, 36)
    } else {
        rgb(208, 102, 20)
    };
    let cap_rect = Rect::from_min_max(
        vec2(zone_x - px * 0.5, bar.top() - px * 1.4),
        vec2(bar.right() + px * 0.5, bar.bottom() + px * 1.4),
    );
    // Dark ink frame behind the bracket top/bottom/right
    let bracket_t = px * 1.25;
    let draw_bracket_bar = |r: Rect, top_col: Color, bot_col: Color| {
        fill_rect(r.expand(px * 0.75), 0.0, SPRITE_INK);
        fill_rect(r, 0.0, bot_col);
        fill_rect(
            Rect::from_min_max(r.min(), vec2(r.max().x, r.top() + r.h * 0.55)),
            0.0,
            top_col,
        );
    };
    // Top cap, bottom cap, right vertical bar
    draw_bracket_bar(
        Rect::from_min_max(
            cap_rect.min(),
            vec2(cap_rect.right(), cap_rect.top() + bracket_t),
        ),
        cap_hi,
        cap_lo,
    );
    draw_bracket_bar(
        Rect::from_min_max(
            vec2(cap_rect.left(), cap_rect.bottom() - bracket_t),
            cap_rect.max(),
        ),
        cap_hi,
        cap_lo,
    );
    draw_bracket_bar(
        Rect::from_min_max(
            vec2(cap_rect.right() - bracket_t * 0.9, cap_rect.top()),
            cap_rect.max(),
        ),
        cap_hi,
        cap_lo,
    );

    // Threshold divider tick + tiny golden notch pointer above the sweet spot
    fill_rect(
        Rect::from_min_max(
            vec2(zone_x - px * 0.45, inner.top()),
            vec2(zone_x + px * 0.45, inner.bottom()),
        ),
        0.0,
        if perfect { WHITE } else { cap_hi },
    );
    let ptr_tip = vec2(zone_x, cap_rect.top() - px * 0.5);
    let ptr = vec![
        ptr_tip,
        ptr_tip + vec2(-px * 2.1, -px * 2.6),
        ptr_tip + vec2(px * 2.1, -px * 2.6),
    ];
    convex_with_outline(&ptr, cap_hi, Stroke::new(px * 0.85, SPRITE_INK));

    // Pulsing pixel sparkle bursts when locked into the max power zone
    if perfect {
        let pulse = 0.85 + 0.35 * ((f.anim_tick as f32) * 0.55).sin().abs();
        draw_pixel_sparkle(
            vec2(cap_rect.right() + px * 1.4, cap_rect.top() - px * 0.6),
            4.8 * s * pulse,
            px,
            cap_hi,
        );
        draw_pixel_sparkle(
            vec2(bar.left() - px * 1.6, bar.bottom() + px * 0.2),
            2.9 * s * pulse,
            px * 0.85,
            hi_col,
        );
    }

    // 4. Chunky ink-outlined arcade direction arrow
    if let Some(aim) = f.throw_aim() {
        let aim = vec2(aim.x, aim.y);
        let normal = vec2(-aim.y, aim.x);
        // Ensure "highlight" side is always the visual upper edge of the arrow.
        let hi_n = if normal.y < 0.0 { normal } else { -normal };
        let lo_n = -hi_n;

        let origin = chest_center + aim * (26.0 * s);
        let len = (48.0 + 44.0 * power) * s;
        let tip = origin + aim * len;
        let head_len = (20.0 + 4.0 * power) * s;
        let head_base = tip - aim * head_len;
        let notch_base = tip - aim * (head_len * 0.78);
        let head_hw = (11.5 + 2.5 * power) * s;
        let tail_hw = 2.8 * s;
        let neck_hw = (4.6 + 1.0 * power) * s;

        // Split shaft and swept-back arrowhead into convex polygons, the only kind `fill_convex` handles.
        let shaft_pts = vec![
            origin + hi_n * tail_hw,
            notch_base + hi_n * neck_hw,
            notch_base + lo_n * neck_hw,
            origin + lo_n * tail_hw,
        ];
        let head_upper = vec![notch_base, head_base + hi_n * head_hw, tip];
        let head_lower = vec![notch_base, tip, head_base + lo_n * head_hw];
        let shaft_upper = vec![
            origin,
            origin + hi_n * tail_hw,
            notch_base + hi_n * neck_hw,
            notch_base,
        ];
        let shaft_lower = vec![
            origin,
            notch_base,
            notch_base + lo_n * neck_hw,
            origin + lo_n * tail_hw,
        ];
        let head_left_wing = vec![notch_base, head_base + hi_n * head_hw, tip];
        let head_right_wing = vec![notch_base, tip, head_base + lo_n * head_hw];

        // Subtle ink drop shadow
        let shadow_off = Vec2::splat(px * 1.1);
        let shadow_col = rgba(18, 14, 26, 95);
        fill_convex(
            &shaft_pts
                .iter()
                .map(|p| *p + shadow_off)
                .collect::<Vec<_>>(),
            shadow_col,
        );
        fill_convex(
            &head_left_wing
                .iter()
                .map(|p| *p + shadow_off)
                .collect::<Vec<_>>(),
            shadow_col,
        );
        fill_convex(
            &head_right_wing
                .iter()
                .map(|p| *p + shadow_off)
                .collect::<Vec<_>>(),
            shadow_col,
        );

        // Thick sprite-ink outer contour (drawn behind both convex pieces so it merges seamlessly)
        let ink_stroke = Stroke::new((3.4 * s).max(2.0), SPRITE_INK);
        convex_with_outline(&shaft_pts, SPRITE_INK, ink_stroke);
        convex_with_outline(&head_left_wing, SPRITE_INK, ink_stroke);
        convex_with_outline(&head_right_wing, SPRITE_INK, ink_stroke);

        // Two-tone cel-shaded halves: bright upper bevel, mid lower body
        fill_convex(&shaft_upper, hi_col);
        fill_convex(&shaft_lower, mid_col);
        fill_convex(&head_upper, hi_col);
        fill_convex(&head_lower, mid_col);

        // Subtle dark lower-edge crease for crisp arcade depth
        line(
            origin + lo_n * (tail_hw * 0.72),
            notch_base + lo_n * (neck_hw * 0.72),
            Stroke::new((1.5 * s).max(1.0), lo_col),
        );

        // Animated chevron ticks pulsing forward along the shaft
        let shaft_len = (notch_base - origin).length();
        if shaft_len > 16.0 * s {
            let phase = (f.anim_tick as f32 * 0.14).fract();
            let tick_count = 3;
            for i in 0..tick_count {
                let t = ((i as f32 + phase) / tick_count as f32).clamp(0.08, 0.90);
                let c = origin + aim * (shaft_len * t);
                let hw = tail_hw + (neck_hw - tail_hw) * t - 0.6 * s;
                let back = aim * (3.0 * s);
                let tick_col = if perfect {
                    WHITE
                } else {
                    rgba(255, 255, 240, 175)
                };
                line(
                    c - back + hi_n * hw,
                    c,
                    Stroke::new((1.6 * s).max(1.0), tick_col),
                );
                line(
                    c,
                    c - back + lo_n * hw,
                    Stroke::new((1.6 * s).max(1.0), tick_col),
                );
            }
        }

        // Extra fiery white-gold core & flanking sparks at max power
        if perfect {
            line(
                origin + aim * (4.0 * s),
                tip - aim * (4.0 * s),
                Stroke::new((2.0 * s).max(1.2), WHITE),
            );
            for side in [hi_n, lo_n] {
                let p0 = head_base + side * (head_hw + 3.0 * s);
                let p1 = p0 + side * (5.5 * s) - aim * (4.0 * s);
                line(p0, p1, Stroke::new((3.4 * s).max(2.0), SPRITE_INK));
                line(p0, p1, Stroke::new((1.8 * s).max(1.1), hi_col));
            }
        }
    }
}

/// Markers for special-move effects on `f`, drawn above `above` (the P1/P2 tag): the compliance
/// video HR made them watch, and the question marks of Sales' inverted controls.
fn draw_status_effects(fonts: &Fonts, f: &FighterState, above: Vec2, s: f32) {
    if let FighterStatus::ComplianceTraining { frames_left } = f.status {
        let screen =
            Rect::from_center_size(vec2(above.x, above.y - 34.0 * s), vec2(78.0 * s, 44.0 * s));
        fill_and_stroke_rect(
            screen,
            4.0,
            rgb(20, 24, 40),
            Stroke::new(2.0 * s, rgb(200, 150, 255)),
            Border::Outside,
        );
        // A little "play" triangle and the remaining time.
        let c = vec2(screen.left() + 16.0 * s, screen.center().y - 4.0 * s);
        fill_convex(
            &[
                c + vec2(-5.0 * s, -7.0 * s),
                c + vec2(-5.0 * s, 7.0 * s),
                c + vec2(7.0 * s, 0.0),
            ],
            WHITE,
        );
        let font = mono((9.0 * s).clamp(8.0, 12.0));
        fonts.draw(
            "COMPLIANCE\nTRAINING",
            vec2(screen.left() + 26.0 * s, screen.top() + 6.0 * s),
            Align::LeftTop,
            font,
            rgb(230, 225, 255),
        );
        let secs = frames_left as f32 / FIXED_HZ;
        let total = COMPLIANCE_TRAINING_FRAMES.max(1) as f32;
        let progress = 1.0 - (frames_left as f32 / total).clamp(0.0, 1.0);
        let bar = Rect::from_min_size(
            vec2(screen.left() + 4.0 * s, screen.bottom() - 7.0 * s),
            vec2((screen.w - 8.0 * s) * progress, 3.0 * s),
        );
        fill_rect(bar, 0.0, rgb(245, 85, 110));
        fonts.draw(
            format!("{secs:.1}s"),
            vec2(screen.right() - 4.0 * s, screen.bottom() - 9.0 * s),
            Align::RightBottom,
            font,
            rgb(170, 170, 200),
        );
    }

    if f.confused_frames > 0 {
        // Question marks circling the head; they fade out over the last half second.
        let alpha = (f.confused_frames as f32 / 30.0).clamp(0.0, 1.0);
        let col = rgba(255, 200, 60, (235.0 * alpha) as u8);
        let font = prop((15.0 * s).clamp(11.0, 20.0));
        let center = vec2(above.x, above.y + 22.0 * s);
        let t = f.anim_tick as f32 * 0.09;
        for i in 0..3 {
            let a = t + i as f32 * std::f32::consts::TAU / 3.0;
            let p = center + vec2(a.cos() * 26.0 * s, a.sin() * 9.0 * s);
            fonts.draw("?", p, Align::Center, font, col);
        }
    }

    let stats = f.department.stats();
    let body_center = above + vec2(0.0, 18.0 * s + stats.height * 0.5 * s);
    let body_h = stats.height * s;
    let body_w = stats.width * s;

    if let FighterStatus::Frozen { frames_left } = f.status {
        // Translucent ice cube encased around the fighter.
        let alpha = (frames_left as f32 / 20.0).clamp(0.25, 1.0);
        let ice = Rect::from_center_size(body_center, vec2(body_w + 18.0 * s, body_h + 12.0 * s));
        fill_and_stroke_rect(
            ice,
            4.0 * s,
            rgba(120, 220, 255, (95.0 * alpha) as u8),
            Stroke::new(2.0 * s, rgba(210, 248, 255, (220.0 * alpha) as u8)),
            Border::Outside,
        );
        line(
            vec2(ice.left() + 6.0 * s, ice.top() + 8.0 * s),
            vec2(ice.left() + 18.0 * s, ice.top() + 26.0 * s),
            Stroke::new(1.8 * s, rgba(255, 255, 255, (180.0 * alpha) as u8)),
        );
        let font = prop((10.0 * s).clamp(8.0, 13.0));
        fonts.draw(
            "ICE",
            vec2(ice.center().x, ice.top() - 4.0 * s),
            Align::CenterBottom,
            font,
            rgba(200, 245, 255, (235.0 * alpha) as u8),
        );
    }

    if f.burn_frames > 0 {
        // Rising orange/gold embers around the body.
        let t = f.anim_tick as f32 * 0.16;
        let alpha = (f.burn_frames as f32 / 30.0).clamp(0.25, 1.0);
        for i in 0..4 {
            let phase = (t + i as f32 * 0.72) % 1.0;
            let x = body_center.x + ((i as f32 * 1.9 + t * 0.9).sin()) * (body_w * 0.55);
            let y = body_center.y + body_h * 0.4 - phase * body_h * 0.95;
            let r = ((1.0 - phase) * 5.5 + 2.0) * s;
            let col = if i % 2 == 0 {
                rgba(255, 120, 30, (220.0 * alpha * (1.0 - phase * 0.6)) as u8)
            } else {
                rgba(255, 215, 70, (220.0 * alpha * (1.0 - phase * 0.6)) as u8)
            };
            fill_circle(vec2(x, y), r, col);
        }
    }

    if f.poison_frames > 0 {
        // Rising green toxin bubbles.
        let t = f.anim_tick as f32 * 0.08;
        let alpha = (f.poison_frames as f32 / 30.0).clamp(0.25, 1.0);
        for i in 0..3 {
            let phase = (t + i as f32 * 0.37) % 1.0;
            let x = body_center.x + ((i as f32 * 2.3 + t * 2.0).sin()) * (body_w * 0.6);
            let y = body_center.y + body_h * 0.35 - phase * body_h * 0.9;
            let r = (3.5 + (i % 2) as f32 * 1.5) * s;
            fill_circle(
                vec2(x, y),
                r,
                rgba(80, 235, 110, (185.0 * alpha * (1.0 - phase * 0.5)) as u8),
            );
            stroke_circle(
                vec2(x, y),
                r,
                Stroke::new(1.0 * s, rgba(190, 255, 200, (170.0 * alpha) as u8)),
            );
        }
    }

    if f.slow_frames > 0 {
        // Blue drag ring around the torso.
        let alpha = (f.slow_frames as f32 / 30.0).clamp(0.25, 1.0);
        stroke_circle(
            body_center,
            body_w * 0.68,
            Stroke::new(2.0 * s, rgba(95, 175, 255, (180.0 * alpha) as u8)),
        );
    }

    if f.invert_gravity_frames > 0 {
        // Violet anti-gravity rings pulsing upward.
        let t = f.anim_tick as f32 * 0.12;
        let alpha = (f.invert_gravity_frames as f32 / 30.0).clamp(0.25, 1.0);
        let y_off = ((t % 1.0) - 0.5) * body_h * 0.6;
        stroke_circle(
            vec2(body_center.x, body_center.y - y_off),
            body_w * 0.72,
            Stroke::new(2.2 * s, rgba(195, 120, 255, (205.0 * alpha) as u8)),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_held_prop(
    f: &FighterState,
    prop: HeldProp,
    head_center: Vec2,
    torso_rect: Rect,
    dir: f32,
    s: f32,
    accent_col: Color,
    aura_col: Color,
    textures: &StageTextures,
) {
    match prop.kind {
        HeldPropKind::MeleeBar => {
            let raw_w = prop.size.x.max(1.0);
            let raw_h = prop.size.y.max(1.0);
            let vertical_tex = raw_h >= raw_w;
            let length = raw_w.max(raw_h).clamp(54.0, 96.0) * s;
            let thickness = raw_w.min(raw_h).clamp(11.0, 24.0) * s;
            let quad_size = if vertical_tex {
                vec2(thickness, length)
            } else {
                vec2(length, thickness)
            };

            // Determine bat angle relative to straight up (`0.0` = up, `+dir * FRAC_PI_2` = horizontal forward)
            let mut swing_active = false;
            let tilt_from_up = if let FighterStatus::Attack { spec, frame, .. } = f.status {
                if matches!(spec.kind, MoveKind::BatLight | MoveKind::BatHeavy) {
                    if frame < spec.startup_frames {
                        let t = frame as f32 / spec.startup_frames.max(1) as f32;
                        dir * (0.35 - 1.05 * t)
                    } else if frame < spec.startup_frames + spec.active_frames {
                        swing_active = true;
                        let active_t =
                            (frame - spec.startup_frames) as f32 / spec.active_frames.max(1) as f32;
                        dir * (-0.55 + 2.15 * active_t)
                    } else {
                        let rec_t = (frame - spec.startup_frames - spec.active_frames) as f32
                            / spec.recovery_frames.max(1) as f32;
                        dir * (1.55 - 1.15 * rec_t)
                    }
                } else {
                    dir * 0.38
                }
            } else {
                let idle_bob = (f.anim_tick as f32 * 0.12).sin() * 0.06;
                dir * (0.38 + idle_bob)
            };

            let grip = vec2(
                torso_rect.center().x + dir * 16.0 * s,
                torso_rect.top() + 14.0 * s,
            );
            let barrel_dir = vec2(tilt_from_up.sin(), -tilt_from_up.cos());
            let bat_center = grip + barrel_dir * (length * 0.44);
            let quad_angle = if vertical_tex {
                tilt_from_up
            } else {
                tilt_from_up - FRAC_PI_2
            };

            if swing_active {
                let tip = grip + barrel_dir * (length * 0.92);
                let trail_start = vec2(grip.x + dir * length * 0.35, grip.y - length * 0.78);
                let trail_mid = vec2(grip.x + dir * length * 0.95, grip.y - length * 0.25);
                line(
                    trail_start,
                    trail_mid,
                    Stroke::new((5.0 * s).max(2.0), with_alpha(aura_col, 135)),
                );
                line(
                    trail_mid,
                    tip,
                    Stroke::new((6.5 * s).max(2.5), rgba(255, 255, 255, 200)),
                );
            }

            if let Some((tex, uv)) = textures.sprite_for(prop.object_id) {
                draw_rotated_uv_quad(
                    tex,
                    bat_center,
                    quad_size,
                    uv,
                    quad_angle,
                    WHITE,
                    Some(rgba(255, 255, 255, 210)),
                );
            } else {
                draw_rotated_solid_quad(bat_center, quad_size, quad_angle, accent_col, Some(WHITE));
            }
            fill_circle(grip, (4.5 * s).max(2.0), accent_col);
        }
        HeldPropKind::ThrowableCard | HeldPropKind::Container => {
            let aspect = (prop.size.x / prop.size.y.max(1.0)).clamp(0.6, 3.0);
            // A lifted container is shown much bigger, hoisted high overhead.
            let (h, max_w, lift) = if prop.kind == HeldPropKind::Container {
                (prop.size.y.clamp(40.0, 80.0) * s, 150.0 * s, 26.0 * s)
            } else {
                (28.0 * s, 74.0 * s, 0.0)
            };
            let w = (h * aspect).clamp(36.0 * s, max_w);
            let center = vec2(
                head_center.x - dir * 4.0 * s,
                head_center.y - 30.0 * s - lift - h * 0.5 + 14.0 * s,
            );
            let angle = -dir * 0.10;
            if let Some((tex, uv)) = textures.sprite_for(prop.object_id) {
                draw_rotated_uv_quad(tex, center, vec2(w, h), uv, angle, WHITE, Some(WHITE));
            } else {
                draw_rotated_solid_quad(
                    center,
                    vec2(w, h),
                    angle,
                    if is_ad_debris_id(prop.object_id) {
                        AD_DEBRIS_FILL
                    } else {
                        accent_col
                    },
                    Some(WHITE),
                );
            }
        }
    }
}

fn draw_projectile(tf: &StageTransform, proj: &Projectile, textures: &StageTextures) {
    let center = tf.pt(proj.pos);

    match &proj.visual {
        ProjectileVisual::UiProp {
            object_id,
            visual_size,
            is_spear,
            ..
        } => {
            let draw_size = vec2(
                (visual_size.x * tf.scale).max(8.0),
                (visual_size.y * tf.scale).max(8.0),
            );
            if *is_spear {
                let speed = (proj.vel.x * proj.vel.x + proj.vel.y * proj.vel.y).sqrt();
                if speed > 1.0 {
                    let back = vec2(-proj.vel.x / speed, -proj.vel.y / speed);
                    let perp = vec2(-back.y, back.x);
                    for offset in [-5.0 * tf.scale, 5.0 * tf.scale] {
                        let p0 = center + perp * offset + back * (16.0 * tf.scale);
                        let p1 = p0 + back * (38.0 * tf.scale);
                        line(
                            p0,
                            p1,
                            Stroke::new((2.0 * tf.scale).max(1.2), rgba(150, 255, 215, 165)),
                        );
                    }
                }
            }
            if let Some((tex, uv)) = textures.sprite_for(*object_id) {
                draw_rotated_uv_quad(tex, center, draw_size, uv, proj.rotation, WHITE, None);
            } else {
                draw_rotated_solid_quad(
                    center,
                    draw_size,
                    proj.rotation,
                    if is_ad_debris_id(*object_id) {
                        AD_DEBRIS_FILL
                    } else {
                        rgb(90, 210, 180)
                    },
                    Some(WHITE),
                );
            }
        }
    }
}

fn draw_particle(tf: &StageTransform, p: &dom_fighter_core::sim::Particle) {
    let max_ttl = p.max_ttl.max(1) as f32;
    let life = (p.ttl as f32 / max_ttl).clamp(0.0, 1.0);
    let age = 1.0 - life;
    let s = tf.scale;
    let px = (1.3 * s).max(1.0);
    let center = tf.pt(p.pos);
    let sz = (p.size * s).max(2.5);
    let vel = vec2(p.vel.x, p.vel.y);
    let speed = vel.length();
    let dir = if speed > 1.0 { vel / speed } else { Vec2::X };
    let nrm = vec2(-dir.y, dir.x);

    match p.kind {
        ParticleKind::Dust => draw_dust_puff(center, sz, px, age, life, dir, speed),
        ParticleKind::HitSpark => draw_hit_spark(center, sz, px, age, life, dir, nrm, speed),
        ParticleKind::BlockSpark => draw_block_spark(center, sz, px, age, life, dir, nrm, speed),
        ParticleKind::PropShard => draw_prop_shard(center, sz, px, age, life, vel),
    }
}

/// Stepped arcade pixel-art dust puff for jumps, landings, dashes, and ground impacts.
#[allow(clippy::too_many_arguments)]
fn draw_dust_puff(center: Vec2, sz: f32, px: f32, age: f32, life: f32, dir: Vec2, speed: f32) {
    // Expand quickly after spawn, then shrink away cleanly at the end of life.
    let scale_curve = if age < 0.3 {
        0.72 + (age / 0.3) * 0.58
    } else {
        1.30 * (life / 0.7).clamp(0.18, 1.0)
    };
    let r = (sz * 0.85 * scale_curve).max(2.0);
    let alpha = (life * 1.45).clamp(0.0, 1.0);

    // Subtle stepped octagonal puff polygon.
    let puff_poly = |rad: f32| -> Vec<Vec2> {
        let n = rad * 0.42;
        vec![
            center + vec2(-rad + n, -rad * 0.82),
            center + vec2(rad - n, -rad * 0.82),
            center + vec2(rad, -rad * 0.82 + n),
            center + vec2(rad, rad * 0.72 - n),
            center + vec2(rad - n, rad * 0.72),
            center + vec2(-rad + n, rad * 0.72),
            center + vec2(-rad, rad * 0.72 - n),
            center + vec2(-rad, -rad * 0.82 + n),
        ]
    };

    // Ink silhouette + 2-tone cel shading (warm cream top, cool slate bottom).
    fill_convex(&puff_poly(r + px * 0.75), fade(SPRITE_INK, alpha * 0.78));
    fill_convex(&puff_poly(r), fade(rgb(176, 180, 200), alpha * 0.92));
    // Lower shadow lip
    fill_rect(
        Rect::from_min_max(
            vec2(center.x - r * 0.65, center.y + r * 0.16),
            vec2(center.x + r * 0.65, center.y + r * 0.56),
        ),
        0.0,
        fade(rgb(122, 126, 152), alpha * 0.82),
    );
    // Warm cream top highlight cap
    fill_rect(
        Rect::from_min_max(
            vec2(center.x - r * 0.62, center.y - r * 0.68),
            vec2(center.x + r * 0.55, center.y - r * 0.08),
        ),
        0.0,
        fade(rgb(246, 240, 228), alpha * 0.92),
    );

    // Quick horizontal motion tick for fast takeoff/landing/dash puffs.
    if speed > 35.0 && age < 0.5 {
        let tail = center - dir * (r + px * 1.4);
        let tip = tail - dir * (r * 0.95);
        line(
            tail,
            tip,
            Stroke::new((px * 1.6).max(1.2), fade(rgb(246, 240, 228), alpha * 0.72)),
        );
    }
}

/// Inked velocity-aligned arcade diamond spike for melee and projectile hits.
#[allow(clippy::too_many_arguments)]
fn draw_hit_spark(
    center: Vec2,
    sz: f32,
    px: f32,
    age: f32,
    life: f32,
    dir: Vec2,
    nrm: Vec2,
    speed: f32,
) {
    let alpha = (life * 1.6).clamp(0.0, 1.0);
    let stretch = (1.5 + (speed / 240.0).min(1.6)) * (0.55 + life * 0.65);
    let len = (sz * stretch * 1.1).max(4.0);
    let hw = (sz * 0.42 * (0.45 + life * 0.65)).max(1.5);

    let outer = vec![
        center + dir * (len + px),
        center + nrm * (hw + px),
        center - dir * (len * 0.62 + px),
        center - nrm * (hw + px),
    ];
    let inner = vec![
        center + dir * len,
        center + nrm * hw,
        center - dir * (len * 0.62),
        center - nrm * hw,
    ];
    let core = vec![
        center + dir * (len * 0.68),
        center + nrm * (hw * 0.48),
        center - dir * (len * 0.35),
        center - nrm * (hw * 0.48),
    ];

    let rim_col = if age < 0.32 {
        rgb(255, 220, 72)
    } else if age < 0.68 {
        rgb(255, 142, 38)
    } else {
        rgb(218, 64, 34)
    };
    let core_col = if age < 0.42 {
        WHITE
    } else {
        rgb(255, 236, 128)
    };

    fill_convex(&outer, fade(SPRITE_INK, alpha));
    fill_convex(&inner, fade(rim_col, alpha));
    fill_convex(&core, fade(core_col, alpha));

    // Crisp 4-point pixel flash on fresh impacts for extra arcade punch.
    if age < 0.28 {
        draw_pixel_sparkle(center, sz * 1.15 * (1.0 - age), px * 0.85, rim_col);
    }
}

/// Inked electric cyan-white guard shard for blocked hits.
#[allow(clippy::too_many_arguments)]
fn draw_block_spark(
    center: Vec2,
    sz: f32,
    px: f32,
    age: f32,
    life: f32,
    dir: Vec2,
    nrm: Vec2,
    speed: f32,
) {
    let alpha = (life * 1.5).clamp(0.0, 1.0);
    let stretch = (1.15 + (speed / 260.0).min(1.1)) * (0.55 + life * 0.55);
    let len = (sz * stretch * 0.95).max(3.5);
    let hw = (sz * 0.58 * (0.5 + life * 0.55)).max(1.8);

    let outer = vec![
        center + dir * (len + px),
        center + nrm * (hw + px),
        center - dir * (len * 0.55 + px),
        center - nrm * (hw + px),
    ];
    let inner = vec![
        center + dir * len,
        center + nrm * hw,
        center - dir * (len * 0.55),
        center - nrm * hw,
    ];
    let core = vec![
        center + dir * (len * 0.62),
        center + nrm * (hw * 0.48),
        center - dir * (len * 0.28),
        center - nrm * (hw * 0.48),
    ];
    let rim_col = if age < 0.4 {
        rgb(108, 234, 255)
    } else {
        rgb(44, 152, 236)
    };

    fill_convex(&outer, fade(SPRITE_INK, alpha));
    fill_convex(&inner, fade(rim_col, alpha));
    fill_convex(&core, fade(WHITE, alpha));
    if age < 0.25 {
        draw_pixel_sparkle(center, sz * 0.95 * (1.0 - age), px * 0.78, rim_col);
    }
}

/// Tumbling inked pixel-art debris chip for broken DOM elements and pop-up ads.
fn draw_prop_shard(center: Vec2, sz: f32, px: f32, age: f32, life: f32, vel: Vec2) {
    let alpha = (life * 1.45).clamp(0.0, 1.0);
    let spin_dir = if vel.x >= 0.0 { 1.0 } else { -1.0 };
    let angle = age * 9.5 * spin_dir + (vel.y * 0.013);
    let (sin_a, cos_a) = angle.sin_cos();
    let rot = |dx: f32, dy: f32| -> Vec2 {
        vec2(
            center.x + dx * cos_a - dy * sin_a,
            center.y + dx * sin_a + dy * cos_a,
        )
    };
    let w = sz * 0.82;
    let h = sz * 0.56;
    let shape = |pad: f32| -> Vec<Vec2> {
        vec![
            rot(-w - pad, -h * 0.35 - pad * 0.5),
            rot(w * 0.75 + pad, -h - pad),
            rot(w + pad, h * 0.45 + pad * 0.5),
            rot(-w * 0.55 - pad, h + pad),
        ]
    };

    let (hi_col, lo_col) = if age < 0.22 {
        (WHITE, rgb(255, 224, 112))
    } else {
        (rgb(248, 246, 238), rgb(166, 178, 204))
    };

    fill_convex(&shape(px * 0.85), fade(SPRITE_INK, alpha));
    fill_convex(&shape(0.0), fade(lo_col, alpha));
    // Crisp bright top-left bevel face matching the cel-shaded sprite style.
    fill_convex(
        &[
            rot(-w, -h * 0.35),
            rot(w * 0.75, -h),
            rot(w * 0.15, h * 0.10),
            rot(-w * 0.55, h * 0.20),
        ],
        fade(hi_col, alpha),
    );

    if age < 0.24 {
        draw_pixel_sparkle(
            center,
            sz * 0.9 * (1.0 - age * 2.0).max(0.25),
            px * 0.75,
            rgb(255, 224, 96),
        );
    }
}

fn draw_dom_fragment(tf: &StageTransform, frag: &DomFragment, textures: &StageTextures) {
    let fade = (frag.ttl as f32 / 22.0).clamp(0.0, 1.0);
    let alpha = (255.0 * fade) as u8;
    if alpha == 0 {
        return;
    }
    let age_frames = frag.max_ttl.saturating_sub(frag.ttl);
    let center = tf.pt(frag.pos);
    let size = vec2(
        (frag.size.x * tf.scale).max(4.0),
        (frag.size.y * tf.scale).max(4.0),
    );
    let tint = rgba(255, 255, 255, alpha);
    let outline = if age_frames < 12 {
        // Brief bright gold-white fracture flash right when the element shatters.
        rgba(255, 232, 128, (235.0 * fade) as u8)
    } else {
        with_alpha(SPRITE_INK, (225.0 * fade) as u8)
    };

    if let Some((tex, base_uv)) = textures.sprite_for(frag.object_id) {
        let composed_uv = CoreRect::new(
            base_uv.x + frag.uv_rect.x * base_uv.w,
            base_uv.y + frag.uv_rect.y * base_uv.h,
            frag.uv_rect.w * base_uv.w,
            frag.uv_rect.h * base_uv.h,
        );
        draw_rotated_uv_quad(
            tex,
            center,
            size,
            composed_uv,
            frag.rotation,
            tint,
            Some(outline),
        );
    } else {
        let fallback_fill = rgba(195, 215, 240, (220.0 * fade) as u8);
        draw_rotated_solid_quad(center, size, frag.rotation, fallback_fill, Some(outline));
    }
}

/// A sprite's UV rect as a drawable rect that never samples past the texture edge.
fn clamped_uv(uv: CoreRect) -> Rect {
    Rect::from_min_max(
        vec2(uv.x, uv.y),
        vec2((uv.x + uv.w).min(1.0), (uv.y + uv.h).min(1.0)),
    )
}

fn draw_quad_outline(pts: [Vec2; 4], color: Color) {
    let stroke = Stroke::new(1.1, color);
    for i in 0..4 {
        line(pts[i], pts[(i + 1) % 4], stroke);
    }
}

fn draw_rotated_uv_quad(
    tex: &Texture2D,
    center: Vec2,
    size: Vec2,
    uv_rect: CoreRect,
    angle_rad: f32,
    tint: Color,
    outline: Option<Color>,
) {
    let pts = rotated_quad(center, size, angle_rad);
    textured_quad(tex, pts, clamped_uv(uv_rect), tint);
    if let Some(color) = outline {
        draw_quad_outline(pts, color);
    }
}

fn draw_rotated_solid_quad(
    center: Vec2,
    size: Vec2,
    angle_rad: f32,
    fill: Color,
    outline: Option<Color>,
) {
    let pts = rotated_quad(center, size, angle_rad);
    fill_convex(&pts, fill);
    if let Some(color) = outline {
        draw_quad_outline(pts, color);
    }
}

fn draw_arcade_hud(
    fonts: &Fonts,
    stage_rect: Rect,
    state: &MatchState,
    scale: f32,
    debug_hitboxes: bool,
) {
    let s = scale.clamp(0.65, 1.5);
    let pad = 18.0 * s;
    let top_y = stage_rect.top() + 14.0 * s;
    let timer_w = 72.0 * s;
    let bar_w = ((stage_rect.w - timer_w - pad * 3.0) * 0.5).max(120.0);
    let bar_h = 22.0 * s;

    // Center Arcade Timer Box
    let timer_rect = Rect::from_center_size(
        vec2(stage_rect.center().x, top_y + bar_h * 0.65),
        vec2(timer_w, bar_h * 1.45),
    );
    fill_and_stroke_rect(
        timer_rect,
        6.0,
        rgba(14, 18, 28, 230),
        Stroke::new(2.0, rgb(245, 200, 75)),
        Border::Inside,
    );
    fonts.draw(
        format!("{:02}", state.remaining_seconds()),
        timer_rect.center(),
        Align::Center,
        mono(22.0 * s),
        rgb(255, 225, 95),
    );
    fonts.draw(
        format!("ROUND {}", state.round_number),
        vec2(timer_rect.center().x, timer_rect.bottom() + 4.0 * s),
        Align::CenterTop,
        mono(11.0 * s),
        rgb(210, 220, 240),
    );

    // Health bars: P1 and P2 either side of the timer, or with more players up to two per side.
    let players = state.fighters.len();
    let per_side = players.div_ceil(2);
    let slot_w = (bar_w - pad * (per_side as f32 - 1.0)) / per_side as f32;
    for (slot, f) in state.fighters.iter().enumerate() {
        let on_left = slot < per_side;
        let x = if on_left {
            stage_rect.left() + pad + slot as f32 * (slot_w + pad)
        } else {
            stage_rect.right() - pad - slot_w - (players - 1 - slot) as f32 * (slot_w + pad)
        };
        let rect = Rect::from_min_size(vec2(x, top_y), vec2(slot_w, bar_h));
        let border = if players > 2 {
            player_color(f.slot)
        } else {
            rgb(230, 235, 245)
        };
        draw_health_bar(fonts, rect, f, on_left, s, state.is_cpu(slot), border);
        if players > 2 && f.status == FighterStatus::Ko {
            fill_rect(rect, 4.0, rgba(12, 16, 26, 190));
            fonts.draw("OUT", rect.center(), Align::Center, mono(14.0 * s), border);
        }
    }

    // Center Round / Match Banner
    match state.phase {
        RoundPhase::Intro { .. } => {
            draw_center_banner(
                fonts,
                stage_rect,
                &format!("ROUND {} — READY?", state.round_number),
                &state.manifest.title,
                s,
            );
        }
        RoundPhase::MatchOver { winner_slot } => {
            let winner = &state.fighters[winner_slot as usize];
            let who = if state.is_cpu(winner_slot as usize) {
                "CPU".to_string()
            } else {
                format!("PLAYER {}", winner_slot + 1)
            };
            let toggle_hint = if state.fighters.len() == 2 {
                "  |  [F2] Toggle CPU/2P"
            } else {
                ""
            };
            draw_center_banner(
                fonts,
                stage_rect,
                &format!("{who} ({}) WINS!", winner.department.display_name()),
                &format!("[R] / Start: Rematch  |  [Esc] / Ⓑ: Character Select{toggle_hint}"),
                s,
            );
        }
        _ => {}
    }

    // Bottom Controls & Status Legend Strip
    let footer_h = 22.0 * s;
    let footer_rect = Rect::from_min_size(
        vec2(stage_rect.left(), stage_rect.bottom() - footer_h),
        vec2(stage_rect.w, footer_h),
    );
    fill_rect(footer_rect, 0.0, rgba(10, 14, 22, 205));
    let mode_txt = match state.fighters.len() {
        2 if state.is_cpu(1) => "[F2] 1P vs CPU".to_string(),
        2 => "[F2] LOCAL 2P (Arrows + ,./;)".to_string(),
        n => format!("{n}P FREE-FOR-ALL"),
    };
    let hb_txt = if debug_hitboxes { "ON" } else { "OFF" };
    let legend = format!(
        "P1: A/D Move | W/Space Jump(x2) | S+S Drop | J/K Attack (Swing Bar) | L Special | U/E Rip, hold to charge throw + aim   ||   {mode_txt} | [F3] Hitboxes:{hb_txt} | [F4] Fighter | [R] Reset | [Esc] Menu ({FIXED_HZ:.0}Hz)"
    );
    fonts.draw(
        legend,
        footer_rect.center(),
        Align::Center,
        mono((10.5 * s).clamp(9.0, 13.0)),
        rgb(185, 205, 230),
    );
}

fn draw_health_bar(
    fonts: &Fonts,
    rect: Rect,
    f: &FighterState,
    align_right_to_center: bool,
    s: f32,
    is_cpu: bool,
    border: Color,
) {
    fill_and_stroke_rect(
        rect,
        4.0,
        rgba(24, 16, 24, 225),
        Stroke::new(2.0, border),
        Border::Outside,
    );

    let hp_pct = (f.hp / f.max_hp).clamp(0.0, 1.0);
    let disp_pct = (f.display_hp / f.max_hp).clamp(0.0, 1.0);

    let sub_rect = |pct: f32| -> Rect {
        let w = rect.w * pct;
        if align_right_to_center {
            // Drain toward center (classic SF2 style!)
            Rect::from_min_size(vec2(rect.right() - w, rect.top()), vec2(w, rect.h))
        } else {
            Rect::from_min_size(rect.min(), vec2(w, rect.h))
        }
    };

    // Delayed yellow damage trail
    fill_rect(sub_rect(disp_pct), 3.0, rgb(245, 195, 55));

    // Live health fill
    let hp_col = if hp_pct > 0.35 {
        rgb(55, 225, 130)
    } else {
        rgb(250, 75, 85)
    };
    fill_rect(sub_rect(hp_pct), 3.0, hp_col);

    // Department label + Round Win stars + Tech Meter mini-bar
    let stars = "★".repeat(f.rounds_won as usize);
    let role_prefix = player_tag(f.slot, is_cpu);
    let label = if align_right_to_center {
        format!("{role_prefix}: {}  {stars}", f.department.display_name())
    } else {
        format!("{stars}  {} :{role_prefix}", f.department.display_name())
    };
    let (label_pos, align) = if align_right_to_center {
        (vec2(rect.left(), rect.bottom() + 4.0 * s), Align::LeftTop)
    } else {
        (vec2(rect.right(), rect.bottom() + 4.0 * s), Align::RightTop)
    };

    // Drop shadow behind HUD label so it's readable over bright white web pages!
    let label_bg = Rect::from_min_size(
        vec2(rect.left(), rect.bottom() + 2.0 * s),
        vec2(rect.w, 19.0 * s),
    );
    fill_rect(label_bg, 3.0, rgba(12, 16, 26, 175));
    fonts.draw(
        label,
        label_pos + vec2(if align_right_to_center { 6.0 } else { -6.0 }, 1.0),
        align,
        mono(12.5 * s),
        WHITE,
    );

    // Special-move cooldown gauge, on the opposite end of the label strip
    let gauge_w = (rect.w * 0.30).min(140.0 * s);
    let gauge_h = 9.0 * s;
    let gauge_x = if align_right_to_center {
        label_bg.right() - gauge_w - 6.0 * s
    } else {
        label_bg.left() + 6.0 * s
    };
    let gauge = Rect::from_min_size(
        vec2(gauge_x, label_bg.center().y - gauge_h * 0.5),
        vec2(gauge_w, gauge_h),
    );
    let ready = f.special_ready();
    let progress = f.special_cooldown_progress();
    fill_and_stroke_rect(
        gauge,
        2.0,
        rgba(30, 34, 48, 230),
        Stroke::new(1.0, rgb(120, 130, 155)),
        Border::Outside,
    );
    let fill = Rect::from_min_size(gauge.min(), vec2(gauge.w * progress, gauge.h));
    let fill_col = if ready {
        rgb(255, 205, 70)
    } else {
        rgb(95, 140, 220)
    };
    fill_rect(fill, 2.0, fill_col);
    let sp_txt = if ready {
        "SPECIAL READY".to_string()
    } else {
        format!("SP {:.1}s", f.special_cooldown_frames as f32 / FIXED_HZ)
    };
    fonts.draw(
        sp_txt,
        gauge.center(),
        Align::Center,
        mono((8.5 * s).max(7.5)),
        if ready { rgb(40, 28, 8) } else { WHITE },
    );
}

fn draw_center_banner(fonts: &Fonts, stage_rect: Rect, headline: &str, subline: &str, s: f32) {
    let box_rect = Rect::from_center_size(
        vec2(stage_rect.center().x, stage_rect.center().y - 24.0 * s),
        vec2((540.0 * s).min(stage_rect.w * 0.88), 86.0 * s),
    );
    fill_and_stroke_rect(
        box_rect,
        8.0,
        rgba(12, 16, 28, 232),
        Stroke::new(2.5, rgb(80, 215, 255)),
        Border::Inside,
    );
    fonts.draw(
        headline,
        vec2(box_rect.center().x, box_rect.center().y - 12.0 * s),
        Align::Center,
        mono(22.0 * s),
        rgb(255, 220, 75),
    );
    fonts.draw(
        subline,
        vec2(box_rect.center().x, box_rect.center().y + 18.0 * s),
        Align::Center,
        mono(12.0 * s),
        rgb(190, 215, 240),
    );
}
