use crate::ai::AiController;
use crate::config::ObjectRole;
use crate::fighter::{
    move_spec_for, Department, Facing, FighterState, FighterStatus, HeldProp, HeldPropKind,
    MoveKind, MoveSpec,
};
use crate::input::{BufferedAction, InputBuffer, RawInput};
use crate::manifest::{ArenaObject, StageManifest};
use crate::math::{Hitbox, Rect, Vec2, XorShift32};
use serde::{Deserialize, Serialize};
use std::f32::consts::FRAC_PI_2;

pub const FIXED_HZ: f32 = 60.0;
pub const FIXED_DT: f32 = 1.0 / FIXED_HZ;
pub const GRAVITY: f32 = 1720.0;
pub const ROUNDS_TO_WIN: u8 = 2;
pub const ROUND_TIME_SECONDS: u32 = 99;
pub const MAX_DOM_FRAGMENTS: usize = 96;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeArenaObject {
    pub data: ArenaObject,
    pub hp: f32,
    pub intact: bool,
    pub grabbed_by: Option<u8>,
    pub shake_frames: u8,
    pub offset: Vec2,
}

impl RuntimeArenaObject {
    pub fn new(data: ArenaObject) -> Self {
        let hp = data.physics.hp;
        Self {
            data,
            hp,
            intact: true,
            grabbed_by: None,
            shake_frames: 0,
            offset: Vec2::ZERO,
        }
    }

    pub fn reset(&mut self) {
        self.hp = self.data.physics.max_hp;
        self.intact = true;
        self.grabbed_by = None;
        self.shake_frames = 0;
        self.offset = Vec2::ZERO;
    }

    pub fn world_rect(&self) -> Rect {
        Rect::new(
            self.data.rect.x + self.offset.x,
            self.data.rect.y + self.offset.y,
            self.data.rect.w,
            self.data.rect.h,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProjectileVisual {
    SpreadsheetCell { text: String },
    RedactedBar,
    UiProp {
        object_id: u32,
        sprite_path: Option<String>,
        visual_size: Vec2,
        is_spear: bool,
    },
    AuditShockwave,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomFragment {
    pub object_id: u32,
    /// Normalized `[0.0..1.0]` UV sub-rectangle within the cropped DOM sprite texture.
    pub uv_rect: Rect,
    pub pos: Vec2,
    pub vel: Vec2,
    pub size: Vec2,
    pub rotation: f32,
    pub angular_vel: f32,
    pub ttl: u16,
    pub max_ttl: u16,
    pub bounces: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Projectile {
    pub owner_slot: u8,
    pub pos: Vec2,
    pub vel: Vec2,
    pub size: Vec2,
    pub damage: f32,
    pub knockback: f32,
    pub rotation: f32,
    pub spin_speed: f32,
    pub ttl_frames: u16,
    pub gravity_scale: f32,
    pub visual: ProjectileVisual,
}

impl Projectile {
    pub fn rect(&self) -> Rect {
        Rect::new(
            self.pos.x - self.size.x * 0.5,
            self.pos.y - self.size.y * 0.5,
            self.size.x,
            self.size.y,
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirewallShield {
    pub owner_slot: u8,
    pub rect: Rect,
    pub ttl_frames: u16,
    pub hp: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParticleKind {
    Dust,
    HitSpark,
    BlockSpark,
    PropShard,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Particle {
    pub pos: Vec2,
    pub vel: Vec2,
    pub size: f32,
    pub ttl: u8,
    pub max_ttl: u8,
    pub kind: ParticleKind,
    pub color_rgba: [u8; 4],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FloatingCallout {
    pub pos: Vec2,
    pub text: String,
    pub ttl: u8,
    pub color_rgba: [u8; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoundPhase {
    Intro { frames_left: u16 },
    Fighting,
    RoundOver {
        winner_slot: Option<u8>,
        frames_left: u16,
    },
    MatchOver {
        winner_slot: u8,
    },
}

#[derive(Debug, Clone)]
pub struct MatchState {
    pub manifest: StageManifest,
    pub objects: Vec<RuntimeArenaObject>,
    pub fighters: [FighterState; 2],
    pub buffers: [InputBuffer; 2],
    pub p2_ai_enabled: bool,
    pub ai: AiController,
    pub projectiles: Vec<Projectile>,
    pub firewalls: Vec<FirewallShield>,
    pub fragments: Vec<DomFragment>,
    pub particles: Vec<Particle>,
    pub callouts: Vec<FloatingCallout>,
    pub round_number: u8,
    pub phase: RoundPhase,
    pub timer_frames: u32,
    pub hitstop_frames: u16,
    pub screen_shake: f32,
    pub tick_count: u64,
    pub rng: XorShift32,
}

impl MatchState {
    pub fn new(
        manifest: StageManifest,
        p1_dept: Department,
        p2_dept: Department,
        p2_ai_enabled: bool,
    ) -> Self {
        let manifest = manifest.normalized_for_gameplay();
        let floor_y = manifest
            .floor_y
            .clamp(manifest.viewport_height * 0.45, manifest.viewport_height - 16.0);
        let p1_spawn = Vec2::new((manifest.viewport_width * 0.24).max(110.0), floor_y);
        let p2_spawn = Vec2::new(
            (manifest.viewport_width * 0.76).min(manifest.viewport_width - 110.0),
            floor_y,
        );

        let objects = manifest
            .objects
            .iter()
            .cloned()
            .map(RuntimeArenaObject::new)
            .collect();

        Self {
            manifest,
            objects,
            fighters: [
                FighterState::new(0, p1_dept, p1_spawn, Facing::Right),
                FighterState::new(1, p2_dept, p2_spawn, Facing::Left),
            ],
            buffers: [InputBuffer::default(), InputBuffer::default()],
            p2_ai_enabled,
            ai: AiController::default(),
            projectiles: Vec::new(),
            firewalls: Vec::new(),
            fragments: Vec::new(),
            particles: Vec::new(),
            callouts: Vec::new(),
            round_number: 1,
            phase: RoundPhase::Intro { frames_left: 55 },
            timer_frames: ROUND_TIME_SECONDS * 60,
            hitstop_frames: 0,
            screen_shake: 0.0,
            tick_count: 0,
            rng: XorShift32::new(0xD04F_1647),
        }
    }

    pub fn effective_floor_y(&self) -> f32 {
        self.manifest
            .floor_y
            .clamp(self.manifest.viewport_height * 0.45, self.manifest.viewport_height - 16.0)
    }

    pub fn remaining_seconds(&self) -> u32 {
        self.timer_frames.div_ceil(60)
    }

    pub fn restart_match(&mut self, p1_dept: Department, p2_dept: Department) {
        self.fighters[0].department = p1_dept;
        self.fighters[1].department = p2_dept;
        self.fighters[0].rounds_won = 0;
        self.fighters[1].rounds_won = 0;
        self.fighters[0].meter = 25.0;
        self.fighters[1].meter = 25.0;
        self.round_number = 1;
        self.start_round();
    }

    pub fn start_round(&mut self) {
        let floor_y = self.effective_floor_y();
        let p1_spawn = Vec2::new((self.manifest.viewport_width * 0.24).max(110.0), floor_y);
        let p2_spawn = Vec2::new(
            (self.manifest.viewport_width * 0.76).min(self.manifest.viewport_width - 110.0),
            floor_y,
        );
        self.fighters[0].reset_for_round(p1_spawn, Facing::Right);
        self.fighters[1].reset_for_round(p2_spawn, Facing::Left);
        for buf in &mut self.buffers {
            buf.clear();
        }
        for obj in &mut self.objects {
            obj.reset();
        }
        self.projectiles.clear();
        self.firewalls.clear();
        self.fragments.clear();
        self.particles.clear();
        self.callouts.clear();
        self.timer_frames = ROUND_TIME_SECONDS * 60;
        self.hitstop_frames = 0;
        self.screen_shake = 0.0;
        self.phase = RoundPhase::Intro { frames_left: 55 };
    }

    /// Advance the deterministic simulation by exactly one 60 Hz frame (`1/60s`).
    pub fn tick(&mut self, p1_input: RawInput, p2_human_input: RawInput) {
        self.tick_count += 1;

        let p2_input = if self.p2_ai_enabled {
            if matches!(self.phase, RoundPhase::Fighting) {
                self.ai.next_input(
                    &self.fighters[1],
                    &self.fighters[0],
                    &self.objects,
                    &mut self.rng,
                )
            } else {
                RawInput::default()
            }
        } else {
            p2_human_input
        };

        // Always push inputs into the 6-frame buffer even during hitstop so cancels feel snappy!
        self.buffers[0].push_frame(p1_input);
        self.buffers[1].push_frame(p2_input);

        // Smooth delayed health bar drain & decay screen shake / particles / callouts
        for f in &mut self.fighters {
            if f.display_hp > f.hp {
                f.display_hp = (f.display_hp - 3.2).max(f.hp);
            } else {
                f.display_hp = f.hp;
            }
        }
        self.screen_shake = (self.screen_shake * 0.84 - 0.15).max(0.0);
        self.update_particles_and_props();

        if self.hitstop_frames > 0 {
            self.hitstop_frames -= 1;
            return;
        }

        match self.phase {
            RoundPhase::Intro { frames_left } => {
                if frames_left <= 1 {
                    self.phase = RoundPhase::Fighting;
                    self.spawn_callout(
                        Vec2::new(
                            self.manifest.viewport_width * 0.5,
                            self.manifest.viewport_height * 0.34,
                        ),
                        "FIGHT!",
                        [255, 220, 60, 255],
                    );
                } else {
                    self.phase = RoundPhase::Intro {
                        frames_left: frames_left - 1,
                    };
                }
                return;
            }
            RoundPhase::RoundOver {
                winner_slot,
                frames_left,
            } => {
                self.step_fighter_physics_only(0);
                self.step_fighter_physics_only(1);
                if frames_left <= 1 {
                    if let Some(w) = winner_slot {
                        if self.fighters[w as usize].rounds_won >= ROUNDS_TO_WIN {
                            self.phase = RoundPhase::MatchOver { winner_slot: w };
                            return;
                        }
                    }
                    self.round_number = self.round_number.saturating_add(1);
                    self.start_round();
                } else {
                    self.phase = RoundPhase::RoundOver {
                        winner_slot,
                        frames_left: frames_left - 1,
                    };
                }
                return;
            }
            RoundPhase::MatchOver { .. } => {
                self.step_fighter_physics_only(0);
                self.step_fighter_physics_only(1);
                return;
            }
            RoundPhase::Fighting => {}
        }

        // Countdown timer
        if self.timer_frames > 0 {
            self.timer_frames -= 1;
        }

        // Auto-face opponent when neutral on the ground
        self.update_auto_facing();

        // Update fighters (actions + physics)
        for slot in 0..2 {
            self.step_fighter(slot);
        }

        // Prevent fighters from overlapping horizontally (pushbox separation)
        self.resolve_fighter_pushboxes();

        // Resolve melee attacks & command grabs
        self.resolve_melee_hits();

        // Update firewalls & projectiles
        self.step_firewalls();
        self.step_projectiles();

        // Check KO or Timeout
        self.check_round_end();
    }

    fn update_particles_and_props(&mut self) {
        for obj in &mut self.objects {
            if obj.shake_frames > 0 {
                obj.shake_frames -= 1;
                let mag = obj.shake_frames as f32 * 0.8;
                obj.offset = Vec2::new(
                    self.rng.next_signed() * mag,
                    self.rng.next_signed() * mag * 0.5,
                );
            } else {
                obj.offset = Vec2::ZERO;
            }
        }

        let floor_y = self.effective_floor_y();
        let arena_w = self.manifest.viewport_width;

        for frag in &mut self.fragments {
            frag.vel.y += GRAVITY * 0.84 * FIXED_DT;
            let half_ext = (frag.size.x.min(frag.size.y) * 0.42).max(3.0);
            let prev_bottom = frag.pos.y + half_ext;
            frag.pos += frag.vel * FIXED_DT;
            frag.rotation += frag.angular_vel * FIXED_DT;

            // Keep shattered DOM pieces inside the viewport walls
            if frag.pos.x < half_ext + 8.0 {
                frag.pos.x = half_ext + 8.0;
                frag.vel.x = frag.vel.x.abs() * 0.55;
            } else if frag.pos.x > arena_w - half_ext - 8.0 {
                frag.pos.x = arena_w - half_ext - 8.0;
                frag.vel.x = -frag.vel.x.abs() * 0.55;
            }

            // Bounce once or twice on intact solid dashboard cards/tables when descending
            let mut bounced = false;
            if frag.vel.y > 45.0 && frag.bounces < 2 {
                for obj in &self.objects {
                    if !obj.intact || !obj.data.physics.solid {
                        continue;
                    }
                    let r = obj.data.rect;
                    if frag.pos.x > r.left()
                        && frag.pos.x < r.right()
                        && prev_bottom <= r.top() + 8.0
                        && frag.pos.y + half_ext >= r.top()
                    {
                        frag.pos.y = r.top() - half_ext;
                        frag.vel.y = -frag.vel.y * 0.44;
                        frag.vel.x *= 0.78;
                        frag.angular_vel *= 0.72;
                        frag.bounces = frag.bounces.saturating_add(1);
                        bounced = true;
                        break;
                    }
                }
            }

            // Bounce & clatter along the main arena floor
            if !bounced && frag.pos.y + half_ext >= floor_y && frag.vel.y >= 0.0 {
                frag.pos.y = floor_y - half_ext;
                if frag.vel.y > 55.0 && frag.bounces < 4 {
                    frag.vel.y = -frag.vel.y * 0.46;
                    frag.vel.x *= 0.75;
                    frag.angular_vel *= 0.70;
                    frag.bounces = frag.bounces.saturating_add(1);
                } else {
                    frag.vel.y = 0.0;
                    frag.vel.x *= 0.80;
                    frag.angular_vel *= 0.65;
                }
            }

            frag.ttl = frag.ttl.saturating_sub(1);
        }
        self.fragments.retain(|f| f.ttl > 0);

        for p in &mut self.particles {
            p.pos += p.vel * FIXED_DT;
            if p.kind == ParticleKind::PropShard {
                p.vel.y += GRAVITY * 0.65 * FIXED_DT;
            }
            p.ttl = p.ttl.saturating_sub(1);
        }
        self.particles.retain(|p| p.ttl > 0);

        for c in &mut self.callouts {
            c.pos.y -= 28.0 * FIXED_DT;
            c.ttl = c.ttl.saturating_sub(1);
        }
        self.callouts.retain(|c| c.ttl > 0);
    }

    fn update_auto_facing(&mut self) {
        let x0 = self.fighters[0].pos.x;
        let x1 = self.fighters[1].pos.x;
        for (idx, other_x) in [(0usize, x1), (1usize, x0)] {
            let f = &mut self.fighters[idx];
            if f.grounded && f.can_act() && (other_x - f.pos.x).abs() > 4.0 {
                f.facing = if other_x >= f.pos.x {
                    Facing::Right
                } else {
                    Facing::Left
                };
            }
        }
    }

    fn step_fighter_physics_only(&mut self, slot: usize) {
        self.fighters[slot].anim_tick = self.fighters[slot].anim_tick.wrapping_add(1);
        self.apply_fighter_kinematics(slot);
    }

    fn step_fighter(&mut self, slot: usize) {
        self.fighters[slot].anim_tick = self.fighters[slot].anim_tick.wrapping_add(1);
        if self.fighters[slot].drop_through_frames > 0 {
            self.fighters[slot].drop_through_frames -= 1;
        }

        let raw = self.buffers[slot].current();
        let dept = self.fighters[slot].department;
        let stats = dept.stats();

        // Advance active status timers
        match self.fighters[slot].status {
            FighterStatus::Hitstun { frames_left } => {
                if frames_left <= 1 {
                    self.fighters[slot].status = FighterStatus::Idle;
                    self.fighters[slot].combo_hits_taken = 0;
                } else {
                    self.fighters[slot].status = FighterStatus::Hitstun {
                        frames_left: frames_left - 1,
                    };
                }
            }
            FighterStatus::Blockstun { frames_left } => {
                if frames_left <= 1 {
                    self.fighters[slot].status = FighterStatus::Idle;
                } else {
                    self.fighters[slot].status = FighterStatus::Blockstun {
                        frames_left: frames_left - 1,
                    };
                }
            }
            FighterStatus::Knockdown { frames_left } => {
                if frames_left <= 1 {
                    if self.fighters[slot].hp <= 0.0 {
                        self.fighters[slot].status = FighterStatus::Ko;
                    } else {
                        self.fighters[slot].status = FighterStatus::Idle;
                        self.fighters[slot].combo_hits_taken = 0;
                    }
                } else {
                    self.fighters[slot].status = FighterStatus::Knockdown {
                        frames_left: frames_left - 1,
                    };
                }
            }
            FighterStatus::ParryStance { frames_left } => {
                self.fighters[slot].vel.x *= 0.75;
                if frames_left <= 1 {
                    self.fighters[slot].status = FighterStatus::Idle;
                } else {
                    self.fighters[slot].status = FighterStatus::ParryStance {
                        frames_left: frames_left - 1,
                    };
                }
            }
            FighterStatus::Dash { frames_left, dir } => {
                self.fighters[slot].vel.x = dir * stats.dash_speed;
                if frames_left <= 1 {
                    self.fighters[slot].status = FighterStatus::Idle;
                } else {
                    self.fighters[slot].status = FighterStatus::Dash {
                        frames_left: frames_left - 1,
                        dir,
                    };
                }
            }
            FighterStatus::Attack {
                spec,
                frame,
                hit_connected,
                mut spawned_effect,
            } => {
                if self.fighters[slot].grounded {
                    self.fighters[slot].vel.x *= 0.78;
                }
                // Trigger department signature projectiles/effects on the first active frame!
                if !spawned_effect && frame == spec.startup_frames {
                    spawned_effect = true;
                    self.trigger_move_side_effects(slot, spec.kind, raw);
                }
                let next_frame = frame + 1;
                if next_frame >= spec.total_frames() {
                    self.fighters[slot].status = FighterStatus::Idle;
                } else {
                    self.fighters[slot].status = FighterStatus::Attack {
                        spec,
                        frame: next_frame,
                        hit_connected,
                        spawned_effect,
                    };
                }
            }
            FighterStatus::Ko => {}
            FighterStatus::Idle | FighterStatus::Walk | FighterStatus::Crouch => {}
        }

        // Process buffered actions when fighter can act (or dash-cancel into attack!)
        let can_cancel_dash = matches!(self.fighters[slot].status, FighterStatus::Dash { .. });
        if self.fighters[slot].can_act() || can_cancel_dash {
            let mut started_action = false;

            if self.buffers[slot].consume(BufferedAction::Grab) {
                started_action = self.try_prop_grab_or_throw(slot);
            }

            if !started_action && self.buffers[slot].consume(BufferedAction::Special) {
                self.start_special_move(slot, raw);
                started_action = true;
            } else if !started_action && self.buffers[slot].consume(BufferedAction::Heavy) {
                let spec = self.select_attack_spec(slot, MoveKind::Heavy);
                self.fighters[slot].status = FighterStatus::Attack {
                    spec,
                    frame: 0,
                    hit_connected: false,
                    spawned_effect: false,
                };
                started_action = true;
            } else if !started_action && self.buffers[slot].consume(BufferedAction::Light) {
                let spec = self.select_attack_spec(slot, MoveKind::Light);
                self.fighters[slot].status = FighterStatus::Attack {
                    spec,
                    frame: 0,
                    hit_connected: false,
                    spawned_effect: false,
                };
                started_action = true;
            }

            if !started_action && (self.fighters[slot].can_act() || can_cancel_dash) {
                if self.fighters[slot].grounded
                    && self.buffers[slot].consume(BufferedAction::DropPlatform)
                {
                    if self.fighters[slot].standing_on_object.is_some() {
                        if can_cancel_dash {
                            self.fighters[slot].status = FighterStatus::Idle;
                        }
                        self.fighters[slot].drop_through_frames = 14;
                        self.fighters[slot].grounded = false;
                        self.fighters[slot].standing_on_object = None;
                        self.fighters[slot].pos.y += 4.0;
                    }
                } else if (self.fighters[slot].grounded || self.fighters[slot].air_jumps_left > 0)
                    && self.buffers[slot].consume(BufferedAction::Jump)
                {
                    if can_cancel_dash {
                        self.fighters[slot].status = FighterStatus::Idle;
                    }
                    if self.fighters[slot].grounded {
                        self.fighters[slot].vel.y = -stats.jump_speed;
                        self.fighters[slot].grounded = false;
                        self.fighters[slot].standing_on_object = None;
                        self.fighters[slot].air_jumps_left = 1;
                        let foot = self.fighters[slot].pos;
                        self.spawn_dust(foot, 5);
                    } else {
                        self.fighters[slot].air_jumps_left -= 1;
                        self.fighters[slot].vel.y = -stats.jump_speed * 0.88;
                        let axis = raw.axis_x();
                        if axis != 0.0 {
                            self.fighters[slot].vel.x = axis * stats.walk_speed * 1.05;
                        }
                        let foot = self.fighters[slot].pos;
                        self.spawn_dust(foot, 6);
                    }
                } else if self.fighters[slot].can_act() {
                    if self.fighters[slot].grounded
                        && self.buffers[slot].consume(BufferedAction::DashLeft)
                    {
                        self.fighters[slot].status = FighterStatus::Dash {
                            frames_left: 11,
                            dir: -1.0,
                        };
                        let foot = self.fighters[slot].pos;
                        self.spawn_dust(foot, 4);
                    } else if self.fighters[slot].grounded
                        && self.buffers[slot].consume(BufferedAction::DashRight)
                    {
                        self.fighters[slot].status = FighterStatus::Dash {
                            frames_left: 11,
                            dir: 1.0,
                        };
                        let foot = self.fighters[slot].pos;
                        self.spawn_dust(foot, 4);
                    } else {
                        let axis = raw.axis_x();
                        if self.fighters[slot].grounded && raw.down && axis == 0.0 {
                            self.fighters[slot].vel.x = 0.0;
                            self.fighters[slot].status = FighterStatus::Crouch;
                        } else if axis != 0.0 {
                            if self.fighters[slot].grounded {
                                self.fighters[slot].vel.x = axis * stats.walk_speed;
                                self.fighters[slot].status = FighterStatus::Walk;
                            } else {
                                // Smooth air control while preserving faster dash-jump momentum
                                let target_vx = axis * stats.walk_speed;
                                if self.fighters[slot].vel.x * axis < stats.walk_speed {
                                    self.fighters[slot].vel.x =
                                        self.fighters[slot].vel.x * 0.72 + target_vx * 0.28;
                                }
                            }
                        } else if self.fighters[slot].grounded {
                            self.fighters[slot].vel.x = 0.0;
                            self.fighters[slot].status = FighterStatus::Idle;
                        } else {
                            self.fighters[slot].vel.x *= 0.96;
                        }
                    }
                }
            }
        }

        self.apply_fighter_kinematics(slot);
    }

    fn start_special_move(&mut self, slot: usize, raw: RawInput) {
        let dept = self.fighters[slot].department;
        match dept {
            Department::HrLegal => {
                // Down + Special throws a [REDACTED] bar; neutral Special enters Policy Freeze counter stance!
                if raw.down || !self.fighters[slot].grounded {
                    let spec = move_spec_for(dept, MoveKind::Special);
                    self.fighters[slot].status = FighterStatus::Attack {
                        spec,
                        frame: 0,
                        hit_connected: false,
                        spawned_effect: false,
                    };
                } else {
                    self.fighters[slot].status = FighterStatus::ParryStance { frames_left: 24 };
                    let head = Vec2::new(
                        self.fighters[slot].pos.x,
                        self.fighters[slot].pos.y - 96.0,
                    );
                    self.spawn_callout(head, "POLICY STANCE", [180, 220, 255, 255]);
                }
            }
            Department::Sales => {
                // Lunge forward during Close-the-Deal command grab!
                let dir = self.fighters[slot].facing.sign();
                self.fighters[slot].vel.x = dir * 420.0;
                let spec = move_spec_for(dept, MoveKind::Special);
                self.fighters[slot].status = FighterStatus::Attack {
                    spec,
                    frame: 0,
                    hit_connected: false,
                    spawned_effect: false,
                };
            }
            _ => {
                let spec = move_spec_for(dept, MoveKind::Special);
                self.fighters[slot].status = FighterStatus::Attack {
                    spec,
                    frame: 0,
                    hit_connected: false,
                    spawned_effect: false,
                };
            }
        }
    }

    fn trigger_move_side_effects(&mut self, slot: usize, kind: MoveKind, _raw: RawInput) {
        let dept = self.fighters[slot].department;
        let dir = self.fighters[slot].facing.sign();
        let pos = self.fighters[slot].pos;

        match (dept, kind) {
            (Department::Engineering, MoveKind::Special) => {
                // Deploy temporary Hotfix Firewall barrier!
                self.firewalls.retain(|fw| fw.owner_slot != slot as u8);
                let fw_x = if dir > 0.0 {
                    pos.x + 42.0
                } else {
                    pos.x - 42.0 - 22.0
                };
                self.firewalls.push(FirewallShield {
                    owner_slot: slot as u8,
                    rect: Rect::new(fw_x, pos.y - 98.0, 22.0, 98.0),
                    ttl_frames: 190,
                    hp: 95.0,
                });
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 105.0),
                    "HOTFIX FIREWALL!",
                    [80, 235, 255, 255],
                );
            }
            (Department::Finance, MoveKind::Special) => {
                // Throw floating <td> spreadsheet cell projectile!
                let labels = ["<td>$REF!</td>", "<td>EBITDA</td>", "<td>#DIV/0!</td>", "<td>Q4 KPI</td>"];
                let idx = (self.rng.next_u32() as usize) % labels.len();
                self.projectiles.push(Projectile {
                    owner_slot: slot as u8,
                    pos: Vec2::new(pos.x + dir * 40.0, pos.y - 58.0),
                    vel: Vec2::new(dir * 520.0, 0.0),
                    size: Vec2::new(66.0, 26.0),
                    damage: 54.0,
                    knockback: 260.0,
                    rotation: 0.0,
                    spin_speed: 0.0,
                    ttl_frames: 140,
                    gravity_scale: 0.0,
                    visual: ProjectileVisual::SpreadsheetCell {
                        text: labels[idx].to_string(),
                    },
                });
            }
            (Department::Finance, MoveKind::Heavy) => {
                // Q4 Audit Slam: rattle & damage nearby dashboard props + spawn low shockwave!
                self.screen_shake = self.screen_shake.max(8.5);
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 108.0),
                    "Q4 AUDIT SLAM!",
                    [110, 255, 160, 255],
                );
                self.projectiles.push(Projectile {
                    owner_slot: slot as u8,
                    pos: Vec2::new(pos.x + dir * 56.0, pos.y - 18.0),
                    vel: Vec2::new(dir * 390.0, 0.0),
                    size: Vec2::new(68.0, 32.0),
                    damage: 42.0,
                    knockback: 310.0,
                    rotation: 0.0,
                    spin_speed: 0.0,
                    ttl_frames: 28,
                    gravity_scale: 0.0,
                    visual: ProjectileVisual::AuditShockwave,
                });
                let slam_zone = Rect::new(pos.x - 160.0, pos.y - 130.0, 320.0, 160.0);
                self.damage_arena_objects_in_rect(slam_zone, 40.0);
            }
            (Department::HrLegal, MoveKind::Special) => {
                // Throw [REDACTED] black-bar projectile!
                self.projectiles.push(Projectile {
                    owner_slot: slot as u8,
                    pos: Vec2::new(pos.x + dir * 38.0, pos.y - 60.0),
                    vel: Vec2::new(dir * 470.0, 0.0),
                    size: Vec2::new(78.0, 22.0),
                    damage: 58.0,
                    knockback: 285.0,
                    rotation: 0.0,
                    spin_speed: 0.0,
                    ttl_frames: 150,
                    gravity_scale: 0.0,
                    visual: ProjectileVisual::RedactedBar,
                });
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 104.0),
                    "[REDACTED]",
                    [255, 120, 140, 255],
                );
            }
            _ => {}
        }
    }

    fn try_prop_grab_or_throw(&mut self, slot: usize) -> bool {
        let dir = self.fighters[slot].facing.sign();
        let pos = self.fighters[slot].pos;
        let dept = self.fighters[slot].department;

        // If already holding a UI prop, hurl it across the viewport (spear throw for chart bars, spinning yeet for cards)!
        if let Some(held) = self.fighters[slot].held_prop.take() {
            if let Some(obj) = self.objects.iter_mut().find(|o| o.data.id == held.object_id) {
                obj.grabbed_by = None;
                let dmg = obj.data.interactions.throw_damage * 2.4 * held.affinity_bonus;
                let kb = obj.data.interactions.throw_knockback;
                let sprite_path = obj.data.sprite_path.clone();
                let visual_size = held.size;

                if held.kind == HeldPropKind::MeleeBar {
                    let long_side = visual_size.x.max(visual_size.y).clamp(36.0, 145.0);
                    let short_side = visual_size.x.min(visual_size.y).clamp(16.0, 48.0);
                    let vel = Vec2::new(dir * 735.0, -55.0);
                    let rotation = spear_rotation(visual_size, vel, dir);

                    self.projectiles.push(Projectile {
                        owner_slot: slot as u8,
                        pos: Vec2::new(pos.x + dir * 44.0, pos.y - 66.0),
                        vel,
                        size: Vec2::new(long_side, short_side),
                        damage: dmg * 1.15,
                        knockback: kb * 1.12,
                        rotation,
                        spin_speed: 0.0,
                        ttl_frames: 165,
                        gravity_scale: 0.14,
                        visual: ProjectileVisual::UiProp {
                            object_id: held.object_id,
                            sprite_path,
                            visual_size,
                            is_spear: true,
                        },
                    });
                } else {
                    let spin = if obj.data.interactions.throw_spin {
                        dir * 9.5
                    } else {
                        0.0
                    };
                    self.projectiles.push(Projectile {
                        owner_slot: slot as u8,
                        pos: Vec2::new(pos.x + dir * 42.0, pos.y - 62.0),
                        vel: Vec2::new(dir * 610.0, -135.0),
                        size: visual_size,
                        damage: dmg,
                        knockback: kb,
                        rotation: 0.0,
                        spin_speed: spin,
                        ttl_frames: 160,
                        gravity_scale: 0.28,
                        visual: ProjectileVisual::UiProp {
                            object_id: held.object_id,
                            sprite_path,
                            visual_size,
                            is_spear: false,
                        },
                    });
                }
            }

            let spec = move_spec_for(dept, MoveKind::PropGrabThrow);
            self.fighters[slot].status = FighterStatus::Attack {
                spec,
                frame: 0,
                hit_connected: true,
                spawned_effect: true,
            };
            let (label, col) = if held.kind == HeldPropKind::MeleeBar {
                ("SPEAR THROW!", [120, 255, 190, 255])
            } else {
                ("DOM YEET!", [255, 210, 90, 255])
            };
            self.spawn_callout(Vec2::new(pos.x, pos.y - 102.0), label, col);
            return true;
        }

        // Otherwise search for an adjacent intact grab-eligible UI element (prioritizing chart bars)!
        let reach = self.fighters[slot].body_rect().expand(48.0);
        let fighter_center = reach.center();
        let standing_on = self.fighters[slot].standing_on_object;
        let mut best_idx: Option<(usize, f32)> = None;
        for (idx, obj) in self.objects.iter().enumerate() {
            let is_oversized = (obj.data.rect.w > 260.0 && obj.data.rect.h > 140.0)
                || obj.data.rect.w > self.manifest.viewport_width * 0.30;
            let grabbable = obj.intact
                && obj.grabbed_by.is_none()
                && standing_on != Some(obj.data.id)
                && (!is_oversized || obj.data.is_melee_bar())
                && (obj.data.role == ObjectRole::ProjectileAmmo || obj.data.physics.detach_on_grab);
            if grabbable && obj.data.rect.intersects(reach) {
                let raw_d = (obj.data.rect.center() - fighter_center).length();
                let score = if obj.data.is_melee_bar() {
                    raw_d * 0.65
                } else {
                    raw_d
                };
                if best_idx.map(|(_, best_s)| score < best_s).unwrap_or(true) {
                    best_idx = Some((idx, score));
                }
            }
        }

        if let Some((idx, _)) = best_idx {
            let obj_id = self.objects[idx].data.id;
            let obj_center = self.objects[idx].data.rect.center();
            let raw_rect = self.objects[idx].data.rect;
            let is_bar = self.objects[idx].data.is_melee_bar();
            let affinity_bonus = if self.objects[idx]
                .data
                .interactions
                .character_affinity
                .iter()
                .any(|a| a.eq_ignore_ascii_case(dept.affinity_tag()))
            {
                1.25
            } else {
                1.0
            };
            let kind = if is_bar {
                HeldPropKind::MeleeBar
            } else {
                HeldPropKind::ThrowableCard
            };
            let size = if is_bar {
                Vec2::new(raw_rect.w.clamp(14.0, 136.0), raw_rect.h.clamp(14.0, 136.0))
            } else {
                Vec2::new(raw_rect.w.clamp(24.0, 140.0), raw_rect.h.clamp(18.0, 92.0))
            };

            self.objects[idx].intact = false;
            self.objects[idx].grabbed_by = Some(slot as u8);
            self.fighters[slot].held_prop = Some(HeldProp {
                object_id: obj_id,
                kind,
                durability: 3,
                max_durability: 3,
                size,
                affinity_bonus,
            });
            self.spawn_dust(obj_center, 6);
            if is_bar {
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 102.0),
                    "BAR EQUIPPED! (3x)",
                    [115, 255, 175, 255],
                );
            } else {
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 102.0),
                    "RIPPED DOM!",
                    [130, 235, 255, 255],
                );
            }
            return true;
        }

        false
    }

    fn apply_fighter_kinematics(&mut self, slot: usize) {
        let was_grounded_at_start = self.fighters[slot].grounded;
        let prev_y = self.fighters[slot].pos.y;
        let stats = self.fighters[slot].department.stats();
        let half_w = stats.width * 0.5;
        let floor_y = self.effective_floor_y();

        // Physical invariant: upward vertical velocity can NEVER coexist with `grounded = true`.
        if self.fighters[slot].vel.y < -0.5 {
            self.fighters[slot].grounded = false;
            self.fighters[slot].standing_on_object = None;
        }

        // Apply friction during hitstun/blockstun/knockdown on ground
        if self.fighters[slot].grounded
            && matches!(
                self.fighters[slot].status,
                FighterStatus::Hitstun { .. }
                    | FighterStatus::Blockstun { .. }
                    | FighterStatus::Knockdown { .. }
                    | FighterStatus::Ko
            )
        {
            self.fighters[slot].vel.x *= 0.84;
        }

        // Verify current supporting surface (platform or main floor) is still underneath the fighter
        if self.fighters[slot].grounded {
            if let Some(stand_id) = self.fighters[slot].standing_on_object {
                let still_supported = self.objects.iter().any(|o| {
                    o.data.id == stand_id
                        && o.intact
                        && o.data.physics.solid
                        && (self.fighters[slot].pos.x + half_w * 0.65) > o.data.rect.left()
                        && (self.fighters[slot].pos.x - half_w * 0.65) < o.data.rect.right()
                        && (self.fighters[slot].pos.y - o.data.rect.top()).abs() <= 3.0
                });
                if !still_supported {
                    self.fighters[slot].grounded = false;
                    self.fighters[slot].standing_on_object = None;
                }
            } else if (self.fighters[slot].pos.y - floor_y).abs() > 3.0 {
                self.fighters[slot].grounded = false;
            }
        }

        if self.fighters[slot].grounded {
            self.fighters[slot].vel.y = 0.0;
        } else {
            self.fighters[slot].vel.y += GRAVITY * FIXED_DT;
        }

        self.fighters[slot].pos += self.fighters[slot].vel * FIXED_DT;

        // Clamp horizontal arena boundaries & top ceiling so fighters can never fly off-screen
        let min_x = half_w + 16.0;
        let max_x = (self.manifest.viewport_width - half_w - 16.0).max(min_x + 40.0);
        self.fighters[slot].pos.x = self.fighters[slot].pos.x.clamp(min_x, max_x);

        let min_y = (stats.height * 0.55).min(48.0);
        if self.fighters[slot].pos.y < min_y {
            self.fighters[slot].pos.y = min_y;
            if self.fighters[slot].vel.y < 0.0 {
                self.fighters[slot].vel.y = 0.0;
            }
        }

        // One-way platform top landing when descending
        let new_y = self.fighters[slot].pos.y;
        let fx = self.fighters[slot].pos.x;
        let mut landed_on: Option<(u32, f32, bool)> = None;

        if self.fighters[slot].vel.y >= 0.0 && self.fighters[slot].drop_through_frames == 0 {
            for obj in &self.objects {
                if !obj.intact || !obj.data.physics.solid {
                    continue;
                }
                let r = obj.data.rect;
                let within_x = (fx + half_w * 0.65) > r.left() && (fx - half_w * 0.65) < r.right();
                if within_x
                    && prev_y <= r.top() + 10.0
                    && new_y >= r.top()
                    && landed_on.map(|(_, top_y, _)| r.top() < top_y).unwrap_or(true)
                {
                    landed_on = Some((obj.data.id, r.top(), obj.data.interactions.dust_on_land));
                }
            }
        }

        if let Some((obj_id, plat_y, dust)) = landed_on {
            if plat_y <= floor_y {
                self.fighters[slot].pos.y = plat_y;
                self.fighters[slot].vel.y = 0.0;
                self.fighters[slot].grounded = true;
                self.fighters[slot].air_jumps_left = 1;
                self.fighters[slot].standing_on_object = Some(obj_id);
                if !was_grounded_at_start && dust {
                    self.spawn_dust(Vec2::new(fx, plat_y), 5);
                }
                return;
            }
        }

        // Main arena floor collision
        if self.fighters[slot].pos.y >= floor_y {
            self.fighters[slot].pos.y = floor_y;
            self.fighters[slot].vel.y = 0.0;
            self.fighters[slot].grounded = true;
            self.fighters[slot].air_jumps_left = 1;
            self.fighters[slot].standing_on_object = None;
            if !was_grounded_at_start {
                self.spawn_dust(Vec2::new(fx, floor_y), 6);
            }
        }
    }

    fn resolve_fighter_pushboxes(&mut self) {
        let r0 = self.fighters[0].body_rect();
        let r1 = self.fighters[1].body_rect();
        if let Some(overlap) = r0.intersection(r1) {
            let push = (overlap.w * 0.5).min(14.0);
            if self.fighters[0].pos.x <= self.fighters[1].pos.x {
                self.fighters[0].pos.x -= push;
                self.fighters[1].pos.x += push;
            } else {
                self.fighters[0].pos.x += push;
                self.fighters[1].pos.x -= push;
            }
        }
    }

    fn select_attack_spec(&self, slot: usize, base_kind: MoveKind) -> MoveSpec {
        let dept = self.fighters[slot].department;
        if let Some(prop) = self.fighters[slot].held_prop {
            if prop.kind == HeldPropKind::MeleeBar {
                let bat_kind = match base_kind {
                    MoveKind::Light => MoveKind::BatLight,
                    MoveKind::Heavy => MoveKind::BatHeavy,
                    other => other,
                };
                let mut spec = move_spec_for(dept, bat_kind);
                spec.damage *= prop.affinity_bonus;
                spec.chip_damage *= prop.affinity_bonus;
                return spec;
            }
        }
        move_spec_for(dept, base_kind)
    }

    fn consume_held_bat_durability(&mut self, slot: usize, contact_pt: Vec2) {
        let dir = self.fighters[slot].facing.sign();
        let Some(mut prop) = self.fighters[slot].held_prop else {
            return;
        };
        if prop.kind != HeldPropKind::MeleeBar {
            return;
        }
        prop.durability = prop.durability.saturating_sub(1);
        if prop.durability == 0 {
            self.fighters[slot].held_prop = None;
            if let Some(obj) = self.objects.iter_mut().find(|o| o.data.id == prop.object_id) {
                obj.grabbed_by = None;
            }
            self.screen_shake = self.screen_shake.max(7.0);
            self.spawn_uv_shatter(
                prop.object_id,
                contact_pt,
                prop.size,
                dir * 0.55,
                Vec2::new(dir * 175.0, -145.0),
                6,
            );
            self.spawn_callout(
                Vec2::new(contact_pt.x, contact_pt.y - 28.0),
                "BAR SHATTERED!",
                [255, 195, 85, 255],
            );
        } else {
            self.fighters[slot].held_prop = Some(prop);
        }
    }

    fn resolve_melee_hits(&mut self) {
        let hb0 = self.fighters[0].active_hitbox();
        let hb1 = self.fighters[1].active_hitbox();
        let mut bat_used = [false; 2];

        // Allow heavy melee attacks and bat swings to damage destructible HazardProps (on their first active frame)
        for (slot, maybe_hb) in [(0usize, hb0), (1usize, hb1)] {
            let Some(hb) = maybe_hb else {
                continue;
            };
            if let FighterStatus::Attack { spec, frame, .. } = self.fighters[slot].status {
                let is_bat = matches!(spec.kind, MoveKind::BatLight | MoveKind::BatHeavy);
                if frame == spec.startup_frames + 1 && (hb.is_heavy || is_bat) {
                    let mult = if spec.kind == MoveKind::BatHeavy {
                        0.95
                    } else if hb.is_heavy {
                        0.70
                    } else {
                        0.50
                    };
                    if self.damage_arena_objects_in_rect(hb.rect, hb.damage * mult) > 0 && is_bat {
                        bat_used[slot] = true;
                        self.consume_held_bat_durability(slot, hb.rect.center());
                    }
                }
            }
        }

        for (attacker, defender, maybe_hb) in [(0usize, 1usize, hb0), (1usize, 0usize, hb1)] {
            let Some(hb) = maybe_hb else {
                continue;
            };
            let Some(hurt) = self.fighters[defender].hurtbox() else {
                continue;
            };
            if !hb.rect.intersects(hurt.rect) {
                continue;
            }

            let mut is_bat_swing = false;
            // Mark attack hit_connected so a single swing only hits once
            if let FighterStatus::Attack {
                spec,
                ref mut hit_connected,
                ..
            } = self.fighters[attacker].status
            {
                *hit_connected = true;
                is_bat_swing = matches!(spec.kind, MoveKind::BatLight | MoveKind::BatHeavy);
            }

            let contact_pt = hb
                .rect
                .intersection(hurt.rect)
                .map(|r| r.center())
                .unwrap_or_else(|| hurt.rect.center());

            self.apply_hit_to_fighter(attacker, defender, hb);

            if is_bat_swing && !bat_used[attacker] {
                self.consume_held_bat_durability(attacker, contact_pt);
            }
        }
    }

    fn apply_hit_to_fighter(&mut self, attacker: usize, defender: usize, hb: Hitbox) {
        let contact_pt = hb
            .rect
            .intersection(self.fighters[defender].body_rect())
            .map(|r| r.center())
            .unwrap_or_else(|| self.fighters[defender].body_rect().center());

        // Check HR/Legal "Policy Freeze" counter-parry!
        if !hb.unblockable_grab
            && matches!(
                self.fighters[defender].status,
                FighterStatus::ParryStance { .. }
            )
        {
            self.fighters[defender].status = FighterStatus::Idle;
            self.fighters[defender].meter = (self.fighters[defender].meter + 25.0).min(100.0);
            self.fighters[attacker].status = FighterStatus::Hitstun { frames_left: 36 };
            self.fighters[attacker].vel = Vec2::new(-hb.knockback.x * 0.55, -110.0);
            self.fighters[attacker].grounded = false;
            self.fighters[attacker].standing_on_object = None;
            self.fighters[attacker].hp = (self.fighters[attacker].hp - 38.0).max(0.0);
            self.hitstop_frames = 12;
            self.screen_shake = self.screen_shake.max(8.0);
            self.spawn_sparks(contact_pt, ParticleKind::BlockSpark, 12);
            self.spawn_callout(contact_pt, "POLICY FREEZE!", [100, 225, 255, 255]);
            return;
        }

        // Check back-to-block!
        let attacker_x = self.fighters[attacker].pos.x;
        let defender_x = self.fighters[defender].pos.x;
        let raw_def = self.buffers[defender].current();
        let holding_away = if attacker_x >= defender_x {
            raw_def.left
        } else {
            raw_def.right
        };
        let can_block = !hb.unblockable_grab
            && holding_away
            && (self.fighters[defender].can_act()
                || matches!(
                    self.fighters[defender].status,
                    FighterStatus::Blockstun { .. }
                ));

        if can_block {
            self.fighters[defender].hp = (self.fighters[defender].hp - hb.chip_damage).max(1.0);
            self.fighters[defender].status = FighterStatus::Blockstun {
                frames_left: hb.blockstun_frames,
            };
            self.fighters[defender].vel.x = hb.knockback.x * 0.42;
            self.fighters[attacker].meter = (self.fighters[attacker].meter + 5.0).min(100.0);
            self.fighters[defender].meter = (self.fighters[defender].meter + 7.0).min(100.0);
            self.hitstop_frames = (hb.hitstop_frames / 2).max(3);
            self.spawn_sparks(contact_pt, ParticleKind::BlockSpark, 7);
            return;
        }

        // Direct hit or Sales "Close the Deal" command grab!
        let mut total_damage = hb.damage;
        if hb.unblockable_grab && self.fighters[attacker].department == Department::Sales {
            // Slam opponent onto nearest KPI card or data table if one is nearby!
            let slam_zone = self.fighters[attacker].body_rect().expand(150.0);
            if let Some(widget_rect) = self
                .objects
                .iter()
                .filter(|o| o.intact && o.data.rect.intersects(slam_zone))
                .map(|o| o.data.rect)
                .next()
            {
                total_damage += 28.0;
                self.fighters[defender].pos.x = widget_rect
                    .center()
                    .x
                    .clamp(60.0, self.manifest.viewport_width - 60.0);
                self.damage_arena_objects_in_rect(widget_rect.expand(12.0), 55.0);
                self.spawn_callout(contact_pt, "DEAL CLOSED! +KPI SLAM", [255, 200, 70, 255]);
            } else {
                self.spawn_callout(contact_pt, "CLOSE THE DEAL!", [255, 200, 70, 255]);
            }
        }

        self.fighters[defender].hp = (self.fighters[defender].hp - total_damage).max(0.0);
        self.fighters[defender].combo_hits_taken =
            self.fighters[defender].combo_hits_taken.saturating_add(1);

        let def_stats = self.fighters[defender].department.stats();
        self.fighters[attacker].meter = (self.fighters[attacker].meter + 12.0).min(100.0);
        self.fighters[defender].meter =
            (self.fighters[defender].meter + 10.0 * def_stats.damage_taken_meter_mult).min(100.0);

        if hb.knockback.y < -80.0 || !self.fighters[defender].grounded {
            self.fighters[defender].vel = hb.knockback;
            self.fighters[defender].grounded = false;
            self.fighters[defender].standing_on_object = None;
        } else {
            self.fighters[defender].vel = Vec2::new(hb.knockback.x, 0.0);
        }

        if self.fighters[defender].hp <= 0.0 || hb.knockdown {
            self.fighters[defender].status = FighterStatus::Knockdown { frames_left: 42 };
        } else {
            self.fighters[defender].status = FighterStatus::Hitstun {
                frames_left: hb.hitstun_frames,
            };
        }

        self.hitstop_frames = hb.hitstop_frames;
        self.screen_shake = self
            .screen_shake
            .max(if hb.is_heavy { 7.5 } else { 3.2 });
        self.spawn_sparks(contact_pt, ParticleKind::HitSpark, if hb.is_heavy { 14 } else { 8 });

        if self.fighters[defender].combo_hits_taken >= 2 {
            let txt = format!("{} HIT!", self.fighters[defender].combo_hits_taken);
            self.spawn_callout(
                Vec2::new(contact_pt.x, contact_pt.y - 24.0),
                &txt,
                [255, 145, 70, 255],
            );
        }
    }

    fn step_firewalls(&mut self) {
        let mut zaps: Vec<(usize, Vec2, f32)> = Vec::new();
        for fw in &mut self.firewalls {
            fw.ttl_frames = fw.ttl_frames.saturating_sub(1);
            let enemy_slot = if fw.owner_slot == 0 { 1usize } else { 0usize };
            if let Some(hurt) = self.fighters[enemy_slot].hurtbox() {
                if fw.rect.intersects(hurt.rect) {
                    let dir = if self.fighters[enemy_slot].pos.x >= fw.rect.center().x {
                        1.0
                    } else {
                        -1.0
                    };
                    zaps.push((enemy_slot, fw.rect.center(), dir));
                    fw.hp -= 40.0;
                }
            }
        }
        self.firewalls.retain(|fw| fw.ttl_frames > 0 && fw.hp > 0.0);

        for (enemy_slot, pt, dir) in zaps {
            self.fighters[enemy_slot].hp = (self.fighters[enemy_slot].hp - 26.0).max(0.0);
            self.fighters[enemy_slot].vel = Vec2::new(dir * 260.0, -90.0);
            self.fighters[enemy_slot].grounded = false;
            self.fighters[enemy_slot].standing_on_object = None;
            self.fighters[enemy_slot].status = FighterStatus::Hitstun { frames_left: 14 };
            self.spawn_sparks(pt, ParticleKind::BlockSpark, 9);
            self.spawn_callout(pt, "403 FORBIDDEN", [80, 235, 255, 255]);
        }
    }

    fn step_projectiles(&mut self) {
        let old_projectiles = std::mem::take(&mut self.projectiles);
        let mut remaining = Vec::with_capacity(old_projectiles.len());
        let arena_w = self.manifest.viewport_width;
        let floor_y = self.effective_floor_y();

        for mut proj in old_projectiles {
            proj.ttl_frames = proj.ttl_frames.saturating_sub(1);
            if proj.ttl_frames == 0 {
                continue;
            }
            proj.vel.y += GRAVITY * proj.gravity_scale * FIXED_DT;
            proj.pos += proj.vel * FIXED_DT;
            if let ProjectileVisual::UiProp {
                visual_size,
                is_spear: true,
                ..
            } = proj.visual
            {
                let dir = if proj.vel.x >= 0.0 { 1.0 } else { -1.0 };
                proj.rotation = spear_rotation(visual_size, proj.vel, dir);
            } else {
                proj.rotation += proj.spin_speed * FIXED_DT;
            }

            if proj.pos.x < -80.0 || proj.pos.x > arena_w + 80.0 || proj.pos.y >= floor_y {
                if let ProjectileVisual::UiProp {
                    object_id,
                    visual_size,
                    ..
                } = proj.visual
                {
                    if proj.pos.y >= floor_y {
                        self.spawn_uv_shatter(
                            object_id,
                            Vec2::new(proj.pos.x, floor_y - visual_size.y.min(36.0) * 0.4),
                            visual_size,
                            proj.rotation,
                            Vec2::new(proj.vel.x * 0.35, -110.0),
                            8,
                        );
                    }
                }
                continue;
            }

            let pr = proj.rect();

            // Check collision with enemy Engineering Hotfix Firewall!
            let mut absorbed_by_firewall = false;
            for fw in &mut self.firewalls {
                if fw.owner_slot != proj.owner_slot && fw.rect.intersects(pr) {
                    fw.hp -= proj.damage * 0.6;
                    absorbed_by_firewall = true;
                    break;
                }
            }
            if absorbed_by_firewall {
                self.spawn_sparks(proj.pos, ParticleKind::BlockSpark, 8);
                if let ProjectileVisual::UiProp {
                    object_id,
                    visual_size,
                    ..
                } = proj.visual
                {
                    self.spawn_uv_shatter(
                        object_id,
                        proj.pos,
                        visual_size,
                        proj.rotation,
                        Vec2::new(-proj.vel.x * 0.25, -120.0),
                        8,
                    );
                }
                continue;
            }

            // Check collision with enemy fighter!
            let enemy_slot = if proj.owner_slot == 0 { 1usize } else { 0usize };
            let attacker_slot = proj.owner_slot as usize;
            if let Some(hurt) = self.fighters[enemy_slot].hurtbox() {
                if pr.intersects(hurt.rect) {
                    let dir = if proj.vel.x >= 0.0 { 1.0 } else { -1.0 };
                    let hb = Hitbox {
                        rect: pr,
                        damage: proj.damage,
                        chip_damage: (proj.damage * 0.16).max(4.0),
                        hitstun_frames: 17,
                        blockstun_frames: 11,
                        hitstop_frames: 6,
                        knockback: Vec2::new(dir * proj.knockback, -120.0),
                        is_heavy: matches!(proj.visual, ProjectileVisual::UiProp { .. }),
                        unblockable_grab: false,
                        knockdown: matches!(
                            proj.visual,
                            ProjectileVisual::UiProp { is_spear: true, .. }
                        ),
                    };
                    self.apply_hit_to_fighter(attacker_slot, enemy_slot, hb);
                    if let ProjectileVisual::UiProp {
                        object_id,
                        visual_size,
                        ..
                    } = proj.visual
                    {
                        self.spawn_uv_shatter(
                            object_id,
                            proj.pos,
                            visual_size,
                            proj.rotation,
                            Vec2::new(proj.vel.x * 0.22, -135.0),
                            9,
                        );
                    }
                    continue;
                }
            }

            remaining.push(proj);
        }

        self.projectiles = remaining;
    }

    fn damage_arena_objects_in_rect(&mut self, zone: Rect, damage: f32) -> usize {
        let mut hit_count = 0usize;
        let mut broken_props: Vec<(u32, Vec2, Vec2, usize)> = Vec::new();
        let mut max_shake = 0.0f32;

        for obj in &mut self.objects {
            if !obj.intact || !obj.data.rect.intersects(zone) {
                continue;
            }
            hit_count += 1;
            obj.shake_frames = 10;
            max_shake = max_shake.max(obj.data.interactions.heavy_hit_shake);

            if obj.data.role == ObjectRole::HazardProp || obj.data.physics.destructible {
                let actual_dmg = damage.max(obj.data.interactions.heavy_hit_hp_damage);
                obj.hp -= actual_dmg;
                if obj.hp <= 0.0 {
                    obj.hp = 0.0;
                    obj.intact = false;
                    broken_props.push((
                        obj.data.id,
                        obj.data.rect.center(),
                        Vec2::new(obj.data.rect.w, obj.data.rect.h),
                        obj.data.interactions.smash_fragments.max(10) as usize,
                    ));
                }
            }
        }

        if max_shake > 0.0 {
            self.screen_shake = self.screen_shake.max(max_shake);
        }
        for (obj_id, center, size, count) in broken_props {
            self.spawn_uv_shatter(
                obj_id,
                center,
                size,
                0.0,
                Vec2::new(0.0, -95.0),
                count,
            );
            self.spawn_callout(center, "TABLE DROPPED!", [255, 160, 80, 255]);
        }

        hit_count
    }

    fn check_round_end(&mut self) {
        let p1_dead = self.fighters[0].hp <= 0.0;
        let p2_dead = self.fighters[1].hp <= 0.0;
        let timeout = self.timer_frames == 0;

        if !p1_dead && !p2_dead && !timeout {
            return;
        }

        let winner_slot = if p1_dead && p2_dead {
            None
        } else if p2_dead {
            Some(0u8)
        } else if p1_dead {
            Some(1u8)
        } else {
            let pct0 = self.fighters[0].hp / self.fighters[0].max_hp;
            let pct1 = self.fighters[1].hp / self.fighters[1].max_hp;
            if (pct0 - pct1).abs() < 1e-4 {
                None
            } else if pct0 > pct1 {
                Some(0u8)
            } else {
                Some(1u8)
            }
        };

        if p1_dead {
            self.fighters[0].status = FighterStatus::Ko;
        }
        if p2_dead {
            self.fighters[1].status = FighterStatus::Ko;
        }

        if let Some(w) = winner_slot {
            self.fighters[w as usize].rounds_won += 1;
        }

        let banner = if timeout { "TIME OVER!" } else { "K.O.!" };
        self.spawn_callout(
            Vec2::new(
                self.manifest.viewport_width * 0.5,
                self.manifest.viewport_height * 0.34,
            ),
            banner,
            [255, 85, 85, 255],
        );

        self.phase = RoundPhase::RoundOver {
            winner_slot,
            frames_left: 110,
        };
    }

    fn spawn_dust(&mut self, foot: Vec2, count: usize) {
        for _ in 0..count {
            let vx = self.rng.next_signed() * 90.0;
            let vy = -20.0 - self.rng.next_f32() * 55.0;
            self.particles.push(Particle {
                pos: Vec2::new(foot.x + self.rng.next_signed() * 12.0, foot.y - 3.0),
                vel: Vec2::new(vx, vy),
                size: 4.0 + self.rng.next_f32() * 4.0,
                ttl: 18,
                max_ttl: 18,
                kind: ParticleKind::Dust,
                color_rgba: [215, 222, 235, 190],
            });
        }
    }

    fn spawn_sparks(&mut self, pt: Vec2, kind: ParticleKind, count: usize) {
        let color = match kind {
            ParticleKind::BlockSpark => [110, 215, 255, 245],
            _ => [255, 215, 75, 255],
        };
        for _ in 0..count {
            let vx = self.rng.next_signed() * 260.0;
            let vy = self.rng.next_signed() * 240.0;
            self.particles.push(Particle {
                pos: pt,
                vel: Vec2::new(vx, vy),
                size: 3.5 + self.rng.next_f32() * 4.5,
                ttl: 14,
                max_ttl: 14,
                kind,
                color_rgba: color,
            });
        }
    }

    /// Slices a cropped DOM element into an `cols x rows` UV grid of rotating, bouncing fragments.
    pub fn spawn_uv_shatter(
        &mut self,
        object_id: u32,
        origin_center: Vec2,
        full_size: Vec2,
        base_rotation: f32,
        impact_vel: Vec2,
        target_fragments: usize,
    ) {
        let target = target_fragments.clamp(4, 16);
        let w = full_size.x.clamp(16.0, 420.0);
        let h = full_size.y.clamp(14.0, 260.0);
        let aspect = w / h.max(1.0);

        let (cols, rows) = if aspect >= 2.2 {
            let r = if target >= 10 { 2 } else { 1 };
            ((target / r).clamp(3, 6), r)
        } else if aspect <= 0.55 {
            let c = if target >= 10 { 2 } else { 1 };
            (c, (target / c).clamp(3, 6))
        } else {
            let c = if target >= 10 { 4 } else { 3 };
            let r = if target >= 8 { 3 } else { 2 };
            (c, r)
        };

        let du = 1.0 / cols as f32;
        let dv = 1.0 / rows as f32;
        let piece_w = (w * du).max(6.0);
        let piece_h = (h * dv).max(6.0);
        let (sin_a, cos_a) = base_rotation.sin_cos();

        for gy in 0..rows {
            for gx in 0..cols {
                let u0 = gx as f32 * du;
                let v0 = gy as f32 * dv;
                let nx = (gx as f32 + 0.5) * du - 0.5;
                let ny = (gy as f32 + 0.5) * dv - 0.5;
                let lx = nx * w;
                let ly = ny * h;

                let world_offset = Vec2::new(lx * cos_a - ly * sin_a, lx * sin_a + ly * cos_a);
                let radial_x = nx * 260.0 + self.rng.next_signed() * 115.0;
                let radial_y = ny * 180.0 - 145.0 - self.rng.next_f32() * 175.0;
                let vel = Vec2::new(
                    impact_vel.x + radial_x,
                    (impact_vel.y + radial_y).min(-55.0),
                );
                let spin_dir = if (gx + gy) % 2 == 0 { 1.0 } else { -1.0 };
                let angular_vel = spin_dir * (5.5 + self.rng.next_f32() * 11.5);
                let ttl = 76 + (self.rng.next_u32() % 22) as u16;

                self.fragments.push(DomFragment {
                    object_id,
                    uv_rect: Rect::new(u0, v0, du, dv),
                    pos: origin_center + world_offset,
                    vel,
                    size: Vec2::new(piece_w, piece_h),
                    rotation: base_rotation,
                    angular_vel,
                    ttl,
                    max_ttl: ttl,
                    bounces: 0,
                });
            }
        }

        if self.fragments.len() > MAX_DOM_FRAGMENTS {
            let excess = self.fragments.len() - MAX_DOM_FRAGMENTS;
            self.fragments.drain(0..excess);
        }

        // Add a few bright micro-sparks at the fracture center for crisp visual feedback
        self.spawn_prop_shards(origin_center, 4);
    }

    fn spawn_prop_shards(&mut self, pt: Vec2, count: usize) {
        for _ in 0..count {
            let vx = self.rng.next_signed() * 310.0;
            let vy = -120.0 - self.rng.next_f32() * 240.0;
            self.particles.push(Particle {
                pos: pt,
                vel: Vec2::new(vx, vy),
                size: 6.0 + self.rng.next_f32() * 7.0,
                ttl: 34,
                max_ttl: 34,
                kind: ParticleKind::PropShard,
                color_rgba: [230, 238, 252, 240],
            });
        }
    }

    pub fn spawn_callout(&mut self, pos: Vec2, text: &str, color_rgba: [u8; 4]) {
        self.callouts.push(FloatingCallout {
            pos,
            text: text.to_string(),
            ttl: 52,
            color_rgba,
        });
    }
}

fn spear_rotation(visual_size: Vec2, vel: Vec2, dir: f32) -> f32 {
    let pitch = (vel.y / vel.x.abs().max(1.0)).atan();
    if visual_size.y > visual_size.x {
        // Vertical histogram bar: rotate 90 deg so its top points nose-first along flight!
        dir * (FRAC_PI_2 + pitch)
    } else {
        dir * pitch
    }
}
