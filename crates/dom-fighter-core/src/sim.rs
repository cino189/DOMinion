use crate::ai::AiController;
use crate::config::ObjectRole;
use crate::fighter::{
    move_spec_for, Department, Facing, FighterState, FighterStatus, MoveKind,
};
use crate::input::{BufferedAction, InputBuffer, RawInput};
use crate::manifest::{ArenaObject, StageManifest};
use crate::math::{Hitbox, Rect, Vec2, XorShift32};
use serde::{Deserialize, Serialize};

pub const FIXED_HZ: f32 = 60.0;
pub const FIXED_DT: f32 = 1.0 / FIXED_HZ;
pub const GRAVITY: f32 = 1720.0;
pub const ROUNDS_TO_WIN: u8 = 2;
pub const ROUND_TIME_SECONDS: u32 = 99;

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
        size: Vec2,
    },
    AuditShockwave,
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
                let spec = move_spec_for(dept, MoveKind::Heavy);
                self.fighters[slot].status = FighterStatus::Attack {
                    spec,
                    frame: 0,
                    hit_connected: false,
                    spawned_effect: false,
                };
                started_action = true;
            } else if !started_action && self.buffers[slot].consume(BufferedAction::Light) {
                let spec = move_spec_for(dept, MoveKind::Light);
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

        // If already holding a UI prop, hurl it across the viewport!
        if let Some(held_id) = self.fighters[slot].held_prop_id.take() {
            if let Some(obj) = self.objects.iter_mut().find(|o| o.data.id == held_id) {
                obj.grabbed_by = None;
                let affinity_bonus = if obj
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
                let dmg = obj.data.interactions.throw_damage * 2.4 * affinity_bonus;
                let kb = obj.data.interactions.throw_knockback;
                let spin = if obj.data.interactions.throw_spin {
                    dir * 9.5
                } else {
                    0.0
                };
                let size = Vec2::new(
                    obj.data.rect.w.clamp(24.0, 140.0),
                    obj.data.rect.h.clamp(18.0, 90.0),
                );
                let sprite_path = obj.data.sprite_path.clone();

                self.projectiles.push(Projectile {
                    owner_slot: slot as u8,
                    pos: Vec2::new(pos.x + dir * 42.0, pos.y - 62.0),
                    vel: Vec2::new(dir * 610.0, -135.0),
                    size,
                    damage: dmg,
                    knockback: kb,
                    rotation: 0.0,
                    spin_speed: spin,
                    ttl_frames: 160,
                    gravity_scale: 0.28,
                    visual: ProjectileVisual::UiProp {
                        object_id: held_id,
                        sprite_path,
                        size,
                    },
                });
            }

            let spec = move_spec_for(dept, MoveKind::PropGrabThrow);
            self.fighters[slot].status = FighterStatus::Attack {
                spec,
                frame: 0,
                hit_connected: true,
                spawned_effect: true,
            };
            self.spawn_callout(
                Vec2::new(pos.x, pos.y - 102.0),
                "DOM YEET!",
                [255, 210, 90, 255],
            );
            return true;
        }

        // Otherwise search for an adjacent intact grab-eligible UI element!
        let reach = self.fighters[slot].body_rect().expand(42.0);
        let fighter_center = reach.center();
        let mut best_idx: Option<(usize, f32)> = None;
        for (idx, obj) in self.objects.iter().enumerate() {
            let grabbable = obj.intact
                && obj.grabbed_by.is_none()
                && (obj.data.role == ObjectRole::ProjectileAmmo || obj.data.physics.detach_on_grab);
            if grabbable && obj.data.rect.intersects(reach) {
                let d = (obj.data.rect.center() - fighter_center).length();
                if best_idx.map(|(_, best_d)| d < best_d).unwrap_or(true) {
                    best_idx = Some((idx, d));
                }
            }
        }

        if let Some((idx, _)) = best_idx {
            let obj_id = self.objects[idx].data.id;
            let obj_center = self.objects[idx].data.rect.center();
            self.objects[idx].intact = false;
            self.objects[idx].grabbed_by = Some(slot as u8);
            self.fighters[slot].held_prop_id = Some(obj_id);
            self.spawn_dust(obj_center, 6);
            self.spawn_callout(
                Vec2::new(pos.x, pos.y - 102.0),
                "RIPPED DOM!",
                [130, 235, 255, 255],
            );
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

    fn resolve_melee_hits(&mut self) {
        let hb0 = self.fighters[0].active_hitbox();
        let hb1 = self.fighters[1].active_hitbox();

        // Also allow heavy melee attacks to damage destructible HazardProps (like data tables!)
        if let Some(hb) = hb0 {
            if hb.is_heavy {
                self.damage_arena_objects_in_rect(hb.rect, hb.damage * 0.45);
            }
        }
        if let Some(hb) = hb1 {
            if hb.is_heavy {
                self.damage_arena_objects_in_rect(hb.rect, hb.damage * 0.45);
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

            // Mark attack hit_connected so a single swing only hits once
            if let FighterStatus::Attack {
                ref mut hit_connected,
                ..
            } = self.fighters[attacker].status
            {
                *hit_connected = true;
            }

            self.apply_hit_to_fighter(attacker, defender, hb);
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
            proj.rotation += proj.spin_speed * FIXED_DT;

            if proj.pos.x < -80.0 || proj.pos.x > arena_w + 80.0 || proj.pos.y > floor_y + 30.0 {
                if matches!(proj.visual, ProjectileVisual::UiProp { .. }) && proj.pos.y >= floor_y {
                    self.spawn_prop_shards(Vec2::new(proj.pos.x, floor_y), 8);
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
                        knockdown: false,
                    };
                    self.apply_hit_to_fighter(attacker_slot, enemy_slot, hb);
                    if matches!(proj.visual, ProjectileVisual::UiProp { .. }) {
                        self.spawn_prop_shards(proj.pos, 10);
                    }
                    continue;
                }
            }

            remaining.push(proj);
        }

        self.projectiles = remaining;
    }

    fn damage_arena_objects_in_rect(&mut self, zone: Rect, damage: f32) {
        let mut broken_centers: Vec<(Vec2, u32)> = Vec::new();
        let mut max_shake = 0.0f32;

        for obj in &mut self.objects {
            if !obj.intact || !obj.data.rect.intersects(zone) {
                continue;
            }
            obj.shake_frames = 10;
            max_shake = max_shake.max(obj.data.interactions.heavy_hit_shake);

            if obj.data.role == ObjectRole::HazardProp || obj.data.physics.destructible {
                let actual_dmg = damage.max(obj.data.interactions.heavy_hit_hp_damage);
                obj.hp -= actual_dmg;
                if obj.hp <= 0.0 {
                    obj.hp = 0.0;
                    obj.intact = false;
                    broken_centers.push((
                        obj.data.rect.center(),
                        obj.data.interactions.smash_fragments.max(8),
                    ));
                }
            }
        }

        if max_shake > 0.0 {
            self.screen_shake = self.screen_shake.max(max_shake);
        }
        for (center, count) in broken_centers {
            self.spawn_prop_shards(center, count as usize);
            self.spawn_callout(center, "TABLE DROPPED!", [255, 160, 80, 255]);
        }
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
