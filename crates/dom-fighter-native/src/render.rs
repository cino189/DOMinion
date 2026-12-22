use crate::fighter_sprites::FighterSprites;
use dom_fighter_core::fighter::{
    Department, FighterState, FighterStatus, HeldProp, HeldPropKind, MoveKind, Pose,
    COMPLIANCE_TRAINING_FRAMES, PERFECT_THROW_POWER, is_perfect_throw_power,
};
use dom_fighter_core::math::{Rect as CoreRect, Vec2 as CoreVec2};
use dom_fighter_core::sim::{
    is_ad_debris_id, AdPopup, DomFragment, MatchState, ParticleKind, Projectile,
    ProjectileVisual, RoundPhase, FIXED_HZ,
};
use dom_fighter_core::ObjectRole;
use egui::{
    Align2, Color32, CornerRadius, FontFamily, FontId, Mesh, Painter, Pos2, Rect, Stroke,
    StrokeKind, TextureHandle, Vec2,
};
use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

pub struct StageTextures {
    pub background: Option<TextureHandle>,
    pub object_sprites: HashMap<u32, TextureHandle>,
    pub object_sub_uvs: HashMap<u32, (u32, CoreRect)>,
    pub fighters: Option<FighterSprites>,
}

impl StageTextures {
    pub fn sprite_for(&self, object_id: u32) -> Option<(egui::TextureId, CoreRect)> {
        if let Some(&(src_id, uv)) = self.object_sub_uvs.get(&object_id) {
            let tex = self.object_sprites.get(&src_id)?;
            return Some((tex.id(), uv));
        }
        let tex = self.object_sprites.get(&object_id)?;
        Some((tex.id(), CoreRect::new(0.0, 0.0, 1.0, 1.0)))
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
        let scale = (avail.width() / stage_w)
            .min(avail.height() / stage_h)
            .max(0.1);
        let draw_w = stage_w * scale;
        let draw_h = stage_h * scale;
        let left = avail.center().x - draw_w * 0.5;
        let top = avail.center().y - draw_h * 0.5;

        let shake_offset = if shake_mag > 0.2 {
            let sx = ((tick as f32 * 1.9).sin()) * shake_mag * scale;
            let sy = ((tick as f32 * 2.7).cos()) * shake_mag * 0.7 * scale;
            Vec2::new(sx, sy)
        } else {
            Vec2::ZERO
        };

        Self {
            canvas_rect: Rect::from_min_size(Pos2::new(left, top), Vec2::new(draw_w, draw_h)),
            scale,
            shake_offset,
        }
    }

    pub fn pt(&self, p: CoreVec2) -> Pos2 {
        Pos2::new(
            self.canvas_rect.left() + p.x * self.scale + self.shake_offset.x,
            self.canvas_rect.top() + p.y * self.scale + self.shake_offset.y,
        )
    }

    pub fn rect(&self, r: CoreRect) -> Rect {
        let min = self.pt(CoreVec2::new(r.x, r.y));
        Rect::from_min_size(min, Vec2::new(r.w * self.scale, r.h * self.scale))
    }
}

pub fn draw_match(
    painter: &Painter,
    avail: Rect,
    state: &MatchState,
    textures: &StageTextures,
    debug_hitboxes: bool,
) {
    // Letterbox backdrop
    painter.rect_filled(avail, CornerRadius::ZERO, Color32::from_rgb(12, 15, 22));

    let tf = StageTransform::from_viewport(
        avail,
        state.manifest.viewport_width,
        state.manifest.viewport_height,
        state.screen_shake,
        state.tick_count,
    );
    let stage_rect = tf.canvas_rect.translate(tf.shake_offset);

    // 1. Captured Page Background
    if let Some(ref bg_tex) = textures.background {
        painter.image(
            bg_tex.id(),
            stage_rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        painter.rect_filled(
            stage_rect,
            CornerRadius::ZERO,
            Color32::from_rgb(24, 30, 44),
        );
    }

    // Subtle arena floor baseline
    let floor_y = state.effective_floor_y();
    let floor_left = tf.pt(CoreVec2::new(0.0, floor_y));
    let floor_right = tf.pt(CoreVec2::new(state.manifest.viewport_width, floor_y));
    painter.line_segment(
        [floor_left, floor_right],
        Stroke::new(
            2.0 * tf.scale.max(0.6),
            Color32::from_rgba_unmultiplied(60, 190, 255, 85),
        ),
    );

    // 2. Cropped Static DOM Elements (Platforms, attached ProjectileAmmo, HazardProps) & Ghost Slots
    for obj in &state.objects {
        if obj.locked_in_parent {
            continue;
        }
        let orig_screen_r = tf.rect(obj.original_rect());
        if (!obj.intact || obj.dislodged) && obj.data.parent_id.is_none() {
            // Ghost DOM slot showing where an element was ripped out, dislodged, or smashed!
            painter.rect(
                orig_screen_r,
                CornerRadius::same(3),
                Color32::from_rgba_unmultiplied(15, 22, 34, 70),
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 150, 190, 90)),
                StrokeKind::Inside,
            );
        }

        if obj.intact && !obj.dislodged {
            let screen_r = tf.rect(obj.world_rect());
            if let Some((tex_id, uv)) = textures.sprite_for(obj.data.id) {
                let tint = if obj.data.role == ObjectRole::HazardProp
                    && obj.hp < obj.data.physics.max_hp
                {
                    let ratio = (obj.hp / obj.data.physics.max_hp).clamp(0.25, 1.0);
                    let gb = (255.0 * ratio) as u8;
                    Color32::from_rgb(255, gb, gb)
                } else {
                    Color32::WHITE
                };
                painter.image(
                    tex_id,
                    screen_r,
                    Rect::from_min_max(
                        Pos2::new(uv.x, uv.y),
                        Pos2::new((uv.x + uv.w).min(1.0), (uv.y + uv.h).min(1.0)),
                    ),
                    tint,
                );
            } else {
                let fill = match obj.data.role {
                    ObjectRole::Platform => Color32::from_rgba_unmultiplied(45, 70, 110, 210),
                    ObjectRole::ProjectileAmmo => {
                        Color32::from_rgba_unmultiplied(50, 175, 145, 220)
                    }
                    ObjectRole::HazardProp => Color32::from_rgba_unmultiplied(125, 70, 65, 220),
                };
                painter.rect_filled(screen_r, CornerRadius::same(4), fill);
            }

            // Distinct arcade platform rail along the top edge of jumpable DOM elements
            if obj.data.physics.solid {
                let y = screen_r.top();
                let x0 = screen_r.left() + 1.0;
                let x1 = screen_r.right() - 1.0;
                painter.line_segment(
                    [Pos2::new(x0, y + 1.0), Pos2::new(x1, y + 1.0)],
                    Stroke::new(
                        (4.5 * tf.scale).max(2.5),
                        Color32::from_rgba_unmultiplied(45, 195, 255, 65),
                    ),
                );
                painter.line_segment(
                    [Pos2::new(x0, y), Pos2::new(x1, y)],
                    Stroke::new(
                        (2.2 * tf.scale).max(1.4),
                        Color32::from_rgba_unmultiplied(115, 235, 255, 210),
                    ),
                );
            }

            // Health bar on damaged HazardProps (e.g., data tables)
            if obj.data.role == ObjectRole::HazardProp && obj.hp < obj.data.physics.max_hp {
                let pct = (obj.hp / obj.data.physics.max_hp).clamp(0.0, 1.0);
                let bar_bg = Rect::from_min_size(
                    Pos2::new(screen_r.left() + 4.0, screen_r.top() - 8.0 * tf.scale),
                    Vec2::new(
                        (screen_r.width() - 8.0).max(20.0),
                        (5.0 * tf.scale).max(3.0),
                    ),
                );
                painter.rect_filled(
                    bar_bg,
                    CornerRadius::same(2),
                    Color32::from_black_alpha(180),
                );
                let bar_fg = Rect::from_min_size(
                    bar_bg.min,
                    Vec2::new(bar_bg.width() * pct, bar_bg.height()),
                );
                painter.rect_filled(
                    bar_fg,
                    CornerRadius::same(2),
                    Color32::from_rgb(255, 115, 70),
                );
            }

            if debug_hitboxes {
                let dbg_color = match obj.data.role {
                    ObjectRole::Platform => Color32::from_rgb(60, 235, 110),
                    ObjectRole::ProjectileAmmo => Color32::from_rgb(255, 220, 65),
                    ObjectRole::HazardProp => Color32::from_rgb(255, 135, 55),
                };
                painter.rect_stroke(
                    screen_r,
                    CornerRadius::ZERO,
                    Stroke::new(1.5, dbg_color),
                    StrokeKind::Inside,
                );
            }
        }
    }

    // 4. Fighters
    for slot in 0..2 {
        let f = &state.fighters[slot];
        let opp_x = state.fighters[1 - slot].pos.x;
        let raw = state.buffers[slot].current();
        let holding_back = if opp_x >= f.pos.x {
            raw.left
        } else {
            raw.right
        };
        draw_fighter(
            painter,
            &tf,
            f,
            holding_back,
            textures,
            state.p2_ai_enabled && slot == 1,
            true,
        );

        if debug_hitboxes {
            if let Some(hurt) = f.hurtbox() {
                painter.rect_stroke(
                    tf.rect(hurt.rect),
                    CornerRadius::ZERO,
                    Stroke::new(2.0, Color32::from_rgb(70, 155, 255)),
                    StrokeKind::Inside,
                );
            }
            if let Some(hb) = f.active_hitbox() {
                let hbr = tf.rect(hb.rect);
                painter.rect(
                    hbr,
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(255, 50, 65, 95),
                    Stroke::new(2.0, Color32::from_rgb(255, 60, 75)),
                    StrokeKind::Inside,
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
        let draw_size = Vec2::new(
            (obj.dynamic_size.x * tf.scale).max(8.0),
            (obj.dynamic_size.y * tf.scale).max(8.0),
        );
        let rim = if obj.hazard_owner.is_some() {
            Some(Color32::from_rgba_unmultiplied(255, 175, 65, 235))
        } else if debug_hitboxes {
            Some(Color32::from_rgb(255, 220, 65))
        } else {
            Some(Color32::from_rgba_unmultiplied(145, 230, 255, 155))
        };
        if let Some((tex_id, uv)) = textures.sprite_for(obj.data.id) {
            draw_rotated_uv_quad(
                painter,
                tex_id,
                center,
                draw_size,
                uv,
                obj.rotation,
                Color32::WHITE,
                rim,
            );
        } else {
            let fill = if is_ad_debris_id(obj.data.id) {
                AD_DEBRIS_FILL
            } else {
                Color32::from_rgba_unmultiplied(55, 180, 150, 230)
            };
            draw_rotated_solid_quad(painter, center, draw_size, obj.rotation, fill, rim);
        }
    }

    // 5. Projectiles (including spinning cropped UI elements & chart-bar spears!)
    for proj in &state.projectiles {
        draw_projectile(painter, &tf, proj, textures);
        if debug_hitboxes {
            painter.rect_stroke(
                tf.rect(proj.rect()),
                CornerRadius::ZERO,
                Stroke::new(1.5, Color32::from_rgb(255, 70, 90)),
                StrokeKind::Inside,
            );
        }
    }

    // 5b. UV-Sliced Shattered DOM Sprite Fragments (rotating, bouncing sub-quads)
    for frag in &state.fragments {
        draw_dom_fragment(painter, &tf, frag, textures);
    }

    // 5c. Marketing pop-up ads, drawn over everything on the stage.
    for popup in &state.ad_popups {
        draw_ad_popup(painter, &tf, popup, state.tick_count);
    }

    // 6. Particles & Callouts
    for p in &state.particles {
        draw_particle(painter, &tf, p);
    }

    for c in &state.callouts {
        let [r, g, b, _] = c.color_rgba;
        let alpha = ((c.ttl as f32 / 20.0).clamp(0.0, 1.0) * 255.0) as u8;
        let pos = tf.pt(c.pos);
        let font = FontId::new((18.0 * tf.scale).clamp(13.0, 28.0), FontFamily::Monospace);
        let ink = Color32::from_rgba_unmultiplied(
            SPRITE_INK.r(),
            SPRITE_INK.g(),
            SPRITE_INK.b(),
            alpha,
        );
        let off = (1.8 * tf.scale).max(1.2);
        for d in [
            Vec2::new(-off, 0.0),
            Vec2::new(off, 0.0),
            Vec2::new(0.0, -off),
            Vec2::new(0.0, off),
            Vec2::new(off, off),
        ] {
            painter.text(pos + d, Align2::CENTER_CENTER, &c.text, font.clone(), ink);
        }
        painter.text(
            pos,
            Align2::CENTER_CENTER,
            &c.text,
            font,
            Color32::from_rgba_unmultiplied(r, g, b, alpha),
        );
    }

    // 7. Arcade HUD & Phase Banners
    draw_arcade_hud(painter, stage_rect, state, tf.scale, debug_hitboxes);
}

/// Pieces of a shattered Marketing pop-up: white-pink ad card stock.
const AD_DEBRIS_FILL: Color32 = Color32::from_rgb(255, 232, 244);

/// Ad copy and header colour for each pop-up variant.
fn ad_popup_style(variant: u8) -> (&'static str, &'static str, &'static str, Color32) {
    match variant % 4 {
        0 => ("LIMITED TIME OFFER!", "50% OFF SYNERGY", "BUY NOW", Color32::from_rgb(235, 60, 120)),
        1 => ("SUBSCRIBE NOW", "Join 10,000+ thought leaders", "SUBSCRIBE", Color32::from_rgb(70, 120, 235)),
        2 => ("CONGRATULATIONS!", "You won a free webinar", "CLAIM", Color32::from_rgb(245, 160, 30)),
        _ => ("DON'T MISS OUT", "Only 3 seats left!", "REGISTER", Color32::from_rgb(140, 70, 220)),
    }
}

/// A translucent browser-style ad pop-up with a header, copy, a call-to-action button, the [X]
/// close box (its hit area matches `AdPopup::close_rect`) and a bar showing how long it stays up.
fn draw_ad_popup(painter: &Painter, tf: &StageTransform, p: &AdPopup, tick: u64) {
    let s = tf.scale;
    let shake = if p.shake > 0 {
        let k = if tick.is_multiple_of(2) { 1.0 } else { -1.0 };
        Vec2::new(k * p.shake as f32 * 0.6 * s, 0.0)
    } else {
        Vec2::ZERO
    };
    let r = tf.rect(p.rect()).translate(shake);
    // Pop in over 6 frames, fade out over the last 24.
    let age = p.max_ttl.saturating_sub(p.ttl);
    let fade = (age as f32 / 6.0).min(p.ttl as f32 / 24.0).clamp(0.0, 1.0);
    let a = |v: f32| (v * fade).round().clamp(0.0, 255.0) as u8;
    let (title, copy, cta, header_col) = ad_popup_style(p.variant);
    let rgba = |c: Color32, al: f32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a(al));

    let grow = 0.85 + 0.15 * (age as f32 / 6.0).min(1.0);
    let r = Rect::from_center_size(r.center(), r.size() * grow);

    // Drop shadow, window body, header strip.
    painter.rect_filled(
        r.translate(Vec2::splat(5.0 * s)),
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(0, 0, 0, a(70.0)),
    );
    painter.rect(
        r,
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(252, 250, 255, a(205.0)),
        Stroke::new((2.0 * s).max(1.2), rgba(header_col, 235.0)),
        StrokeKind::Inside,
    );
    let header_h = (30.0 * s).max(14.0);
    let header = Rect::from_min_size(r.min, Vec2::new(r.width(), header_h));
    painter.rect_filled(header, CornerRadius::same(8), rgba(header_col, 225.0));

    let title_font = FontId::new((15.0 * s).clamp(9.0, 24.0), FontFamily::Proportional);
    painter.text(
        Pos2::new(header.left() + 10.0 * s, header.center().y),
        Align2::LEFT_CENTER,
        title,
        title_font,
        Color32::from_rgba_unmultiplied(255, 255, 255, a(255.0)),
    );

    // [X] close button, matching the sim's close_rect.
    let close = tf.rect(p.close_rect()).translate(shake);
    let close = Rect::from_center_size(
        r.center() + (close.center() - tf.rect(p.rect()).translate(shake).center()) * grow,
        close.size() * grow,
    );
    painter.rect(
        close,
        CornerRadius::same(4),
        Color32::from_rgba_unmultiplied(255, 255, 255, a(235.0)),
        Stroke::new(1.2, Color32::from_rgba_unmultiplied(40, 40, 50, a(220.0))),
        StrokeKind::Inside,
    );
    let pad = close.width() * 0.28;
    let x_stroke = Stroke::new((2.2 * s).max(1.3), Color32::from_rgba_unmultiplied(40, 40, 50, a(255.0)));
    painter.line_segment(
        [close.min + Vec2::splat(pad), close.max - Vec2::splat(pad)],
        x_stroke,
    );
    painter.line_segment(
        [
            Pos2::new(close.right() - pad, close.top() + pad),
            Pos2::new(close.left() + pad, close.bottom() - pad),
        ],
        x_stroke,
    );

    // Copy and call-to-action.
    let body_top = header.bottom();
    let copy_font = FontId::new((14.0 * s).clamp(8.0, 22.0), FontFamily::Proportional);
    painter.text(
        Pos2::new(r.center().x, body_top + (r.bottom() - body_top) * 0.30),
        Align2::CENTER_CENTER,
        copy,
        copy_font,
        Color32::from_rgba_unmultiplied(35, 35, 50, a(255.0)),
    );
    let btn = Rect::from_center_size(
        Pos2::new(r.center().x, body_top + (r.bottom() - body_top) * 0.66),
        Vec2::new(r.width() * 0.46, (26.0 * s).max(12.0)),
    );
    let pulse = 0.85 + 0.15 * ((tick as f32) * 0.25).sin();
    painter.rect_filled(btn, CornerRadius::same(5), rgba(header_col, 240.0 * pulse));
    painter.text(
        btn.center(),
        Align2::CENTER_CENTER,
        cta,
        FontId::new((13.0 * s).clamp(8.0, 20.0), FontFamily::Monospace),
        Color32::from_rgba_unmultiplied(255, 255, 255, a(255.0)),
    );

    // Time left before the ad goes away by itself.
    let pct = p.ttl as f32 / p.max_ttl.max(1) as f32;
    let bar = Rect::from_min_size(
        Pos2::new(r.left() + 6.0 * s, r.bottom() - 7.0 * s),
        Vec2::new((r.width() - 12.0 * s) * pct, (3.0 * s).max(2.0)),
    );
    painter.rect_filled(bar, CornerRadius::same(1), rgba(header_col, 200.0));

    // Cracks once it has taken a hit.
    if p.hp < 2 {
        let crack = Stroke::new((1.6 * s).max(1.0), Color32::from_rgba_unmultiplied(60, 60, 70, a(200.0)));
        let c = r.center();
        let pts = [
            c + Vec2::new(-r.width() * 0.32, -r.height() * 0.05),
            c + Vec2::new(-r.width() * 0.08, r.height() * 0.08),
            c + Vec2::new(r.width() * 0.05, -r.height() * 0.12),
            c + Vec2::new(r.width() * 0.30, r.height() * 0.10),
        ];
        for w in pts.windows(2) {
            painter.line_segment([w[0], w[1]], crack);
        }
    }
}

pub(crate) fn department_palette(dept: Department) -> (Color32, Color32, Color32) {
    match dept {
        // (primary outfit, accent/tie/visor, aura)
        Department::Engineering => (
            Color32::from_rgb(32, 46, 74),
            Color32::from_rgb(65, 225, 255),
            Color32::from_rgb(90, 240, 255),
        ),
        Department::Finance => (
            Color32::from_rgb(28, 68, 52),
            Color32::from_rgb(95, 240, 150),
            Color32::from_rgb(245, 210, 85),
        ),
        Department::Sales => (
            Color32::from_rgb(40, 62, 130),
            Color32::from_rgb(255, 195, 55),
            Color32::from_rgb(255, 160, 50),
        ),
        Department::HrLegal => (
            Color32::from_rgb(54, 42, 62),
            Color32::from_rgb(245, 85, 110),
            Color32::from_rgb(200, 150, 255),
        ),
        Department::Corporate => (
            Color32::from_rgb(30, 31, 38),
            Color32::from_rgb(230, 190, 90),
            Color32::from_rgb(255, 215, 120),
        ),
        Department::Marketing => (
            Color32::from_rgb(215, 70, 45),
            Color32::from_rgb(245, 245, 245),
            Color32::from_rgb(255, 95, 160),
        ),
    }
}

/// Draws a standalone fighter (sprite or procedural fallback, plus its P1/P2/CPU tag) outside a
/// match, e.g. on the character select screen.
pub(crate) fn draw_fighter_preview(
    painter: &Painter,
    tf: &StageTransform,
    f: &FighterState,
    textures: &StageTextures,
    is_cpu: bool,
    show_tag: bool,
) {
    draw_fighter(painter, tf, f, false, textures, is_cpu, show_tag);
}

fn draw_fighter(
    painter: &Painter,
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
    painter.rect_filled(
        Rect::from_center_size(
            Pos2::new(foot_pt.x, foot_pt.y + 2.0 * s),
            Vec2::new(body.width() * 0.9, (6.0 * s).max(3.0)),
        ),
        CornerRadius::same(4),
        Color32::from_black_alpha(115),
    );

    // Parry / Hit flash override
    let flash_white =
        matches!(f.status, FighterStatus::Hitstun { frames_left } if frames_left % 4 >= 2);
    let main_fill = if flash_white {
        Color32::from_rgb(255, 240, 240)
    } else {
        suit_col
    };

    let sprites = textures.fighters.as_ref().filter(|fs| fs.has(f));
    if let Some(fs) = sprites {
        fs.draw(painter, tf, f, pose, flash_white);
        if pose == Pose::Ko {
            return;
        }
    }

    if pose == Pose::Ko {
        // Knocked down horizontal silhouette
        let ko_rect = Rect::from_center_size(
            Pos2::new(foot_pt.x, foot_pt.y - 14.0 * s),
            Vec2::new(body.height() * 0.92, 26.0 * s),
        );
        painter.rect(
            ko_rect,
            CornerRadius::same(6),
            main_fill,
            Stroke::new(2.0, accent_col),
            StrokeKind::Inside,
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
        Pos2::new(body.left() + 3.0 * s, body.top() + 24.0 * s + bob),
        Pos2::new(body.right() - 3.0 * s, body.bottom() - 22.0 * s),
    );
    // Head + Department signature accessory
    let head_r = (13.5 * s).max(6.0);
    let head_center = Pos2::new(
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
                Pos2::new(lx - leg_w * 0.5, body.bottom() - leg_h),
                Vec2::new(leg_w, leg_h),
            );
            painter.rect_filled(
                leg_rect,
                CornerRadius::same(3),
                Color32::from_rgb(24, 28, 38),
            );
        }

        painter.rect(
            torso_rect,
            CornerRadius::same(6),
            main_fill,
            Stroke::new((2.0 * s).max(1.2), accent_col),
            StrokeKind::Inside,
        );

        // Corporate Tie / Tech Zipper strip
        let tie_x = torso_rect.center().x + dir * 4.0 * s;
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(tie_x - 3.0 * s, torso_rect.top() + 4.0 * s),
                Vec2::new((6.0 * s).max(2.5), torso_rect.height() * 0.65),
            ),
            CornerRadius::same(2),
            accent_col,
        );

        painter.circle(
            head_center,
            head_r,
            if flash_white {
                Color32::WHITE
            } else {
                Color32::from_rgb(238, 206, 182)
            },
            Stroke::new(1.5, Color32::from_rgb(25, 30, 42)),
        );

        match f.department {
            Department::Engineering => {
                // Hoodie cowl + glowing cyan glasses
                let visor = Rect::from_center_size(
                    Pos2::new(head_center.x + dir * 5.0 * s, head_center.y - 1.0 * s),
                    Vec2::new(13.0 * s, 5.5 * s),
                );
                painter.rect_filled(visor, CornerRadius::same(2), accent_col);
            }
            Department::Finance => {
                // Green banker's visor brim
                let brim = Rect::from_center_size(
                    Pos2::new(head_center.x + dir * 6.0 * s, head_center.y - 5.5 * s),
                    Vec2::new(18.0 * s, 5.0 * s),
                );
                painter.rect_filled(brim, CornerRadius::same(2), Color32::from_rgb(50, 220, 120));
            }
            Department::Sales => {
                // Slick pompadour hair + headset mic
                let hair = Rect::from_center_size(
                    Pos2::new(head_center.x, head_center.y - head_r * 0.82),
                    Vec2::new(head_r * 1.6, 7.0 * s),
                );
                painter.rect_filled(hair, CornerRadius::same(3), Color32::from_rgb(45, 32, 24));
            }
            Department::HrLegal => {
                // Sharp frames + policy badge
                let glasses = Rect::from_center_size(
                    Pos2::new(head_center.x + dir * 5.0 * s, head_center.y - 1.0 * s),
                    Vec2::new(12.0 * s, 4.5 * s),
                );
                painter.rect_stroke(
                    glasses,
                    CornerRadius::same(1),
                    Stroke::new(1.5, accent_col),
                    StrokeKind::Inside,
                );
            }
            Department::Corporate => {
                // Slicked-back silver hair
                let hair = Rect::from_center_size(
                    Pos2::new(head_center.x - dir * 2.0 * s, head_center.y - head_r * 0.78),
                    Vec2::new(head_r * 1.9, 6.0 * s),
                );
                painter.rect_filled(hair, CornerRadius::same(3), Color32::from_rgb(185, 190, 200));
            }
            Department::Marketing => {
                // Swept-up brown quiff
                let quiff = Rect::from_center_size(
                    Pos2::new(head_center.x + dir * 3.0 * s, head_center.y - head_r * 0.85),
                    Vec2::new(head_r * 1.7, 8.0 * s),
                );
                painter.rect_filled(quiff, CornerRadius::same(4), Color32::from_rgb(95, 60, 40));
            }
        }

        // Pose-specific arms / guard shield / attack streak
        match pose {
            Pose::Block => {
                let shield_col = Color32::from_rgba_unmultiplied(200, 220, 255, 95);
                let guard_rect = Rect::from_center_size(
                    Pos2::new(
                        torso_rect.center().x + dir * 18.0 * s,
                        torso_rect.center().y,
                    ),
                    Vec2::new(14.0 * s, torso_rect.height() * 1.15),
                );
                painter.rect(
                    guard_rect,
                    CornerRadius::same(5),
                    shield_col,
                    Stroke::new(2.0, aura_col),
                    StrokeKind::Inside,
                );
            }
            Pose::LightAttack => {
                let arm_rect = Rect::from_center_size(
                    Pos2::new(
                        torso_rect.center().x + dir * 34.0 * s,
                        torso_rect.top() + 12.0 * s,
                    ),
                    Vec2::new(42.0 * s, 11.0 * s),
                );
                painter.rect_filled(arm_rect, CornerRadius::same(4), accent_col);
            }
            Pose::HeavySpecial => {
                let slash_rect = Rect::from_center_size(
                    Pos2::new(
                        torso_rect.center().x + dir * 42.0 * s,
                        torso_rect.center().y - 4.0 * s,
                    ),
                    Vec2::new(58.0 * s, 24.0 * s),
                );
                painter.rect(
                    slash_rect,
                    CornerRadius::same(6),
                    Color32::from_rgba_unmultiplied(aura_col.r(), aura_col.g(), aura_col.b(), 155),
                    Stroke::new(2.0, Color32::WHITE),
                    StrokeKind::Inside,
                );
            }
            _ => {
                let fist = Pos2::new(
                    torso_rect.center().x + dir * 15.0 * s,
                    torso_rect.center().y + 2.0 * s,
                );
                painter.circle_filled(fist, (5.5 * s).max(2.5), accent_col);
            }
        }
    }

    // If holding a ripped UI element, render chart bars as wielded melee bats or cards overhead!
    if let Some(prop) = f.held_prop {
        draw_held_prop(
            painter,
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

    // P1 / P2 / CPU tag above fighter (plus melee bat durability pips if wielding a bar)
    let tag = if f.slot == 0 {
        "P1"
    } else if is_cpu {
        "CPU"
    } else {
        "P2"
    };
    let tag_col = if f.slot == 0 {
        Color32::from_rgb(80, 215, 255)
    } else {
        Color32::from_rgb(255, 115, 125)
    };
    let head_top = match sprites {
        Some(fs) => fs.head_top_y(tf, f),
        None => head_center.y - head_r,
    };
    let tag_y = head_top - 10.0 * s;
    if !show_tag {
        return;
    }
    painter.text(
        Pos2::new(head_center.x, tag_y),
        Align2::CENTER_BOTTOM,
        tag,
        FontId::new((12.0 * s).clamp(10.0, 16.0), FontFamily::Monospace),
        tag_col,
    );
    draw_status_effects(painter, f, Pos2::new(head_center.x, tag_y), s);
    if let Some(prop) = f.held_prop {
        if prop.kind == HeldPropKind::MeleeBar {
            let pip_r = (3.0 * s).max(2.0);
            let spacing = 8.5 * s;
            let start_x =
                head_center.x - spacing * (prop.max_durability.saturating_sub(1) as f32) * 0.5;
            let pip_y = tag_y - 14.0 * s;
            for i in 0..prop.max_durability {
                let cx = start_x + i as f32 * spacing;
                let center = Pos2::new(cx, pip_y);
                if i < prop.durability {
                    painter.circle_filled(center, pip_r, Color32::from_rgb(105, 250, 175));
                } else {
                    painter.circle_stroke(
                        center,
                        pip_r,
                        Stroke::new(1.2, Color32::from_rgba_unmultiplied(150, 175, 195, 150)),
                    );
                }
            }
        }
    }

    // Worms-style throw power meter while the grab button is held
    if let Some(power) = f.throw_charge_ratio() {
        draw_throw_indicator(
            painter,
            f,
            power,
            Pos2::new(head_center.x, tag_y - 30.0 * s),
            torso_rect.center(),
            s,
        );
    }
}

/// Dark charcoal-plum ink outline matching the character sprite atlases.
const SPRITE_INK: Color32 = Color32::from_rgb(22, 18, 30);

/// Returns a 3-tone cel-shaded `(highlight, mid, shadow)` arcade ramp for throw charge `power`.
fn throw_power_palette(power: f32, perfect: bool, tick: u32) -> (Color32, Color32, Color32) {
    if perfect {
        if (tick / 3).is_multiple_of(2) {
            return (
                Color32::from_rgb(255, 255, 255),
                Color32::from_rgb(255, 224, 92),
                Color32::from_rgb(212, 118, 22),
            );
        }
        return (
            Color32::from_rgb(255, 248, 196),
            Color32::from_rgb(255, 152, 42),
            Color32::from_rgb(176, 62, 18),
        );
    }
    let lerp = |a: Color32, b: Color32, t: f32| -> Color32 {
        let t = t.clamp(0.0, 1.0);
        Color32::from_rgb(
            (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
            (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
            (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
        )
    };
    if power < 0.5 {
        let t = power * 2.0;
        (
            lerp(Color32::from_rgb(148, 255, 172), Color32::from_rgb(255, 244, 146), t),
            lerp(Color32::from_rgb(56, 214, 112), Color32::from_rgb(245, 194, 48), t),
            lerp(Color32::from_rgb(26, 122, 66), Color32::from_rgb(168, 108, 18), t),
        )
    } else {
        let t = (power - 0.5) * 2.0;
        (
            lerp(Color32::from_rgb(255, 244, 146), Color32::from_rgb(255, 178, 104), t),
            lerp(Color32::from_rgb(245, 194, 48), Color32::from_rgb(238, 86, 48), t),
            lerp(Color32::from_rgb(168, 108, 18), Color32::from_rgb(148, 34, 28), t),
        )
    }
}

/// Draws a chunky stepped pixel-art box with dark sprite ink border, metallic bevel, and fill.
fn draw_pixel_box(
    painter: &Painter,
    rect: Rect,
    px: f32,
    fill: Color32,
    bevel_hi: Color32,
    bevel_lo: Color32,
    outline: Color32,
) {
    let outer = rect.expand(px);
    // Stepped octagonal pixel silhouette (notched corners)
    let stepped = |r: Rect, n: f32| -> Vec<Pos2> {
        let n = n.min(r.width() * 0.4).min(r.height() * 0.4);
        vec![
            Pos2::new(r.left() + n, r.top()),
            Pos2::new(r.right() - n, r.top()),
            Pos2::new(r.right(), r.top() + n),
            Pos2::new(r.right(), r.bottom() - n),
            Pos2::new(r.right() - n, r.bottom()),
            Pos2::new(r.left() + n, r.bottom()),
            Pos2::new(r.left(), r.bottom() - n),
            Pos2::new(r.left(), r.top() + n),
        ]
    };

    // Ink drop shadow offset down-right by 1 pixel unit
    painter.add(egui::Shape::convex_polygon(
        stepped(outer.translate(Vec2::splat(px * 0.9)), px),
        Color32::from_rgba_unmultiplied(18, 14, 26, 130),
        Stroke::NONE,
    ));
    // Solid dark ink casing
    painter.add(egui::Shape::convex_polygon(
        stepped(outer, px),
        outline,
        Stroke::NONE,
    ));
    // Metallic bevel base (shadow tone) then bright top/left bevel strips
    painter.rect_filled(rect, CornerRadius::ZERO, bevel_lo);
    let hi_h = (rect.height() * 0.45).max(px);
    painter.rect_filled(
        Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + hi_h)),
        CornerRadius::ZERO,
        bevel_hi,
    );
    // Inner recessed cavity
    let cavity = rect.shrink(px * 0.75);
    painter.rect_filled(cavity, CornerRadius::ZERO, fill);
}

/// Draws a crisp 4-point pixel sparkle star with a dark ink backing.
fn draw_pixel_sparkle(painter: &Painter, center: Pos2, r: f32, px: f32, col: Color32) {
    let ink_arm = r + px * 0.85;
    let arm_t = (px * 1.15).max(1.5);
    let ink_t = arm_t + px * 1.2;
    painter.rect_filled(
        Rect::from_center_size(center, Vec2::new(ink_arm * 2.0, ink_t)),
        CornerRadius::ZERO,
        SPRITE_INK,
    );
    painter.rect_filled(
        Rect::from_center_size(center, Vec2::new(ink_t, ink_arm * 2.0)),
        CornerRadius::ZERO,
        SPRITE_INK,
    );
    painter.rect_filled(
        Rect::from_center_size(center, Vec2::new(r * 2.0, arm_t)),
        CornerRadius::ZERO,
        col,
    );
    painter.rect_filled(
        Rect::from_center_size(center, Vec2::new(arm_t, r * 2.0)),
        CornerRadius::ZERO,
        col,
    );
    painter.rect_filled(
        Rect::from_center_size(center, Vec2::splat(arm_t * 1.05)),
        CornerRadius::ZERO,
        Color32::WHITE,
    );
}

/// Arcade pixel-art throw strength gauge, integrated max-power overdrive cap, and aim arrow,
/// styled to match the inked, cel-shaded character sprites.
fn draw_throw_indicator(
    painter: &Painter,
    f: &FighterState,
    power: f32,
    bar_center: Pos2,
    chest_center: Pos2,
    s: f32,
) {
    let px = (1.6 * s).max(1.1);
    let perfect = is_perfect_throw_power(power);
    let (hi_col, mid_col, lo_col) = throw_power_palette(power, perfect, f.anim_tick);

    // 1. Chunky segmented arcade power gauge
    let bar_w = 76.0 * s;
    let bar_h = 11.0 * s;
    let bar = Rect::from_center_size(bar_center, Vec2::new(bar_w, bar_h));
    let (bevel_hi, bevel_lo, frame_ink) = if perfect {
        (
            Color32::from_rgb(255, 224, 96),
            Color32::from_rgb(196, 98, 22),
            SPRITE_INK,
        )
    } else {
        (
            Color32::from_rgb(112, 118, 144),
            Color32::from_rgb(48, 50, 68),
            SPRITE_INK,
        )
    };
    draw_pixel_box(
        painter,
        bar,
        px,
        Color32::from_rgb(24, 20, 34),
        bevel_hi,
        bevel_lo,
        frame_ink,
    );

    let inner = bar.shrink(px * 0.75);
    let fill_w = inner.width() * power.clamp(0.0, 1.0);
    let fill_right = inner.left() + fill_w;

    // 2. Max power zone recessed slot tint (right end of the meter, matching PERFECT_THROW_POWER)
    let zone_x = inner.left() + inner.width() * PERFECT_THROW_POWER;
    let zone_slot = Rect::from_min_max(Pos2::new(zone_x, inner.top()), inner.max);
    painter.rect_filled(zone_slot, CornerRadius::ZERO, Color32::from_rgb(76, 40, 20));

    // Draw discrete cel-shaded energy segments up to the current power level.
    const SEGMENTS: usize = 12;
    let seg_gap = (px * 0.75).max(0.8);
    let seg_step = inner.width() / SEGMENTS as f32;
    for i in 0..SEGMENTS {
        let sx0 = inner.left() + i as f32 * seg_step;
        let sx1 = (sx0 + seg_step - seg_gap).min(fill_right);
        if sx1 <= sx0 {
            continue;
        }
        let seg_t = ((i as f32 + 0.5) / SEGMENTS as f32).clamp(0.0, 1.0);
        let (s_hi, s_mid, s_lo) = throw_power_palette(seg_t, perfect, f.anim_tick);
        let sr = Rect::from_min_max(Pos2::new(sx0, inner.top()), Pos2::new(sx1, inner.bottom()));
        let band_hi = (sr.height() * 0.30).max(1.0);
        let band_lo = (sr.height() * 0.24).max(1.0);
        painter.rect_filled(sr, CornerRadius::ZERO, s_mid);
        painter.rect_filled(
            Rect::from_min_max(sr.min, Pos2::new(sr.max.x, sr.top() + band_hi)),
            CornerRadius::ZERO,
            s_hi,
        );
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(sr.left(), sr.bottom() - band_lo), sr.max),
            CornerRadius::ZERO,
            s_lo,
        );
    }

    // Crisp specular cap on the moving charge edge so the oscillating bar reads clearly.
    if fill_w > px && !perfect {
        let edge_x = (fill_right - px * 0.7).max(inner.left());
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(edge_x, inner.top()),
                Pos2::new(fill_right, inner.bottom()),
            ),
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(255, 255, 240, 210),
        );
    }

    // 3. Flared golden-amber overdrive bracket capping the max power zone
    let cap_hi = if perfect {
        Color32::from_rgb(255, 248, 196)
    } else {
        Color32::from_rgb(255, 206, 62)
    };
    let cap_lo = if perfect {
        Color32::from_rgb(255, 148, 36)
    } else {
        Color32::from_rgb(208, 102, 20)
    };
    let cap_rect = Rect::from_min_max(
        Pos2::new(zone_x - px * 0.5, bar.top() - px * 1.4),
        Pos2::new(bar.right() + px * 0.5, bar.bottom() + px * 1.4),
    );
    // Dark ink frame behind the bracket top/bottom/right
    let bracket_t = px * 1.25;
    let draw_bracket_bar = |r: Rect, top_col: Color32, bot_col: Color32| {
        painter.rect_filled(r.expand(px * 0.75), CornerRadius::ZERO, SPRITE_INK);
        painter.rect_filled(r, CornerRadius::ZERO, bot_col);
        painter.rect_filled(
            Rect::from_min_max(r.min, Pos2::new(r.max.x, r.top() + r.height() * 0.55)),
            CornerRadius::ZERO,
            top_col,
        );
    };
    // Top cap, bottom cap, right vertical bar
    draw_bracket_bar(
        Rect::from_min_max(cap_rect.min, Pos2::new(cap_rect.right(), cap_rect.top() + bracket_t)),
        cap_hi,
        cap_lo,
    );
    draw_bracket_bar(
        Rect::from_min_max(
            Pos2::new(cap_rect.left(), cap_rect.bottom() - bracket_t),
            cap_rect.max,
        ),
        cap_hi,
        cap_lo,
    );
    draw_bracket_bar(
        Rect::from_min_max(
            Pos2::new(cap_rect.right() - bracket_t * 0.9, cap_rect.top()),
            cap_rect.max,
        ),
        cap_hi,
        cap_lo,
    );

    // Threshold divider tick + tiny golden notch pointer above the sweet spot
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(zone_x - px * 0.45, inner.top()),
            Pos2::new(zone_x + px * 0.45, inner.bottom()),
        ),
        CornerRadius::ZERO,
        if perfect { Color32::WHITE } else { cap_hi },
    );
    let ptr_tip = Pos2::new(zone_x, cap_rect.top() - px * 0.5);
    let ptr = vec![
        ptr_tip,
        ptr_tip + Vec2::new(-px * 2.1, -px * 2.6),
        ptr_tip + Vec2::new(px * 2.1, -px * 2.6),
    ];
    painter.add(egui::Shape::convex_polygon(
        ptr,
        cap_hi,
        Stroke::new(px * 0.85, SPRITE_INK),
    ));

    // Pulsing pixel sparkle bursts when locked into the max power zone
    if perfect {
        let pulse = 0.85 + 0.35 * ((f.anim_tick as f32) * 0.55).sin().abs();
        draw_pixel_sparkle(
            painter,
            Pos2::new(cap_rect.right() + px * 1.4, cap_rect.top() - px * 0.6),
            4.8 * s * pulse,
            px,
            cap_hi,
        );
        draw_pixel_sparkle(
            painter,
            Pos2::new(bar.left() - px * 1.6, bar.bottom() + px * 0.2),
            2.9 * s * pulse,
            px * 0.85,
            hi_col,
        );
    }

    // 4. Chunky ink-outlined arcade direction arrow
    if let Some(aim) = f.throw_aim() {
        let aim = Vec2::new(aim.x, aim.y);
        let normal = Vec2::new(-aim.y, aim.x);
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

        // Split shaft and swept-back arrowhead into convex polygons so egui triangulates cleanly.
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
        let shadow_col = Color32::from_rgba_unmultiplied(18, 14, 26, 95);
        painter.add(egui::Shape::convex_polygon(
            shaft_pts.iter().map(|p| *p + shadow_off).collect(),
            shadow_col,
            Stroke::NONE,
        ));
        painter.add(egui::Shape::convex_polygon(
            head_left_wing.iter().map(|p| *p + shadow_off).collect(),
            shadow_col,
            Stroke::NONE,
        ));
        painter.add(egui::Shape::convex_polygon(
            head_right_wing.iter().map(|p| *p + shadow_off).collect(),
            shadow_col,
            Stroke::NONE,
        ));

        // Thick sprite-ink outer contour (drawn behind both convex pieces so it merges seamlessly)
        let ink_stroke = Stroke::new((3.4 * s).max(2.0), SPRITE_INK);
        painter.add(egui::Shape::convex_polygon(shaft_pts, SPRITE_INK, ink_stroke));
        painter.add(egui::Shape::convex_polygon(head_left_wing, SPRITE_INK, ink_stroke));
        painter.add(egui::Shape::convex_polygon(head_right_wing, SPRITE_INK, ink_stroke));

        // Two-tone cel-shaded halves: bright upper bevel, mid lower body
        painter.add(egui::Shape::convex_polygon(shaft_upper, hi_col, Stroke::NONE));
        painter.add(egui::Shape::convex_polygon(shaft_lower, mid_col, Stroke::NONE));
        painter.add(egui::Shape::convex_polygon(head_upper, hi_col, Stroke::NONE));
        painter.add(egui::Shape::convex_polygon(head_lower, mid_col, Stroke::NONE));

        // Subtle dark lower-edge crease for crisp arcade depth
        painter.line_segment(
            [origin + lo_n * (tail_hw * 0.72), notch_base + lo_n * (neck_hw * 0.72)],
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
                    Color32::WHITE
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 240, 175)
                };
                painter.line_segment(
                    [c - back + hi_n * hw, c],
                    Stroke::new((1.6 * s).max(1.0), tick_col),
                );
                painter.line_segment(
                    [c, c - back + lo_n * hw],
                    Stroke::new((1.6 * s).max(1.0), tick_col),
                );
            }
        }

        // Extra fiery white-gold core & flanking sparks at max power
        if perfect {
            painter.line_segment(
                [origin + aim * (4.0 * s), tip - aim * (4.0 * s)],
                Stroke::new((2.0 * s).max(1.2), Color32::WHITE),
            );
            for side in [hi_n, lo_n] {
                let p0 = head_base + side * (head_hw + 3.0 * s);
                let p1 = p0 + side * (5.5 * s) - aim * (4.0 * s);
                painter.line_segment([p0, p1], Stroke::new((3.4 * s).max(2.0), SPRITE_INK));
                painter.line_segment([p0, p1], Stroke::new((1.8 * s).max(1.1), hi_col));
            }
        }
    }
}

/// Markers for special-move effects on `f`, drawn above `above` (the P1/P2 tag): the compliance
/// video HR made them watch, and the question marks of Sales' inverted controls.
fn draw_status_effects(painter: &Painter, f: &FighterState, above: Pos2, s: f32) {
    if let FighterStatus::ComplianceTraining { frames_left } = f.status {
        let screen = Rect::from_center_size(
            Pos2::new(above.x, above.y - 34.0 * s),
            Vec2::new(78.0 * s, 44.0 * s),
        );
        painter.rect(
            screen,
            CornerRadius::same(4),
            Color32::from_rgb(20, 24, 40),
            Stroke::new(2.0 * s, Color32::from_rgb(200, 150, 255)),
            StrokeKind::Outside,
        );
        // A little "play" triangle and the remaining time.
        let c = Pos2::new(screen.left() + 16.0 * s, screen.center().y - 4.0 * s);
        painter.add(egui::Shape::convex_polygon(
            vec![
                c + Vec2::new(-5.0 * s, -7.0 * s),
                c + Vec2::new(-5.0 * s, 7.0 * s),
                c + Vec2::new(7.0 * s, 0.0),
            ],
            Color32::WHITE,
            Stroke::NONE,
        ));
        let font = FontId::new((9.0 * s).clamp(8.0, 12.0), FontFamily::Monospace);
        painter.text(
            Pos2::new(screen.left() + 26.0 * s, screen.top() + 6.0 * s),
            Align2::LEFT_TOP,
            "COMPLIANCE\nTRAINING",
            font.clone(),
            Color32::from_rgb(230, 225, 255),
        );
        let secs = frames_left as f32 / FIXED_HZ;
        let total = COMPLIANCE_TRAINING_FRAMES.max(1) as f32;
        let progress = 1.0 - (frames_left as f32 / total).clamp(0.0, 1.0);
        let bar = Rect::from_min_size(
            Pos2::new(screen.left() + 4.0 * s, screen.bottom() - 7.0 * s),
            Vec2::new((screen.width() - 8.0 * s) * progress, 3.0 * s),
        );
        painter.rect_filled(bar, CornerRadius::ZERO, Color32::from_rgb(245, 85, 110));
        painter.text(
            Pos2::new(screen.right() - 4.0 * s, screen.bottom() - 9.0 * s),
            Align2::RIGHT_BOTTOM,
            format!("{secs:.1}s"),
            font,
            Color32::from_rgb(170, 170, 200),
        );
    }

    if f.confused_frames > 0 {
        // Question marks circling the head; they fade out over the last half second.
        let alpha = (f.confused_frames as f32 / 30.0).clamp(0.0, 1.0);
        let col = Color32::from_rgba_unmultiplied(255, 200, 60, (235.0 * alpha) as u8);
        let font = FontId::new((15.0 * s).clamp(11.0, 20.0), FontFamily::Proportional);
        let center = Pos2::new(above.x, above.y + 22.0 * s);
        let t = f.anim_tick as f32 * 0.09;
        for i in 0..3 {
            let a = t + i as f32 * std::f32::consts::TAU / 3.0;
            let p = center + Vec2::new(a.cos() * 26.0 * s, a.sin() * 9.0 * s);
            painter.text(p, Align2::CENTER_CENTER, "?", font.clone(), col);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_held_prop(
    painter: &Painter,
    f: &FighterState,
    prop: HeldProp,
    head_center: Pos2,
    torso_rect: Rect,
    dir: f32,
    s: f32,
    accent_col: Color32,
    aura_col: Color32,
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
                Vec2::new(thickness, length)
            } else {
                Vec2::new(length, thickness)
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

            let grip = Pos2::new(
                torso_rect.center().x + dir * 16.0 * s,
                torso_rect.top() + 14.0 * s,
            );
            let barrel_dir = Vec2::new(tilt_from_up.sin(), -tilt_from_up.cos());
            let bat_center = grip + barrel_dir * (length * 0.44);
            let quad_angle = if vertical_tex {
                tilt_from_up
            } else {
                tilt_from_up - FRAC_PI_2
            };

            if swing_active {
                let tip = grip + barrel_dir * (length * 0.92);
                let trail_start = Pos2::new(grip.x + dir * length * 0.35, grip.y - length * 0.78);
                let trail_mid = Pos2::new(grip.x + dir * length * 0.95, grip.y - length * 0.25);
                painter.line_segment(
                    [trail_start, trail_mid],
                    Stroke::new(
                        (5.0 * s).max(2.0),
                        Color32::from_rgba_unmultiplied(
                            aura_col.r(),
                            aura_col.g(),
                            aura_col.b(),
                            135,
                        ),
                    ),
                );
                painter.line_segment(
                    [trail_mid, tip],
                    Stroke::new(
                        (6.5 * s).max(2.5),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 200),
                    ),
                );
            }

            if let Some((tex_id, uv)) = textures.sprite_for(prop.object_id) {
                draw_rotated_uv_quad(
                    painter,
                    tex_id,
                    bat_center,
                    quad_size,
                    uv,
                    quad_angle,
                    Color32::WHITE,
                    Some(Color32::from_rgba_unmultiplied(255, 255, 255, 210)),
                );
            } else {
                draw_rotated_solid_quad(
                    painter,
                    bat_center,
                    quad_size,
                    quad_angle,
                    accent_col,
                    Some(Color32::WHITE),
                );
            }
            painter.circle_filled(grip, (4.5 * s).max(2.0), accent_col);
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
            let center = Pos2::new(
                head_center.x - dir * 4.0 * s,
                head_center.y - 30.0 * s - lift - h * 0.5 + 14.0 * s,
            );
            let angle = -dir * 0.10;
            if let Some((tex_id, uv)) = textures.sprite_for(prop.object_id) {
                draw_rotated_uv_quad(
                    painter,
                    tex_id,
                    center,
                    Vec2::new(w, h),
                    uv,
                    angle,
                    Color32::WHITE,
                    Some(Color32::WHITE),
                );
            } else {
                draw_rotated_solid_quad(
                    painter,
                    center,
                    Vec2::new(w, h),
                    angle,
                    if is_ad_debris_id(prop.object_id) {
                        AD_DEBRIS_FILL
                    } else {
                        accent_col
                    },
                    Some(Color32::WHITE),
                );
            }
        }
    }
}

fn draw_projectile(
    painter: &Painter,
    tf: &StageTransform,
    proj: &Projectile,
    textures: &StageTextures,
) {
    let center = tf.pt(proj.pos);

    match &proj.visual {
        ProjectileVisual::UiProp {
            object_id,
            visual_size,
            is_spear,
            ..
        } => {
            let draw_size = Vec2::new(
                (visual_size.x * tf.scale).max(8.0),
                (visual_size.y * tf.scale).max(8.0),
            );
            if *is_spear {
                let speed = (proj.vel.x * proj.vel.x + proj.vel.y * proj.vel.y).sqrt();
                if speed > 1.0 {
                    let back = Vec2::new(-proj.vel.x / speed, -proj.vel.y / speed);
                    let perp = Vec2::new(-back.y, back.x);
                    for offset in [-5.0 * tf.scale, 5.0 * tf.scale] {
                        let p0 = center + perp * offset + back * (16.0 * tf.scale);
                        let p1 = p0 + back * (38.0 * tf.scale);
                        painter.line_segment(
                            [p0, p1],
                            Stroke::new(
                                (2.0 * tf.scale).max(1.2),
                                Color32::from_rgba_unmultiplied(150, 255, 215, 165),
                            ),
                        );
                    }
                }
            }
            if let Some((tex_id, uv)) = textures.sprite_for(*object_id) {
                draw_rotated_uv_quad(
                    painter,
                    tex_id,
                    center,
                    draw_size,
                    uv,
                    proj.rotation,
                    Color32::WHITE,
                    None,
                );
            } else {
                draw_rotated_solid_quad(
                    painter,
                    center,
                    draw_size,
                    proj.rotation,
                    if is_ad_debris_id(*object_id) {
                        AD_DEBRIS_FILL
                    } else {
                        Color32::from_rgb(90, 210, 180)
                    },
                    Some(Color32::WHITE),
                );
            }
        }
    }
}

fn draw_particle(painter: &Painter, tf: &StageTransform, p: &dom_fighter_core::sim::Particle) {
    let max_ttl = p.max_ttl.max(1) as f32;
    let life = (p.ttl as f32 / max_ttl).clamp(0.0, 1.0);
    let age = 1.0 - life;
    let s = tf.scale;
    let px = (1.3 * s).max(1.0);
    let center = tf.pt(p.pos);
    let sz = (p.size * s).max(2.5);
    let vel = Vec2::new(p.vel.x, p.vel.y);
    let speed = vel.length();
    let dir = if speed > 1.0 {
        vel / speed
    } else {
        Vec2::X
    };
    let nrm = Vec2::new(-dir.y, dir.x);

    match p.kind {
        ParticleKind::Dust => draw_dust_puff(painter, center, sz, px, age, life, dir, speed),
        ParticleKind::HitSpark => {
            draw_hit_spark(painter, center, sz, px, age, life, dir, nrm, speed)
        }
        ParticleKind::BlockSpark => {
            draw_block_spark(painter, center, sz, px, age, life, dir, nrm, speed)
        }
        ParticleKind::PropShard => draw_prop_shard(painter, center, sz, px, age, life, vel),
    }
}

fn with_alpha(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        c.r(),
        c.g(),
        c.b(),
        (c.a() as f32 * alpha.clamp(0.0, 1.0)) as u8,
    )
}

/// Stepped arcade pixel-art dust puff for jumps, landings, dashes, and ground impacts.
#[allow(clippy::too_many_arguments)]
fn draw_dust_puff(
    painter: &Painter,
    center: Pos2,
    sz: f32,
    px: f32,
    age: f32,
    life: f32,
    dir: Vec2,
    speed: f32,
) {
    // Expand quickly after spawn, then shrink away cleanly at the end of life.
    let scale_curve = if age < 0.3 {
        0.72 + (age / 0.3) * 0.58
    } else {
        1.30 * (life / 0.7).clamp(0.18, 1.0)
    };
    let r = (sz * 0.85 * scale_curve).max(2.0);
    let alpha = (life * 1.45).clamp(0.0, 1.0);

    // Subtle stepped octagonal puff polygon.
    let puff_poly = |rad: f32| -> Vec<Pos2> {
        let n = rad * 0.42;
        vec![
            center + Vec2::new(-rad + n, -rad * 0.82),
            center + Vec2::new(rad - n, -rad * 0.82),
            center + Vec2::new(rad, -rad * 0.82 + n),
            center + Vec2::new(rad, rad * 0.72 - n),
            center + Vec2::new(rad - n, rad * 0.72),
            center + Vec2::new(-rad + n, rad * 0.72),
            center + Vec2::new(-rad, rad * 0.72 - n),
            center + Vec2::new(-rad, -rad * 0.82 + n),
        ]
    };

    // Ink silhouette + 2-tone cel shading (warm cream top, cool slate bottom).
    painter.add(egui::Shape::convex_polygon(
        puff_poly(r + px * 0.75),
        with_alpha(SPRITE_INK, alpha * 0.78),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        puff_poly(r),
        with_alpha(Color32::from_rgb(176, 180, 200), alpha * 0.92),
        Stroke::NONE,
    ));
    // Lower shadow lip
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(center.x - r * 0.65, center.y + r * 0.16),
            Pos2::new(center.x + r * 0.65, center.y + r * 0.56),
        ),
        CornerRadius::ZERO,
        with_alpha(Color32::from_rgb(122, 126, 152), alpha * 0.82),
    );
    // Warm cream top highlight cap
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(center.x - r * 0.62, center.y - r * 0.68),
            Pos2::new(center.x + r * 0.55, center.y - r * 0.08),
        ),
        CornerRadius::ZERO,
        with_alpha(Color32::from_rgb(246, 240, 228), alpha * 0.92),
    );

    // Quick horizontal motion tick for fast takeoff/landing/dash puffs.
    if speed > 35.0 && age < 0.5 {
        let tail = center - dir * (r + px * 1.4);
        let tip = tail - dir * (r * 0.95);
        painter.line_segment(
            [tail, tip],
            Stroke::new(
                (px * 1.6).max(1.2),
                with_alpha(Color32::from_rgb(246, 240, 228), alpha * 0.72),
            ),
        );
    }
}

/// Inked velocity-aligned arcade diamond spike for melee and projectile hits.
#[allow(clippy::too_many_arguments)]
fn draw_hit_spark(
    painter: &Painter,
    center: Pos2,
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
        Color32::from_rgb(255, 220, 72)
    } else if age < 0.68 {
        Color32::from_rgb(255, 142, 38)
    } else {
        Color32::from_rgb(218, 64, 34)
    };
    let core_col = if age < 0.42 {
        Color32::WHITE
    } else {
        Color32::from_rgb(255, 236, 128)
    };

    painter.add(egui::Shape::convex_polygon(
        outer,
        with_alpha(SPRITE_INK, alpha),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        inner,
        with_alpha(rim_col, alpha),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        core,
        with_alpha(core_col, alpha),
        Stroke::NONE,
    ));

    // Crisp 4-point pixel flash on fresh impacts for extra arcade punch.
    if age < 0.28 {
        draw_pixel_sparkle(painter, center, sz * 1.15 * (1.0 - age), px * 0.85, rim_col);
    }
}

/// Inked electric cyan-white guard shard for blocked hits.
#[allow(clippy::too_many_arguments)]
fn draw_block_spark(
    painter: &Painter,
    center: Pos2,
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
        Color32::from_rgb(108, 234, 255)
    } else {
        Color32::from_rgb(44, 152, 236)
    };

    painter.add(egui::Shape::convex_polygon(
        outer,
        with_alpha(SPRITE_INK, alpha),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        inner,
        with_alpha(rim_col, alpha),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        core,
        with_alpha(Color32::WHITE, alpha),
        Stroke::NONE,
    ));
    if age < 0.25 {
        draw_pixel_sparkle(painter, center, sz * 0.95 * (1.0 - age), px * 0.78, rim_col);
    }
}

/// Tumbling inked pixel-art debris chip for broken DOM elements and pop-up ads.
fn draw_prop_shard(
    painter: &Painter,
    center: Pos2,
    sz: f32,
    px: f32,
    age: f32,
    life: f32,
    vel: Vec2,
) {
    let alpha = (life * 1.45).clamp(0.0, 1.0);
    let spin_dir = if vel.x >= 0.0 { 1.0 } else { -1.0 };
    let angle = age * 9.5 * spin_dir + (vel.y * 0.013);
    let (sin_a, cos_a) = angle.sin_cos();
    let rot = |dx: f32, dy: f32| -> Pos2 {
        Pos2::new(
            center.x + dx * cos_a - dy * sin_a,
            center.y + dx * sin_a + dy * cos_a,
        )
    };
    let w = sz * 0.82;
    let h = sz * 0.56;
    let shape = |pad: f32| -> Vec<Pos2> {
        vec![
            rot(-w - pad, -h * 0.35 - pad * 0.5),
            rot(w * 0.75 + pad, -h - pad),
            rot(w + pad, h * 0.45 + pad * 0.5),
            rot(-w * 0.55 - pad, h + pad),
        ]
    };

    let (hi_col, lo_col) = if age < 0.22 {
        (Color32::WHITE, Color32::from_rgb(255, 224, 112))
    } else {
        (
            Color32::from_rgb(248, 246, 238),
            Color32::from_rgb(166, 178, 204),
        )
    };

    painter.add(egui::Shape::convex_polygon(
        shape(px * 0.85),
        with_alpha(SPRITE_INK, alpha),
        Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        shape(0.0),
        with_alpha(lo_col, alpha),
        Stroke::NONE,
    ));
    // Crisp bright top-left bevel face matching the cel-shaded sprite style.
    painter.add(egui::Shape::convex_polygon(
        vec![
            rot(-w, -h * 0.35),
            rot(w * 0.75, -h),
            rot(w * 0.15, h * 0.10),
            rot(-w * 0.55, h * 0.20),
        ],
        with_alpha(hi_col, alpha),
        Stroke::NONE,
    ));

    if age < 0.24 {
        draw_pixel_sparkle(
            painter,
            center,
            sz * 0.9 * (1.0 - age * 2.0).max(0.25),
            px * 0.75,
            Color32::from_rgb(255, 224, 96),
        );
    }
}

fn draw_dom_fragment(
    painter: &Painter,
    tf: &StageTransform,
    frag: &DomFragment,
    textures: &StageTextures,
) {
    let fade = (frag.ttl as f32 / 22.0).clamp(0.0, 1.0);
    let alpha = (255.0 * fade) as u8;
    if alpha == 0 {
        return;
    }
    let age_frames = frag.max_ttl.saturating_sub(frag.ttl);
    let center = tf.pt(frag.pos);
    let size = Vec2::new(
        (frag.size.x * tf.scale).max(4.0),
        (frag.size.y * tf.scale).max(4.0),
    );
    let tint = Color32::from_rgba_unmultiplied(255, 255, 255, alpha);
    let outline = if age_frames < 12 {
        // Brief bright gold-white fracture flash right when the element shatters.
        Color32::from_rgba_unmultiplied(255, 232, 128, (235.0 * fade) as u8)
    } else {
        Color32::from_rgba_unmultiplied(
            SPRITE_INK.r(),
            SPRITE_INK.g(),
            SPRITE_INK.b(),
            (225.0 * fade) as u8,
        )
    };

    if let Some((tex_id, base_uv)) = textures.sprite_for(frag.object_id) {
        let composed_uv = CoreRect::new(
            base_uv.x + frag.uv_rect.x * base_uv.w,
            base_uv.y + frag.uv_rect.y * base_uv.h,
            frag.uv_rect.w * base_uv.w,
            frag.uv_rect.h * base_uv.h,
        );
        draw_rotated_uv_quad(
            painter,
            tex_id,
            center,
            size,
            composed_uv,
            frag.rotation,
            tint,
            Some(outline),
        );
    } else {
        let fallback_fill = Color32::from_rgba_unmultiplied(195, 215, 240, (220.0 * fade) as u8);
        draw_rotated_solid_quad(
            painter,
            center,
            size,
            frag.rotation,
            fallback_fill,
            Some(outline),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rotated_uv_quad(
    painter: &Painter,
    tex_id: egui::TextureId,
    center: Pos2,
    size: Vec2,
    uv_rect: CoreRect,
    angle_rad: f32,
    tint: Color32,
    outline: Option<Color32>,
) {
    let hw = size.x * 0.5;
    let hh = size.y * 0.5;
    let (sin_a, cos_a) = angle_rad.sin_cos();
    let rotate = |dx: f32, dy: f32| -> Pos2 {
        Pos2::new(
            center.x + dx * cos_a - dy * sin_a,
            center.y + dx * sin_a + dy * cos_a,
        )
    };

    let u0 = uv_rect.x;
    let v0 = uv_rect.y;
    let u1 = (uv_rect.x + uv_rect.w).min(1.0);
    let v1 = (uv_rect.y + uv_rect.h).min(1.0);

    let pts = [
        rotate(-hw, -hh),
        rotate(hw, -hh),
        rotate(hw, hh),
        rotate(-hw, hh),
    ];
    let uvs = [
        Pos2::new(u0, v0),
        Pos2::new(u1, v0),
        Pos2::new(u1, v1),
        Pos2::new(u0, v1),
    ];

    let mut mesh = Mesh::with_texture(tex_id);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    for (pos, uv) in pts.into_iter().zip(uvs) {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv,
            color: tint,
        });
    }
    painter.add(egui::Shape::mesh(mesh));

    if let Some(edge_col) = outline {
        let stroke = Stroke::new(1.1, edge_col);
        for i in 0..4 {
            painter.line_segment([pts[i], pts[(i + 1) % 4]], stroke);
        }
    }
}

fn draw_rotated_solid_quad(
    painter: &Painter,
    center: Pos2,
    size: Vec2,
    angle_rad: f32,
    fill: Color32,
    outline: Option<Color32>,
) {
    let hw = size.x * 0.5;
    let hh = size.y * 0.5;
    let (sin_a, cos_a) = angle_rad.sin_cos();
    let rotate = |dx: f32, dy: f32| -> Pos2 {
        Pos2::new(
            center.x + dx * cos_a - dy * sin_a,
            center.y + dx * sin_a + dy * cos_a,
        )
    };
    let pts = [
        rotate(-hw, -hh),
        rotate(hw, -hh),
        rotate(hw, hh),
        rotate(-hw, hh),
    ];
    let mut mesh = Mesh::default();
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    for pos in pts {
        mesh.vertices.push(egui::epaint::Vertex {
            pos,
            uv: Pos2::ZERO,
            color: fill,
        });
    }
    painter.add(egui::Shape::mesh(mesh));

    if let Some(edge_col) = outline {
        let stroke = Stroke::new(1.1, edge_col);
        for i in 0..4 {
            painter.line_segment([pts[i], pts[(i + 1) % 4]], stroke);
        }
    }
}

fn draw_arcade_hud(
    painter: &Painter,
    stage_rect: Rect,
    state: &MatchState,
    scale: f32,
    debug_hitboxes: bool,
) {
    let s = scale.clamp(0.65, 1.5);
    let pad = 18.0 * s;
    let top_y = stage_rect.top() + 14.0 * s;
    let timer_w = 72.0 * s;
    let bar_w = ((stage_rect.width() - timer_w - pad * 3.0) * 0.5).max(120.0);
    let bar_h = 22.0 * s;

    // Center Arcade Timer Box
    let timer_rect = Rect::from_center_size(
        Pos2::new(stage_rect.center().x, top_y + bar_h * 0.65),
        Vec2::new(timer_w, bar_h * 1.45),
    );
    painter.rect(
        timer_rect,
        CornerRadius::same(6),
        Color32::from_rgba_unmultiplied(14, 18, 28, 230),
        Stroke::new(2.0, Color32::from_rgb(245, 200, 75)),
        StrokeKind::Inside,
    );
    painter.text(
        timer_rect.center(),
        Align2::CENTER_CENTER,
        format!("{:02}", state.remaining_seconds()),
        FontId::new(22.0 * s, FontFamily::Monospace),
        Color32::from_rgb(255, 225, 95),
    );
    painter.text(
        Pos2::new(timer_rect.center().x, timer_rect.bottom() + 4.0 * s),
        Align2::CENTER_TOP,
        format!("ROUND {}", state.round_number),
        FontId::new(11.0 * s, FontFamily::Monospace),
        Color32::from_rgb(210, 220, 240),
    );

    // Player 1 & Player 2 Health Bars
    let p1_rect = Rect::from_min_size(
        Pos2::new(stage_rect.left() + pad, top_y),
        Vec2::new(bar_w, bar_h),
    );
    let p2_rect = Rect::from_min_size(
        Pos2::new(stage_rect.right() - pad - bar_w, top_y),
        Vec2::new(bar_w, bar_h),
    );

    draw_health_bar(painter, p1_rect, &state.fighters[0], true, s, false);
    draw_health_bar(
        painter,
        p2_rect,
        &state.fighters[1],
        false,
        s,
        state.p2_ai_enabled,
    );

    // Center Round / Match Banner
    match state.phase {
        RoundPhase::Intro { .. } => {
            draw_center_banner(
                painter,
                stage_rect,
                &format!("ROUND {} — READY?", state.round_number),
                &state.manifest.title,
                s,
            );
        }
        RoundPhase::MatchOver { winner_slot } => {
            let winner = &state.fighters[winner_slot as usize];
            let who = if winner_slot == 0 {
                "PLAYER 1"
            } else if state.p2_ai_enabled {
                "CPU"
            } else {
                "PLAYER 2"
            };
            draw_center_banner(
                painter,
                stage_rect,
                &format!("{who} ({}) WINS!", winner.department.display_name()),
                "[R] / Start: Rematch  |  [Esc] / Ⓑ: Character Select  |  [F2] Toggle CPU/2P",
                s,
            );
        }
        _ => {}
    }

    // Bottom Controls & Status Legend Strip
    let footer_h = 22.0 * s;
    let footer_rect = Rect::from_min_size(
        Pos2::new(stage_rect.left(), stage_rect.bottom() - footer_h),
        Vec2::new(stage_rect.width(), footer_h),
    );
    painter.rect_filled(
        footer_rect,
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(10, 14, 22, 205),
    );
    let mode_txt = if state.p2_ai_enabled {
        "1P vs CPU"
    } else {
        "LOCAL 2P (Arrows + ,./;)"
    };
    let hb_txt = if debug_hitboxes { "ON" } else { "OFF" };
    let legend = format!(
        "P1: A/D Move | W/Space Jump(x2) | S+S Drop | J/K Attack (Swing Bar) | L Special | U/E Rip, hold to charge throw + aim   ||   [F2] {mode_txt} | [F3] Hitboxes:{hb_txt} | [F4] Fighter | [R] Reset | [Esc] Menu ({FIXED_HZ:.0}Hz)"
    );
    painter.text(
        footer_rect.center(),
        Align2::CENTER_CENTER,
        legend,
        FontId::new((10.5 * s).clamp(9.0, 13.0), FontFamily::Monospace),
        Color32::from_rgb(185, 205, 230),
    );
}

fn draw_health_bar(
    painter: &Painter,
    rect: Rect,
    f: &FighterState,
    align_right_to_center: bool,
    s: f32,
    is_cpu: bool,
) {
    painter.rect(
        rect,
        CornerRadius::same(4),
        Color32::from_rgba_unmultiplied(24, 16, 24, 225),
        Stroke::new(2.0, Color32::from_rgb(230, 235, 245)),
        StrokeKind::Outside,
    );

    let hp_pct = (f.hp / f.max_hp).clamp(0.0, 1.0);
    let disp_pct = (f.display_hp / f.max_hp).clamp(0.0, 1.0);

    let sub_rect = |pct: f32| -> Rect {
        let w = rect.width() * pct;
        if align_right_to_center {
            // Drain toward center (classic SF2 style!)
            Rect::from_min_size(
                Pos2::new(rect.right() - w, rect.top()),
                Vec2::new(w, rect.height()),
            )
        } else {
            Rect::from_min_size(rect.min, Vec2::new(w, rect.height()))
        }
    };

    // Delayed yellow damage trail
    painter.rect_filled(
        sub_rect(disp_pct),
        CornerRadius::same(3),
        Color32::from_rgb(245, 195, 55),
    );

    // Live health fill
    let hp_col = if hp_pct > 0.35 {
        Color32::from_rgb(55, 225, 130)
    } else {
        Color32::from_rgb(250, 75, 85)
    };
    painter.rect_filled(sub_rect(hp_pct), CornerRadius::same(3), hp_col);

    // Department label + Round Win stars + Tech Meter mini-bar
    let stars = "★".repeat(f.rounds_won as usize);
    let role_prefix = if f.slot == 0 {
        "P1"
    } else if is_cpu {
        "CPU"
    } else {
        "P2"
    };
    let label = if align_right_to_center {
        format!("{role_prefix}: {}  {stars}", f.department.display_name())
    } else {
        format!("{stars}  {} :{role_prefix}", f.department.display_name())
    };
    let (label_pos, align) = if align_right_to_center {
        (
            Pos2::new(rect.left(), rect.bottom() + 4.0 * s),
            Align2::LEFT_TOP,
        )
    } else {
        (
            Pos2::new(rect.right(), rect.bottom() + 4.0 * s),
            Align2::RIGHT_TOP,
        )
    };

    // Drop shadow behind HUD label so it's readable over bright white web pages!
    let label_bg = Rect::from_min_size(
        Pos2::new(rect.left(), rect.bottom() + 2.0 * s),
        Vec2::new(rect.width(), 19.0 * s),
    );
    painter.rect_filled(
        label_bg,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(12, 16, 26, 175),
    );
    painter.text(
        label_pos + Vec2::new(if align_right_to_center { 6.0 } else { -6.0 }, 1.0),
        align,
        label,
        FontId::new(12.5 * s, FontFamily::Monospace),
        Color32::WHITE,
    );

    // Special-move cooldown gauge, on the opposite end of the label strip
    let gauge_w = (rect.width() * 0.30).min(140.0 * s);
    let gauge_h = 9.0 * s;
    let gauge_x = if align_right_to_center {
        label_bg.right() - gauge_w - 6.0 * s
    } else {
        label_bg.left() + 6.0 * s
    };
    let gauge = Rect::from_min_size(
        Pos2::new(gauge_x, label_bg.center().y - gauge_h * 0.5),
        Vec2::new(gauge_w, gauge_h),
    );
    let ready = f.special_ready();
    let progress = f.special_cooldown_progress();
    painter.rect(
        gauge,
        CornerRadius::same(2),
        Color32::from_rgba_unmultiplied(30, 34, 48, 230),
        Stroke::new(1.0, Color32::from_rgb(120, 130, 155)),
        StrokeKind::Outside,
    );
    let fill = Rect::from_min_size(
        gauge.min,
        Vec2::new(gauge.width() * progress, gauge.height()),
    );
    let fill_col = if ready {
        Color32::from_rgb(255, 205, 70)
    } else {
        Color32::from_rgb(95, 140, 220)
    };
    painter.rect_filled(fill, CornerRadius::same(2), fill_col);
    let sp_txt = if ready {
        "SPECIAL READY".to_string()
    } else {
        format!("SP {:.1}s", f.special_cooldown_frames as f32 / FIXED_HZ)
    };
    painter.text(
        gauge.center(),
        Align2::CENTER_CENTER,
        sp_txt,
        FontId::new((8.5 * s).max(7.5), FontFamily::Monospace),
        if ready {
            Color32::from_rgb(40, 28, 8)
        } else {
            Color32::WHITE
        },
    );
}

fn draw_center_banner(painter: &Painter, stage_rect: Rect, headline: &str, subline: &str, s: f32) {
    let box_rect = Rect::from_center_size(
        Pos2::new(stage_rect.center().x, stage_rect.center().y - 24.0 * s),
        Vec2::new((540.0 * s).min(stage_rect.width() * 0.88), 86.0 * s),
    );
    painter.rect(
        box_rect,
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(12, 16, 28, 232),
        Stroke::new(2.5, Color32::from_rgb(80, 215, 255)),
        StrokeKind::Inside,
    );
    painter.text(
        Pos2::new(box_rect.center().x, box_rect.center().y - 12.0 * s),
        Align2::CENTER_CENTER,
        headline,
        FontId::new(22.0 * s, FontFamily::Monospace),
        Color32::from_rgb(255, 220, 75),
    );
    painter.text(
        Pos2::new(box_rect.center().x, box_rect.center().y + 18.0 * s),
        Align2::CENTER_CENTER,
        subline,
        FontId::new(12.0 * s, FontFamily::Monospace),
        Color32::from_rgb(190, 215, 240),
    );
}
