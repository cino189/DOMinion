use crate::ai::AiController;
use crate::config::ObjectRole;
use crate::fighter::{
    move_spec_for, prop_size_damage_factor, Department, Facing, FighterState, FighterStatus,
    HeldProp, HeldPropKind, MoveKind, MoveSpec, MAX_THROW_CHARGE_FRAMES, is_perfect_throw_power,
    throw_power_for_frames,
};

/// Impact speed (px/s) at which a thrown prop deals its nominal damage/knockback.
const THROW_REFERENCE_SPEED: f32 = 700.0;
/// Launch speed multiplier for a throw released in the perfect zone of the meter.
const PERFECT_THROW_SPEED_MULT: f32 = 1.18;
/// Flat damage multiplier for a throw released in the perfect zone of the meter.
const PERFECT_THROW_DAMAGE_MULT: f32 = 1.3;
use crate::input::{BufferedAction, InputBuffer, RawInput};
use crate::manifest::{ArenaObject, StageManifest};
use crate::math::{Hitbox, Rect, Vec2, XorShift32};
use crate::physics::{DomPhysicsWorld, PhysicsStepEvents, ThrownImpactTarget};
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
    /// True while held inside an intact destructible parent container (e.g. a data table).
    #[serde(default)]
    pub locked_in_parent: bool,
    /// True when knocked out of its static DOM slot into the Box2D rigid-body simulation.
    #[serde(default)]
    pub dislodged: bool,
    #[serde(default)]
    pub dynamic_pos: Vec2,
    #[serde(default)]
    pub dynamic_vel: Vec2,
    #[serde(default)]
    pub dynamic_size: Vec2,
    #[serde(default)]
    pub rotation: f32,
    #[serde(default)]
    pub angular_vel: f32,
    #[serde(default)]
    pub hazard_owner: Option<u8>,
}

impl RuntimeArenaObject {
    pub fn new(data: ArenaObject) -> Self {
        let hp = data.physics.hp;
        let center = data.rect.center();
        let size = Vec2::new(data.rect.w, data.rect.h);
        Self {
            data,
            hp,
            intact: true,
            grabbed_by: None,
            shake_frames: 0,
            offset: Vec2::ZERO,
            locked_in_parent: false,
            dislodged: false,
            dynamic_pos: center,
            dynamic_vel: Vec2::ZERO,
            dynamic_size: size,
            rotation: 0.0,
            angular_vel: 0.0,
            hazard_owner: None,
        }
    }

    pub fn reset(&mut self) {
        self.hp = self.data.physics.max_hp;
        self.intact = true;
        self.grabbed_by = None;
        self.shake_frames = 0;
        self.offset = Vec2::ZERO;
        self.locked_in_parent = false;
        self.dislodged = false;
        self.dynamic_pos = self.data.rect.center();
        self.dynamic_vel = Vec2::ZERO;
        self.dynamic_size = Vec2::new(self.data.rect.w, self.data.rect.h);
        self.rotation = 0.0;
        self.angular_vel = 0.0;
        self.hazard_owner = None;
    }

    /// Original DOM layout slot on the captured web page.
    pub fn original_rect(&self) -> Rect {
        self.data.rect
    }

    pub fn world_rect(&self) -> Rect {
        if self.dislodged {
            let (sin_a, cos_a) = self.rotation.sin_cos();
            let aabb_w = self.dynamic_size.x * cos_a.abs() + self.dynamic_size.y * sin_a.abs();
            let aabb_h = self.dynamic_size.x * sin_a.abs() + self.dynamic_size.y * cos_a.abs();
            Rect::new(
                self.dynamic_pos.x - aabb_w * 0.5,
                self.dynamic_pos.y - aabb_h * 0.5,
                aabb_w,
                aabb_h,
            )
        } else {
            Rect::new(
                self.data.rect.x + self.offset.x,
                self.data.rect.y + self.offset.y,
                self.data.rect.w,
                self.data.rect.h,
            )
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProjectileVisual {
    UiProp {
        object_id: u32,
        sprite_path: Option<String>,
        visual_size: Vec2,
        is_spear: bool,
        heavy_knockdown: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DomFragment {
    #[serde(default)]
    pub uid: u64,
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
    #[serde(default)]
    pub uid: u64,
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
    #[serde(default)]
    pub bounces: u8,
    #[serde(default)]
    pub bounce_cooldown: u8,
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
    Intro {
        frames_left: u16,
    },
    Fighting,
    RoundOver {
        winner_slot: Option<u8>,
        frames_left: u16,
    },
    MatchOver {
        winner_slot: u8,
    },
}

#[derive(Debug, Clone, Copy)]
struct LoosePropHit {
    attacker: usize,
    defender: usize,
    oid: u32,
    hb: Hitbox,
    pos: Vec2,
    size: Vec2,
    rot: f32,
    vel: Vec2,
    shatter: bool,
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
    pub physics: DomPhysicsWorld,
    next_physics_uid: u64,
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
        let floor_y = manifest.floor_y.clamp(
            manifest.viewport_height * 0.45,
            manifest.viewport_height - 16.0,
        );
        let p1_spawn = Vec2::new((manifest.viewport_width * 0.24).max(110.0), floor_y);
        let p2_spawn = Vec2::new(
            (manifest.viewport_width * 0.76).min(manifest.viewport_width - 110.0),
            floor_y,
        );

        let mut objects: Vec<RuntimeArenaObject> = manifest
            .objects
            .iter()
            .cloned()
            .map(RuntimeArenaObject::new)
            .collect();
        Self::refresh_locked_children(&mut objects);
        let fighters = [
            FighterState::new(0, p1_dept, p1_spawn, Facing::Right),
            FighterState::new(1, p2_dept, p2_spawn, Facing::Left),
        ];
        let physics = DomPhysicsWorld::new(&manifest, floor_y, &objects, &fighters);

        Self {
            manifest,
            objects,
            fighters,
            buffers: [InputBuffer::default(), InputBuffer::default()],
            p2_ai_enabled,
            ai: AiController::default(),
            projectiles: Vec::new(),
            firewalls: Vec::new(),
            fragments: Vec::new(),
            particles: Vec::new(),
            callouts: Vec::new(),
            physics,
            next_physics_uid: 1,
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
        self.manifest.floor_y.clamp(
            self.manifest.viewport_height * 0.45,
            self.manifest.viewport_height - 16.0,
        )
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
        Self::refresh_locked_children(&mut self.objects);
        self.projectiles.clear();
        self.firewalls.clear();
        self.fragments.clear();
        self.particles.clear();
        self.callouts.clear();
        self.physics = DomPhysicsWorld::new(&self.manifest, floor_y, &self.objects, &self.fighters);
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
                let _ = self.step_box2d_world(false);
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
                let _ = self.step_box2d_world(false);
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

        // Resolve melee attacks & command grabs (plus swatting loose Box2D DOM props!)
        self.resolve_melee_hits();

        // Update firewalls, step Box2D rigid-body world, and resolve projectiles
        self.step_firewalls();
        self.physics.sync_firewalls(&self.firewalls);
        let phys_events = self.step_box2d_world(true);
        self.step_projectiles(&phys_events);

        // Check KO or Timeout
        self.check_round_end();
    }

    fn refresh_locked_children(objects: &mut [RuntimeArenaObject]) {
        let intact_containers: std::collections::BTreeSet<u32> = objects
            .iter()
            .filter(|o| o.intact && !o.dislodged && o.data.is_destructible_container())
            .map(|o| o.data.id)
            .collect();
        for obj in objects {
            obj.locked_in_parent = obj
                .data
                .parent_id
                .is_some_and(|pid| intact_containers.contains(&pid));
        }
    }

    fn alloc_physics_uid(&mut self) -> u64 {
        let id = self.next_physics_uid;
        self.next_physics_uid = self.next_physics_uid.wrapping_add(1).max(1);
        id
    }

    fn update_particles_and_props(&mut self) {
        for obj in &mut self.objects {
            if obj.shake_frames > 0 && !obj.dislodged {
                obj.shake_frames -= 1;
                let mag = obj.shake_frames as f32 * 0.8;
                obj.offset = Vec2::new(
                    self.rng.next_signed() * mag,
                    self.rng.next_signed() * mag * 0.5,
                );
            } else {
                obj.shake_frames = 0;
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

    fn step_box2d_world(&mut self, allow_prop_fighter_hits: bool) -> PhysicsStepEvents {
        self.physics.sync_fighters(&self.fighters, FIXED_DT);
        let events = self.physics.step(FIXED_DT);

        // 1. Sync Box2D UV-sliced fragments & increment bounce counts from Box2D contacts
        let mut expired_frags = Vec::new();
        for frag in &mut self.fragments {
            if let Some(pose) = self.physics.fragment_pose(frag.uid) {
                frag.pos = pose.pos_px;
                frag.vel = pose.vel_px;
                frag.rotation = pose.rotation;
                frag.angular_vel = pose.angular_vel;
            }
            if events.bounced_fragments.contains(&frag.uid) {
                frag.bounces = frag.bounces.saturating_add(1);
            }
            frag.ttl = frag.ttl.saturating_sub(1);
            if frag.ttl == 0 {
                expired_frags.push(frag.uid);
            }
        }
        if !expired_frags.is_empty() {
            for uid in expired_frags {
                self.physics.remove_fragment(uid);
            }
            self.fragments.retain(|f| f.ttl > 0);
        }

        // 2. Sync dislodged loose DOM props & resolve Box2D capsule impacts from swatted props!
        let mut loose_fighter_hits: Vec<LoosePropHit> = Vec::new();
        for idx in 0..self.objects.len() {
            if !self.objects[idx].intact || !self.objects[idx].dislodged {
                continue;
            }
            let oid = self.objects[idx].data.id;
            let pre_vel = self.objects[idx].dynamic_vel;
            if let Some(pose) = self.physics.loose_prop_pose(oid) {
                self.objects[idx].dynamic_pos = pose.pos_px;
                self.objects[idx].dynamic_vel = pose.vel_px;
                self.objects[idx].rotation = pose.rotation;
                self.objects[idx].angular_vel = pose.angular_vel;
            }

            let post_speed = self.objects[idx].dynamic_vel.length();
            let effective_speed = pre_vel.length().max(post_speed);

            if allow_prop_fighter_hits {
                if let Some(owner) = self.objects[idx].hazard_owner {
                    let enemy_slot = if owner == 0 { 1usize } else { 0usize };
                    let prop_rect = self.objects[idx].world_rect();
                    let box2d_impact = events
                        .loose_fighter_impacts
                        .iter()
                        .filter(|&&(imp_oid, slot, _, _)| {
                            imp_oid == oid && slot as usize == enemy_slot
                        })
                        .max_by(|a, b| a.3.total_cmp(&b.3));
                    let aabb_hit = self.fighters[enemy_slot]
                        .hurtbox()
                        .map(|h| prop_rect.intersects(h.rect))
                        .unwrap_or(false);

                    if let Some(&(_, _, _, approach_px)) =
                        box2d_impact.filter(|_| effective_speed >= 155.0)
                    {
                        let hit_speed = effective_speed.max(approach_px);
                        let dir = if pre_vel.x.abs() > 5.0 {
                            pre_vel.x.signum()
                        } else if self.fighters[enemy_slot].pos.x >= self.objects[idx].dynamic_pos.x
                        {
                            1.0
                        } else {
                            -1.0
                        };
                        let mass = self.objects[idx].data.physics.mass.clamp(0.6, 2.5);
                        let size_mult = prop_size_damage_factor(Vec2::new(
                            self.objects[idx].data.rect.w,
                            self.objects[idx].data.rect.h,
                        ));
                        let dmg = ((hit_speed * 0.082) * mass * size_mult).clamp(16.0, 128.0);
                        let kb = (hit_speed * 0.46 * (0.80 + 0.25 * size_mult)).clamp(170.0, 460.0);
                        let shatter = hit_speed > 540.0;
                        let hb = Hitbox {
                            rect: prop_rect.expand(16.0),
                            damage: dmg,
                            chip_damage: (dmg * 0.16).max(4.0),
                            hitstun_frames: 16,
                            blockstun_frames: 10,
                            hitstop_frames: 5,
                            knockback: Vec2::new(dir * kb, -115.0),
                            is_heavy: hit_speed > 360.0,
                            unblockable_grab: false,
                            knockdown: shatter,
                        };
                        self.objects[idx].hazard_owner = None;
                        loose_fighter_hits.push(LoosePropHit {
                            attacker: owner as usize,
                            defender: enemy_slot,
                            oid,
                            hb,
                            pos: self.objects[idx].dynamic_pos,
                            size: self.objects[idx].dynamic_size,
                            rot: self.objects[idx].rotation,
                            vel: pre_vel,
                            shatter,
                        });
                        continue;
                    } else if aabb_hit && effective_speed >= 155.0 {
                        let dir = if pre_vel.x >= 0.0 { 1.0 } else { -1.0 };
                        let mass = self.objects[idx].data.physics.mass.clamp(0.6, 2.5);
                        let size_mult = prop_size_damage_factor(Vec2::new(
                            self.objects[idx].data.rect.w,
                            self.objects[idx].data.rect.h,
                        ));
                        let dmg = ((effective_speed * 0.082) * mass * size_mult).clamp(16.0, 128.0);
                        let kb = (effective_speed * 0.46 * (0.80 + 0.25 * size_mult))
                            .clamp(170.0, 460.0);
                        let shatter = effective_speed > 540.0;
                        let hb = Hitbox {
                            rect: prop_rect,
                            damage: dmg,
                            chip_damage: (dmg * 0.16).max(4.0),
                            hitstun_frames: 16,
                            blockstun_frames: 10,
                            hitstop_frames: 5,
                            knockback: Vec2::new(dir * kb, -115.0),
                            is_heavy: effective_speed > 360.0,
                            unblockable_grab: false,
                            knockdown: shatter,
                        };
                        self.objects[idx].hazard_owner = None;
                        loose_fighter_hits.push(LoosePropHit {
                            attacker: owner as usize,
                            defender: enemy_slot,
                            oid,
                            hb,
                            pos: self.objects[idx].dynamic_pos,
                            size: self.objects[idx].dynamic_size,
                            rot: self.objects[idx].rotation,
                            vel: pre_vel,
                            shatter,
                        });
                        continue;
                    }
                }
            }

            if post_speed < 155.0 {
                self.objects[idx].hazard_owner = None;
            }
        }

        for hit in loose_fighter_hits {
            self.apply_hit_to_fighter(hit.attacker, hit.defender, hit.hb);
            if hit.shatter {
                if let Some(obj) = self.objects.iter_mut().find(|o| o.data.id == hit.oid) {
                    obj.intact = false;
                    obj.dislodged = false;
                }
                self.physics.remove_loose_prop(hit.oid);
                self.spawn_uv_shatter(
                    hit.oid,
                    hit.pos,
                    hit.size,
                    hit.rot,
                    Vec2::new(hit.vel.x * 0.25, -130.0),
                    8,
                );
            } else {
                self.physics.swat_bodies_in_rect(
                    Rect::new(hit.pos.x - 8.0, hit.pos.y - 8.0, 16.0, 16.0),
                    Vec2::new(-hit.vel.x * 0.35, -140.0),
                    -1.0,
                );
            }
        }

        // 3. Apply Box2D rigid-body impacts only against non-melee-only HazardProps
        for &(table_id, impact_dmg) in &events.table_impacts {
            self.damage_single_arena_object(table_id, impact_dmg, false);
        }

        events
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
        self.fighters[slot].special_cooldown_frames = self.fighters[slot]
            .special_cooldown_frames
            .saturating_sub(1);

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
            FighterStatus::ChargingThrow { frames, aim } => {
                if self.fighters[slot].held_prop.is_none() {
                    self.fighters[slot].status = FighterStatus::Idle;
                } else {
                    // Rooted while aiming: the movement stick steers the throw instead of walking.
                    if self.fighters[slot].grounded {
                        self.fighters[slot].vel.x *= 0.5;
                    }
                    let aim = self.update_throw_aim(slot, aim, raw);

                    if !raw.grab {
                        self.launch_charged_prop_throw(slot, frames, aim);
                    } else {
                        // The meter bounces off the top instead of auto-throwing: keep cycling
                        // until the button is released (the counter wraps once per up/down trip).
                        self.fighters[slot].status = FighterStatus::ChargingThrow {
                            frames: (frames + 1) % (MAX_THROW_CHARGE_FRAMES * 2),
                            aim,
                        };
                    }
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
                started_action = self.try_prop_grab_or_start_throw(slot, raw);
            }

            if !started_action && self.buffers[slot].consume(BufferedAction::Special) {
                if self.fighters[slot].special_ready() {
                    self.start_special_move(slot, raw);
                    let cd = dept.special_cooldown_frames();
                    self.fighters[slot].special_cooldown_frames = cd;
                    self.fighters[slot].special_cooldown_max = cd;
                    started_action = true;
                } else {
                    let secs = self.fighters[slot].special_cooldown_frames as f32 / FIXED_HZ;
                    let already_shown =
                        self.callouts.iter().any(|c| c.text.starts_with("COOLDOWN"));
                    if !already_shown {
                        let head =
                            Vec2::new(self.fighters[slot].pos.x, self.fighters[slot].pos.y - 102.0);
                        self.spawn_callout(
                            head,
                            &format!("COOLDOWN {secs:.1}s"),
                            [255, 170, 90, 255],
                        );
                    }
                }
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
        let dir = self.fighters[slot].facing.sign();
        match dept {
            Department::HrLegal => {
                // Down + Special (or airborne Special) lands a close-range "Cease & Desist" gavel slam;
                // neutral grounded Special enters "Policy Freeze" counter-parry stance!
                if raw.down || !self.fighters[slot].grounded {
                    self.fighters[slot].vel.x = dir * 185.0;
                    let spec = move_spec_for(dept, MoveKind::Special);
                    self.fighters[slot].status = FighterStatus::Attack {
                        spec,
                        frame: 0,
                        hit_connected: false,
                        spawned_effect: false,
                    };
                } else {
                    self.fighters[slot].status = FighterStatus::ParryStance { frames_left: 26 };
                    let head =
                        Vec2::new(self.fighters[slot].pos.x, self.fighters[slot].pos.y - 96.0);
                    self.spawn_callout(head, "POLICY STANCE", [180, 220, 255, 255]);
                }
            }
            Department::Sales => {
                // Lunge forward during Close-the-Deal command grab!
                self.fighters[slot].vel.x = dir * 420.0;
                let spec = move_spec_for(dept, MoveKind::Special);
                self.fighters[slot].status = FighterStatus::Attack {
                    spec,
                    frame: 0,
                    hit_connected: false,
                    spawned_effect: false,
                };
            }
            Department::Finance => {
                // Short advancing step into Forensic Audit golden ledger smash!
                self.fighters[slot].vel.x = dir * 210.0;
                let spec = move_spec_for(dept, MoveKind::Special);
                self.fighters[slot].status = FighterStatus::Attack {
                    spec,
                    frame: 0,
                    hit_connected: false,
                    spawned_effect: false,
                };
            }
            Department::Engineering => {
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
                // Deploy temporary close-quarters Hotfix Firewall barrier right in front of Engineering!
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
                // Forensic Audit: melee golden ledger smash that shakes loose nearby UI widgets!
                self.screen_shake = self.screen_shake.max(8.0);
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 108.0),
                    "FORENSIC AUDIT!",
                    [245, 215, 95, 255],
                );
                let audit_zone = Rect::new(pos.x - 115.0, pos.y - 115.0, 230.0, 140.0);
                self.dislodge_props_in_rect(audit_zone, pos, 3);
                self.damage_arena_objects_in_rect(audit_zone, 45.0, true);
                self.physics.apply_radial_blast(pos, 155.0, 3.2);
            }
            (Department::Finance, MoveKind::Heavy) => {
                // Q4 Audit Slam: local melee ground tremor (no traveling projectile!)
                self.screen_shake = self.screen_shake.max(8.5);
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 108.0),
                    "Q4 AUDIT SLAM!",
                    [110, 255, 160, 255],
                );
                let slam_zone = Rect::new(pos.x - 160.0, pos.y - 130.0, 320.0, 160.0);
                self.dislodge_props_in_rect(slam_zone.expand(45.0), pos, 3);
                self.damage_arena_objects_in_rect(slam_zone, 40.0, true);
                self.physics.apply_radial_blast(pos, 210.0, 4.0);
            }
            (Department::HrLegal, MoveKind::Special) => {
                // Cease & Desist: close-range crimson gavel slam (no ranged projectile!)
                self.screen_shake = self.screen_shake.max(6.5);
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 104.0),
                    "CEASE & DESIST!",
                    [255, 120, 140, 255],
                );
                let gavel_x = if dir > 0.0 {
                    pos.x + 12.0
                } else {
                    pos.x - 104.0
                };
                let gavel_zone = Rect::new(gavel_x, pos.y - 90.0, 92.0, 96.0);
                self.damage_arena_objects_in_rect(gavel_zone, 42.0, true);
            }
            _ => {}
        }
    }

    fn try_prop_grab_or_start_throw(&mut self, slot: usize, raw: RawInput) -> bool {
        let pos = self.fighters[slot].pos;
        let dept = self.fighters[slot].department;

        // If already holding a UI prop, begin charging a Worms-style variable-force throw!
        if self.fighters[slot].held_prop.is_some() {
            let default_aim = self.fighters[slot].default_throw_aim();
            let aim = self.update_throw_aim(slot, default_aim, raw);
            if !raw.grab {
                // Button was tapped and already released within the input buffer window -> minimum tap throw
                self.launch_charged_prop_throw(slot, 1, aim);
            } else {
                self.fighters[slot].status = FighterStatus::ChargingThrow { frames: 1, aim };
            }
            return true;
        }

        // Otherwise search for an adjacent intact or dislodged grab-eligible UI element (prioritizing chart bars)!
        let reach = self.fighters[slot].body_rect().expand(48.0);
        let fighter_center = reach.center();
        let standing_on = self.fighters[slot].standing_on_object;
        let mut best_idx: Option<(usize, f32)> = None;
        for (idx, obj) in self.objects.iter().enumerate() {
            let is_oversized = (obj.data.rect.w > 260.0 && obj.data.rect.h > 140.0)
                || obj.data.rect.w > self.manifest.viewport_width * 0.30;
            let grabbable = obj.intact
                && !obj.locked_in_parent
                && obj.grabbed_by.is_none()
                && standing_on != Some(obj.data.id)
                && (!is_oversized || obj.data.is_melee_bar())
                && (obj.data.role == ObjectRole::ProjectileAmmo || obj.data.physics.detach_on_grab);
            let live_rect = obj.world_rect();
            if grabbable && live_rect.intersects(reach) {
                let raw_d = (live_rect.center() - fighter_center).length();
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
            let obj_center = self.objects[idx].world_rect().center();
            let raw_rect = self.objects[idx].data.rect;
            let size_factor = prop_size_damage_factor(Vec2::new(raw_rect.w, raw_rect.h));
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
                Vec2::new(raw_rect.w.clamp(20.0, 175.0), raw_rect.h.clamp(16.0, 108.0))
            };

            self.physics.remove_static_object(obj_id);
            self.physics.remove_loose_prop(obj_id);
            self.objects[idx].intact = false;
            self.objects[idx].dislodged = false;
            self.objects[idx].hazard_owner = None;
            self.objects[idx].grabbed_by = Some(slot as u8);
            self.fighters[slot].held_prop = Some(HeldProp {
                object_id: obj_id,
                kind,
                durability: 3,
                max_durability: 3,
                size,
                size_factor,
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
                let tier = if size_factor >= 1.45 {
                    "HEAVY DOM RIPPED!"
                } else if size_factor <= 0.72 {
                    "MINI DOM RIPPED!"
                } else {
                    "RIPPED DOM!"
                };
                self.spawn_callout(Vec2::new(pos.x, pos.y - 102.0), tier, [130, 235, 255, 255]);
            }
            return true;
        }

        false
    }

    /// Point the throw where the stick/d-pad is held (keeping the last aim when neutral) and
    /// turn the fighter to face the aim.
    fn update_throw_aim(&mut self, slot: usize, current: Vec2, raw: RawInput) -> Vec2 {
        let aim = raw.aim_direction().unwrap_or(current);
        let aim = if aim.length_sq() > 1e-6 && aim.x.is_finite() && aim.y.is_finite() {
            aim.normalized_or_zero()
        } else {
            self.fighters[slot].default_throw_aim()
        };
        if aim.x < -0.15 {
            self.fighters[slot].facing = Facing::Left;
        } else if aim.x > 0.15 {
            self.fighters[slot].facing = Facing::Right;
        }
        aim
    }

    fn launch_charged_prop_throw(&mut self, slot: usize, charge_frames: u16, aim: Vec2) {
        let dir = self.fighters[slot].facing.sign();
        let pos = self.fighters[slot].pos;
        let dept = self.fighters[slot].department;
        let power = throw_power_for_frames(charge_frames);
        let perfect = is_perfect_throw_power(power);

        let Some(held) = self.fighters[slot].held_prop.take() else {
            self.fighters[slot].status = FighterStatus::Idle;
            return;
        };

        let proj_uid = self.alloc_physics_uid();
        let prop_info = self
            .objects
            .iter_mut()
            .find(|o| o.data.id == held.object_id)
            .map(|obj| {
                obj.grabbed_by = None;
                let base_throw = obj.data.interactions.throw_damage.max(16.0);
                (
                    base_throw * 2.35 * held.size_factor * held.affinity_bonus,
                    obj.data.interactions.throw_knockback,
                    obj.data.sprite_path.clone(),
                    obj.data.interactions.throw_spin,
                    (obj.data.physics.mass * held.size_factor).clamp(0.45, 3.6),
                )
            });

        // Worms-style force scaling: the charge sets the launch speed. Damage and knockback are
        // settled on impact from the speed the prop actually hits with (see `thrown_prop_impact`),
        // so `damage`/`knockback` here are the values at THROW_REFERENCE_SPEED. A throw released in
        // the perfect zone at the top of the meter flies faster and gets a flat damage bonus.
        let speed_mult = if perfect { PERFECT_THROW_SPEED_MULT } else { 1.0 };
        let mass_mult = |m: f32| (m / 1.5).powf(0.3).clamp(0.8, 1.3);

        if let Some((base_dmg, base_kb, sprite_path, throw_spin, scaled_mass)) = prop_info {
            let visual_size = held.size;
            let perfect_mult = if perfect { PERFECT_THROW_DAMAGE_MULT } else { 1.0 };
            let dmg = base_dmg * mass_mult(scaled_mass) * perfect_mult;
            let kb = base_kb * (0.80 + 0.25 * held.size_factor) * mass_mult(scaled_mass);

            if held.kind == HeldPropKind::MeleeBar {
                let long_side = visual_size.x.max(visual_size.y).clamp(36.0, 145.0);
                let short_side = visual_size.x.min(visual_size.y).clamp(16.0, 48.0);
                let spawn_pos = Vec2::new(pos.x + aim.x * 44.0, pos.y - 66.0 + aim.y * 44.0);
                let speed = (350.0 + 730.0 * power) * speed_mult;
                let vel = aim * speed;
                let rotation = spear_rotation(visual_size, vel, dir);
                let size = Vec2::new(long_side, short_side);
                let gravity_scale = 0.28;
                let heavy_knockdown = perfect || power >= 0.45 || held.size_factor >= 1.35;

                self.physics.spawn_thrown_prop(
                    proj_uid,
                    spawn_pos,
                    vel,
                    visual_size,
                    rotation,
                    0.0,
                    gravity_scale,
                    scaled_mass,
                    true,
                );
                self.projectiles.push(Projectile {
                    uid: proj_uid,
                    owner_slot: slot as u8,
                    pos: spawn_pos,
                    vel,
                    size,
                    damage: dmg * 1.15,
                    knockback: kb * 1.12,
                    rotation,
                    spin_speed: 0.0,
                    ttl_frames: 175,
                    gravity_scale,
                    bounces: 0,
                    bounce_cooldown: 0,
                    visual: ProjectileVisual::UiProp {
                        object_id: held.object_id,
                        sprite_path,
                        visual_size,
                        is_spear: true,
                        heavy_knockdown,
                    },
                });
            } else {
                let spin = if throw_spin {
                    dir * (5.5 + 8.5 * power)
                } else {
                    0.0
                };
                let spawn_pos = Vec2::new(pos.x + aim.x * 42.0, pos.y - 62.0 + aim.y * 42.0);
                let speed = (275.0 + 715.0 * power) * speed_mult;
                let vel = aim * speed;
                let gravity_scale = 0.42;
                let heavy_knockdown =
                    perfect || power >= 0.90 || (held.size_factor >= 1.35 && power >= 0.55);

                self.physics.spawn_thrown_prop(
                    proj_uid,
                    spawn_pos,
                    vel,
                    visual_size,
                    0.0,
                    spin,
                    gravity_scale,
                    scaled_mass,
                    false,
                );
                self.projectiles.push(Projectile {
                    uid: proj_uid,
                    owner_slot: slot as u8,
                    pos: spawn_pos,
                    vel,
                    size: visual_size,
                    damage: dmg,
                    knockback: kb,
                    rotation: 0.0,
                    spin_speed: spin,
                    ttl_frames: 175,
                    gravity_scale,
                    bounces: 0,
                    bounce_cooldown: 0,
                    visual: ProjectileVisual::UiProp {
                        object_id: held.object_id,
                        sprite_path,
                        visual_size,
                        is_spear: false,
                        heavy_knockdown,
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
        let pct = (power * 100.0).round() as u32;
        let (label, col) = if perfect {
            if held.kind == HeldPropKind::MeleeBar {
                ("PERFECT SPEAR!!".to_string(), [255, 90, 220, 255])
            } else {
                ("PERFECT YEET!!".to_string(), [255, 90, 220, 255])
            }
        } else if power >= 0.92 {
            if held.kind == HeldPropKind::MeleeBar {
                (format!("BIG SPEAR {pct}%"), [255, 145, 70, 255])
            } else {
                (format!("BIG YEET {pct}%"), [255, 145, 70, 255])
            }
        } else if held.kind == HeldPropKind::MeleeBar {
            (format!("SPEAR {pct}%"), [120, 255, 190, 255])
        } else {
            (format!("YEET {pct}%"), [255, 210, 90, 255])
        };
        self.spawn_callout(Vec2::new(pos.x, pos.y - 102.0), &label, col);
        if perfect {
            self.screen_shake = self.screen_shake.max(5.0);
            self.spawn_sparks(Vec2::new(pos.x, pos.y - 80.0), ParticleKind::HitSpark, 10);
        }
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
                        && !o.dislodged
                        && !o.locked_in_parent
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
                if !obj.intact || obj.dislodged || obj.locked_in_parent || !obj.data.physics.solid {
                    continue;
                }
                let r = obj.data.rect;
                let within_x = (fx + half_w * 0.65) > r.left() && (fx - half_w * 0.65) < r.right();
                if within_x
                    && prev_y <= r.top() + 10.0
                    && new_y >= r.top()
                    && landed_on
                        .map(|(_, top_y, _)| r.top() < top_y)
                        .unwrap_or(true)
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
                let bar_size_mult = prop.size_factor.clamp(0.70, 1.75);
                let mult = prop.affinity_bonus * bar_size_mult;
                spec.damage *= mult;
                spec.chip_damage *= mult;
                spec.box_w *= prop.size_factor.clamp(0.85, 1.25);
                spec.knockback.x *= prop.size_factor.clamp(0.85, 1.30);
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
            if let Some(obj) = self
                .objects
                .iter_mut()
                .find(|o| o.data.id == prop.object_id)
            {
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

        // Allow melee attacks & bat swings to swat loose Box2D props, kick debris, and damage HazardProps!
        for (slot, maybe_hb) in [(0usize, hb0), (1usize, hb1)] {
            let Some(hb) = maybe_hb else {
                continue;
            };
            if let FighterStatus::Attack { spec, frame, .. } = self.fighters[slot].status {
                let is_bat = matches!(spec.kind, MoveKind::BatLight | MoveKind::BatHeavy);
                if frame == spec.startup_frames + 1 {
                    let dir = self.fighters[slot].facing.sign();
                    let launch_speed_x =
                        hb.knockback.x.abs().max(295.0) * if is_bat { 1.75 } else { 1.55 };
                    let launch = Vec2::new(dir * launch_speed_x, hb.knockback.y.min(-185.0));
                    let swat_rect = if self.fighters[slot].grounded {
                        let bottom = (self.fighters[slot].pos.y + 8.0).max(hb.rect.bottom());
                        Rect::new(hb.rect.x, hb.rect.y, hb.rect.w, bottom - hb.rect.y)
                    } else {
                        hb.rect
                    };
                    let swatted = self.physics.swat_bodies_in_rect(swat_rect, launch, dir);
                    if !swatted.is_empty() {
                        for oid in &swatted {
                            if let Some(obj) = self.objects.iter_mut().find(|o| o.data.id == *oid) {
                                obj.hazard_owner = Some(slot as u8);
                                obj.dynamic_vel = launch;
                            }
                        }
                        self.spawn_sparks(hb.rect.center(), ParticleKind::HitSpark, 6);
                        self.spawn_callout(
                            Vec2::new(hb.rect.center().x, hb.rect.top() - 12.0),
                            "PROP LAUNCH!",
                            [135, 250, 210, 255],
                        );
                    }

                    // All melee strikes (Light, Heavy, Bat swings, and Engineering melee Special)
                    // damage destructible containers, including tables the fighter is standing on.
                    let dept = self.fighters[slot].department;
                    let side_effect_handled_special = spec.kind == MoveKind::Special
                        && matches!(dept, Department::Finance | Department::HrLegal);
                    let is_melee_strike = spec.kind != MoveKind::PropGrabThrow
                        && !spec.unblockable_grab
                        && !side_effect_handled_special;

                    if is_melee_strike {
                        let (mult, enforce_heavy_floor) = match spec.kind {
                            MoveKind::BatHeavy => (0.95, true),
                            MoveKind::Heavy | MoveKind::Special => (0.70, true),
                            MoveKind::BatLight => (0.70, false),
                            MoveKind::Light | MoveKind::PropGrabThrow => (0.60, false),
                        };
                        if spec.kind == MoveKind::BatHeavy || hb.is_heavy {
                            self.dislodge_props_in_rect(hb.rect.expand(14.0), hb.rect.center(), 2);
                        }
                        if self.damage_arena_objects_in_rect(
                            swat_rect,
                            hb.damage * mult,
                            enforce_heavy_floor,
                        ) > 0
                            && is_bat
                        {
                            bat_used[slot] = true;
                            self.consume_held_bat_durability(slot, hb.rect.center());
                        }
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
                .filter(|o| o.intact && !o.locked_in_parent && o.data.rect.intersects(slam_zone))
                .map(|o| o.data.rect)
                .next()
            {
                total_damage += 28.0;
                self.fighters[defender].pos.x = widget_rect
                    .center()
                    .x
                    .clamp(60.0, self.manifest.viewport_width - 60.0);
                self.damage_arena_objects_in_rect(widget_rect.expand(12.0), 55.0, true);
                self.dislodge_props_in_rect(widget_rect.expand(55.0), contact_pt, 3);
                self.physics.apply_radial_blast(contact_pt, 185.0, 4.2);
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
        self.screen_shake = self.screen_shake.max(if hb.is_heavy { 7.5 } else { 3.2 });
        self.spawn_sparks(
            contact_pt,
            ParticleKind::HitSpark,
            if hb.is_heavy { 14 } else { 8 },
        );
        if hb.is_heavy || hb.knockdown {
            self.physics.apply_radial_blast(contact_pt, 115.0, 1.9);
        }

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

    fn step_projectiles(&mut self, phys_events: &PhysicsStepEvents) {
        let old_projectiles = std::mem::take(&mut self.projectiles);
        let mut remaining = Vec::with_capacity(old_projectiles.len());
        let arena_w = self.manifest.viewport_width;
        let floor_y = self.effective_floor_y();

        for mut proj in old_projectiles {
            proj.ttl_frames = proj.ttl_frames.saturating_sub(1);
            if proj.ttl_frames == 0 {
                if matches!(proj.visual, ProjectileVisual::UiProp { .. }) {
                    self.physics.remove_thrown_prop(proj.uid);
                }
                continue;
            }

            if proj.bounce_cooldown > 0 {
                proj.bounce_cooldown -= 1;
            }

            let ProjectileVisual::UiProp {
                object_id,
                visual_size,
                is_spear,
                heavy_knockdown,
                ..
            } = proj.visual;

            if let Some(pose) = self.physics.thrown_prop_pose(proj.uid) {
                proj.pos = pose.pos_px;
                proj.vel = pose.vel_px;
                if is_spear && proj.bounces == 0 {
                    let dir = if proj.vel.x >= 0.0 { 1.0 } else { -1.0 };
                    proj.rotation = spear_rotation(visual_size, proj.vel, dir);
                } else {
                    proj.rotation = pose.rotation;
                }
            }

            // Resolve Box2D rigid-body collisions (ricochets off walls/tables, shatters on floor/firewall!)
            let mut should_shatter = false;
            for imp in phys_events
                .thrown_impacts
                .iter()
                .filter(|i| i.proj_uid == proj.uid)
            {
                match imp.target {
                    ThrownImpactTarget::Floor => {
                        should_shatter = true;
                    }
                    ThrownImpactTarget::Firewall(fw_owner) if fw_owner != proj.owner_slot => {
                        for fw in &mut self.firewalls {
                            if fw.owner_slot == fw_owner {
                                fw.hp -= proj.damage * 0.6;
                            }
                        }
                        self.spawn_sparks(proj.pos, ParticleKind::BlockSpark, 8);
                        should_shatter = true;
                    }
                    ThrownImpactTarget::HazardTable(table_id) => {
                        let is_melee_only = self
                            .objects
                            .iter()
                            .find(|o| o.data.id == table_id)
                            .map(|o| o.data.physics.melee_only)
                            .unwrap_or(true);
                        if !is_melee_only && proj.bounce_cooldown == 0 {
                            self.damage_single_arena_object(table_id, proj.damage * 0.65, false);
                            self.spawn_sparks(proj.pos, ParticleKind::HitSpark, 7);
                            if proj.bounces == 0 {
                                proj.bounces = 1;
                                proj.bounce_cooldown = 8;
                                proj.damage *= 0.72;
                            } else {
                                should_shatter = true;
                            }
                        }
                    }
                    ThrownImpactTarget::Wall => {
                        if proj.bounce_cooldown == 0 {
                            self.spawn_sparks(proj.pos, ParticleKind::BlockSpark, 5);
                            if proj.bounces == 0 {
                                proj.bounces = 1;
                                proj.bounce_cooldown = 8;
                                proj.damage *= 0.78;
                            } else {
                                should_shatter = true;
                            }
                        }
                    }
                    ThrownImpactTarget::LooseProp(_) | ThrownImpactTarget::ThrownProp(_)
                        if imp.approach_speed_px > 210.0 && proj.bounce_cooldown == 0 =>
                    {
                        self.spawn_sparks(proj.pos, ParticleKind::HitSpark, 6);
                        proj.bounces = proj.bounces.saturating_add(1);
                        proj.bounce_cooldown = 6;
                    }
                    _ => {}
                }
            }

            if should_shatter
                || proj.pos.y >= floor_y - 2.0
                || proj.pos.x < -90.0
                || proj.pos.x > arena_w + 90.0
            {
                self.physics.remove_thrown_prop(proj.uid);
                self.spawn_uv_shatter(
                    object_id,
                    Vec2::new(
                        proj.pos.x.clamp(20.0, arena_w - 20.0),
                        proj.pos.y.min(floor_y - visual_size.y.min(36.0) * 0.4),
                    ),
                    visual_size,
                    proj.rotation,
                    Vec2::new(proj.vel.x * 0.30, -115.0),
                    8,
                );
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
                self.physics.remove_thrown_prop(proj.uid);
                self.spawn_uv_shatter(
                    object_id,
                    proj.pos,
                    visual_size,
                    proj.rotation,
                    Vec2::new(-proj.vel.x * 0.25, -120.0),
                    8,
                );
                continue;
            }

            // Check collision with enemy fighter!
            let enemy_slot = if proj.owner_slot == 0 { 1usize } else { 0usize };
            let attacker_slot = proj.owner_slot as usize;
            if let Some(hurt) = self.fighters[enemy_slot].hurtbox() {
                if pr.intersects(hurt.rect) {
                    let impact = thrown_prop_impact(
                        &proj,
                        visual_size,
                        is_spear,
                        heavy_knockdown,
                        hurt.rect,
                        self.fighters[enemy_slot].facing,
                    );
                    let dir = if proj.vel.x >= 0.0 { 1.0 } else { -1.0 };
                    let is_big_impact = impact.damage >= 52.0 || impact.knockdown;
                    let hb = Hitbox {
                        rect: pr,
                        damage: impact.damage,
                        chip_damage: (impact.damage * 0.16).max(3.0),
                        hitstun_frames: if is_big_impact { 21 } else { 15 }
                            + if impact.zone == HitZone::Head { 6 } else { 0 },
                        blockstun_frames: if is_big_impact { 13 } else { 10 },
                        hitstop_frames: if is_big_impact { 8 } else { 5 },
                        knockback: Vec2::new(dir * impact.knockback, impact.lift),
                        is_heavy: is_big_impact,
                        unblockable_grab: false,
                        knockdown: impact.knockdown,
                    };
                    self.apply_hit_to_fighter(attacker_slot, enemy_slot, hb);
                    let landed = matches!(
                        self.fighters[enemy_slot].status,
                        FighterStatus::Hitstun { .. }
                            | FighterStatus::Knockdown { .. }
                            | FighterStatus::Ko
                    );
                    if landed {
                        self.spawn_impact_callout(proj.pos, &impact);
                    }
                    self.physics.remove_thrown_prop(proj.uid);
                    self.spawn_uv_shatter(
                        object_id,
                        proj.pos,
                        visual_size,
                        proj.rotation,
                        Vec2::new(proj.vel.x * 0.22, -135.0),
                        9,
                    );
                    continue;
                }
            }

            remaining.push(proj);
        }

        self.projectiles = remaining;
    }

    /// Dislodges up to `max_count` nearby detachable DOM elements from their page slots into
    /// live Box2D dynamic rigid bodies that tumble, stack, and can still be grabbed or swatted!
    pub fn dislodge_props_in_rect(
        &mut self,
        zone: Rect,
        blast_origin: Vec2,
        max_count: usize,
    ) -> usize {
        let standing_0 = self.fighters[0].standing_on_object;
        let standing_1 = self.fighters[1].standing_on_object;
        let vw = self.manifest.viewport_width;

        let mut candidates: Vec<(usize, f32)> = self
            .objects
            .iter()
            .enumerate()
            .filter_map(|(idx, obj)| {
                let is_oversized = (obj.data.rect.w > 260.0 && obj.data.rect.h > 140.0)
                    || obj.data.rect.w > vw * 0.30;
                let eligible = obj.intact
                    && !obj.dislodged
                    && !obj.locked_in_parent
                    && obj.grabbed_by.is_none()
                    && standing_0 != Some(obj.data.id)
                    && standing_1 != Some(obj.data.id)
                    && (!is_oversized || obj.data.is_melee_bar())
                    && (obj.data.role == ObjectRole::ProjectileAmmo
                        || obj.data.physics.detach_on_grab);
                if eligible && obj.data.rect.intersects(zone) {
                    let dist = (obj.data.rect.center() - blast_origin).length();
                    Some((idx, dist))
                } else {
                    None
                }
            })
            .collect();

        candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
        candidates.truncate(max_count);

        let mut count = 0;
        for (idx, _) in candidates {
            let oid = self.objects[idx].data.id;
            let raw = self.objects[idx].data.rect;
            let center = raw.center();
            let size = Vec2::new(raw.w.clamp(14.0, 160.0), raw.h.clamp(12.0, 145.0));
            let mass = (self.objects[idx].data.physics.mass
                * prop_size_damage_factor(Vec2::new(raw.w, raw.h)))
            .clamp(0.45, 3.6);

            let away_x = if (center.x - blast_origin.x).abs() < 6.0 {
                self.rng.next_signed()
            } else {
                (center.x - blast_origin.x).signum()
            };
            let vel = Vec2::new(
                away_x * (120.0 + self.rng.next_f32() * 145.0),
                -155.0 - self.rng.next_f32() * 115.0,
            );
            let spin = self.rng.next_signed() * 7.5;

            self.objects[idx].dislodged = true;
            self.objects[idx].dynamic_pos = center;
            self.objects[idx].dynamic_vel = vel;
            self.objects[idx].dynamic_size = size;
            self.objects[idx].rotation = 0.0;
            self.objects[idx].angular_vel = spin;
            self.objects[idx].offset = Vec2::ZERO;
            self.objects[idx].shake_frames = 0;

            self.physics
                .spawn_loose_prop(oid, center, size, mass, vel, spin);
            self.spawn_dust(center, 4);
            count += 1;
        }
        count
    }

    fn damage_single_arena_object(&mut self, object_id: u32, damage: f32, is_melee: bool) {
        let mut broken: Option<(u32, Rect, usize, bool)> = None;
        if let Some(obj) = self
            .objects
            .iter_mut()
            .find(|o| o.data.id == object_id && o.intact && !o.locked_in_parent)
        {
            if !is_melee && obj.data.physics.melee_only {
                return;
            }
            obj.shake_frames = 10;
            if obj.data.role == ObjectRole::HazardProp
                || (obj.data.physics.destructible && obj.data.role != ObjectRole::ProjectileAmmo)
            {
                obj.hp -= damage;
                if obj.hp <= 0.0 {
                    obj.hp = 0.0;
                    obj.intact = false;
                    obj.dislodged = false;
                    broken = Some((
                        obj.data.id,
                        obj.world_rect(),
                        obj.data.interactions.smash_fragments.max(10) as usize,
                        obj.data.physics.drop_contents_on_break,
                    ));
                }
            }
        }
        if let Some((oid, rect, count, drop_contents)) = broken {
            self.handle_broken_arena_object(oid, rect, count, drop_contents);
        }
    }

    fn damage_arena_objects_in_rect(
        &mut self,
        zone: Rect,
        damage: f32,
        enforce_heavy_floor: bool,
    ) -> usize {
        let mut damaged_destructibles = 0usize;
        let mut broken_props: Vec<(u32, Rect, usize, bool)> = Vec::new();
        let mut max_shake = 0.0f32;

        for obj in &mut self.objects {
            if !obj.intact || obj.locked_in_parent || !obj.world_rect().intersects(zone) {
                continue;
            }
            obj.shake_frames = 10;
            max_shake = max_shake.max(obj.data.interactions.heavy_hit_shake);

            if obj.data.role == ObjectRole::HazardProp
                || (obj.data.physics.destructible && obj.data.role != ObjectRole::ProjectileAmmo)
            {
                damaged_destructibles += 1;
                let actual_dmg = if enforce_heavy_floor {
                    damage.max(obj.data.interactions.heavy_hit_hp_damage)
                } else {
                    damage
                };
                obj.hp -= actual_dmg;
                if obj.hp <= 0.0 {
                    obj.hp = 0.0;
                    obj.intact = false;
                    obj.dislodged = false;
                    broken_props.push((
                        obj.data.id,
                        obj.data.rect,
                        obj.data.interactions.smash_fragments.max(10) as usize,
                        obj.data.physics.drop_contents_on_break,
                    ));
                }
            }
        }

        if max_shake > 0.0 {
            self.screen_shake = self.screen_shake.max(max_shake);
        }
        for (obj_id, rect, count, drop_contents) in broken_props {
            self.handle_broken_arena_object(obj_id, rect, count, drop_contents);
        }

        damaged_destructibles
    }

    fn handle_broken_arena_object(
        &mut self,
        obj_id: u32,
        rect: Rect,
        smash_fragments: usize,
        drop_contents: bool,
    ) {
        let center = rect.center();
        self.physics.remove_static_object(obj_id);
        self.physics.remove_loose_prop(obj_id);
        // Jostle pre-existing nearby floor debris before spawning this container's own contents
        // so the newly dropped items cascade down into a pile beneath the broken container.
        self.physics.apply_radial_blast(center, 145.0, 2.2);

        let dropped = if drop_contents {
            self.release_contained_objects(obj_id, rect)
        } else {
            self.unlock_contained_objects(obj_id);
            0
        };

        if dropped > 0 {
            self.spawn_prop_shards(center, 8);
            self.spawn_dust(center, 8);
            self.spawn_callout(center, "TABLE SMASHED!", [255, 175, 85, 255]);
        } else {
            self.spawn_uv_shatter(
                obj_id,
                center,
                Vec2::new(rect.w, rect.h),
                0.0,
                Vec2::new(0.0, -95.0),
                smash_fragments,
            );
            self.spawn_callout(center, "TABLE DROPPED!", [255, 160, 80, 255]);
        }
    }

    fn unlock_contained_objects(&mut self, parent_id: u32) {
        for obj in &mut self.objects {
            if obj.data.parent_id == Some(parent_id) {
                obj.locked_in_parent = false;
            }
        }
    }

    /// Drops all intact objects contained inside `parent_id` into persistent Box2D rigid bodies
    /// so they rain down, pile up on the floor, and can be grabbed or swatted by players.
    fn release_contained_objects(&mut self, parent_id: u32, parent_rect: Rect) -> usize {
        let child_indices: Vec<usize> = self
            .objects
            .iter()
            .enumerate()
            .filter_map(|(idx, obj)| {
                if obj.data.parent_id == Some(parent_id) && obj.intact && !obj.dislodged {
                    Some(idx)
                } else {
                    None
                }
            })
            .collect();

        let half_w = (parent_rect.w * 0.5).max(1.0);
        let parent_cx = parent_rect.center().x;
        let mut dropped = 0usize;

        for idx in child_indices {
            let oid = self.objects[idx].data.id;
            let raw = self.objects[idx].data.rect;
            let center = raw.center();
            let size = Vec2::new(raw.w.clamp(14.0, 175.0), raw.h.clamp(11.0, 120.0));
            let mass = (self.objects[idx].data.physics.mass
                * prop_size_damage_factor(Vec2::new(raw.w, raw.h)))
            .clamp(0.45, 3.2);

            let rel_x = ((center.x - parent_cx) / half_w).clamp(-1.0, 1.0);
            let vel = Vec2::new(
                rel_x * 55.0 + self.rng.next_signed() * 48.0,
                -45.0 - self.rng.next_f32() * 75.0,
            );
            let spin = self.rng.next_signed() * 4.2;

            self.objects[idx].locked_in_parent = false;
            self.objects[idx].dislodged = true;
            self.objects[idx].dynamic_pos = center;
            self.objects[idx].dynamic_vel = vel;
            self.objects[idx].dynamic_size = size;
            self.objects[idx].rotation = 0.0;
            self.objects[idx].angular_vel = spin;
            self.objects[idx].offset = Vec2::ZERO;
            self.objects[idx].shake_frames = 0;
            self.objects[idx].data.role = ObjectRole::ProjectileAmmo;
            self.objects[idx].data.physics.solid = false;
            self.objects[idx].data.physics.detach_on_grab = true;

            self.physics
                .spawn_loose_prop(oid, center, size, mass, vel, spin);
            dropped += 1;
        }

        dropped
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
                let ttl = 175 + (self.rng.next_u32() % 45) as u16;
                let uid = self.alloc_physics_uid();
                let frag_pos = origin_center + world_offset;
                let frag_size = Vec2::new(piece_w, piece_h);

                self.physics.spawn_fragment(
                    uid,
                    frag_pos,
                    vel,
                    frag_size,
                    base_rotation,
                    angular_vel,
                );
                self.fragments.push(DomFragment {
                    uid,
                    object_id,
                    uv_rect: Rect::new(u0, v0, du, dv),
                    pos: frag_pos,
                    vel,
                    size: frag_size,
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
            for evicted in self.fragments.drain(0..excess) {
                self.physics.remove_fragment(evicted.uid);
            }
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

    /// Floating damage readout for a thrown-prop hit, naming what made it special.
    fn spawn_impact_callout(&mut self, pos: Vec2, impact: &ThrownImpact) {
        let mut tags: Vec<&str> = Vec::new();
        match impact.zone {
            HitZone::Head => tags.push("HEADSHOT!"),
            HitZone::Legs if impact.knockdown => tags.push("TRIPPED!"),
            _ => {}
        }
        if impact.pierce {
            tags.push("PIERCE");
        }
        if impact.from_behind {
            tags.push("BACKSTAB");
        }
        let dmg = impact.damage.round() as i32;
        let text = if tags.is_empty() {
            format!("-{dmg}")
        } else {
            format!("{} -{dmg}", tags.join(" "))
        };
        let col = if impact.zone == HitZone::Head || impact.damage >= 90.0 {
            [255, 80, 80, 255]
        } else {
            [255, 225, 120, 255]
        };
        self.spawn_callout(Vec2::new(pos.x, pos.y - 30.0), &text, col);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitZone {
    Head,
    Body,
    Legs,
}

#[derive(Debug, Clone, Copy)]
struct ThrownImpact {
    damage: f32,
    knockback: f32,
    lift: f32,
    knockdown: bool,
    zone: HitZone,
    pierce: bool,
    from_behind: bool,
}

/// Settles a thrown prop's hit on a fighter from how it actually connects:
/// - speed: the prop's speed at contact (a fast flat throw or a long fall hits harder than a
///   lob at the top of its arc), relative to `THROW_REFERENCE_SPEED`;
/// - shape: a chart bar flying point-first pierces; thin cards cut (more damage, less push),
///   chunky square ones are blunt (less damage, more push); a tumbling spear is clumsy;
/// - where it lands: head (top quarter of the hurtbox) hits much harder, legs softer but can
///   trip, and anything hitting the defender's back gets a bonus.
fn thrown_prop_impact(
    proj: &Projectile,
    visual_size: Vec2,
    is_spear: bool,
    heavy_knockdown: bool,
    hurt: Rect,
    defender_facing: Facing,
) -> ThrownImpact {
    let speed = proj.vel.length();
    let speed = if speed.is_finite() { speed } else { 0.0 };
    let ratio = speed / THROW_REFERENCE_SPEED;
    let speed_dmg = ratio.powf(0.8).clamp(0.35, 1.8);
    let speed_kb = ratio.powf(0.6).clamp(0.5, 1.5);

    let long_side = visual_size.x.abs().max(visual_size.y.abs()).max(1.0);
    let short_side = visual_size.x.abs().min(visual_size.y.abs()).max(1.0);
    let aspect = long_side / short_side;
    let pierce = is_spear && proj.bounces == 0;
    let (shape_dmg, shape_kb) = if pierce {
        (1.25, 0.9)
    } else if is_spear {
        (0.8, 1.0)
    } else {
        // 1.0..1.5 aspect: blunt brick; 2.5+: thin cutting card.
        let t = ((aspect - 1.5) / 1.0).clamp(0.0, 1.0);
        (0.92 + 0.20 * t, 1.2 - 0.3 * t)
    };

    let contact_y = proj.pos.y.clamp(hurt.top(), hurt.bottom());
    let rel = (contact_y - hurt.top()) / hurt.h.max(1.0);
    let zone = if rel < 0.24 {
        HitZone::Head
    } else if rel > 0.70 {
        HitZone::Legs
    } else {
        HitZone::Body
    };
    let zone_dmg = match zone {
        HitZone::Head => 1.4,
        HitZone::Body => 1.0,
        HitZone::Legs => 0.8,
    };

    let travel = if proj.vel.x >= 0.0 { 1.0 } else { -1.0 };
    let from_behind = proj.vel.x.abs() > 60.0 && travel == defender_facing.sign();
    let back_dmg = if from_behind { 1.15 } else { 1.0 };

    let damage = (proj.damage * speed_dmg * shape_dmg * zone_dmg * back_dmg).clamp(6.0, 220.0);
    let knockback = proj.knockback * speed_kb * shape_kb;
    let tripped = zone == HitZone::Legs && ratio >= 1.0;
    let knockdown = heavy_knockdown || tripped || (zone == HitZone::Head && ratio >= 1.15);
    let lift = match zone {
        HitZone::Legs if tripped => -230.0,
        HitZone::Legs => -70.0,
        _ if knockdown => -175.0,
        _ => -110.0,
    };

    ThrownImpact {
        damage: if damage.is_finite() { damage } else { 6.0 },
        knockback: if knockback.is_finite() { knockback } else { 0.0 },
        lift,
        knockdown,
        zone,
        pierce,
        from_behind,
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

#[cfg(test)]
mod thrown_impact_tests {
    use super::*;

    fn card(vel: Vec2, pos_y: f32) -> Projectile {
        Projectile {
            uid: 1,
            owner_slot: 0,
            pos: Vec2::new(500.0, pos_y),
            vel,
            size: Vec2::new(60.0, 40.0),
            damage: 50.0,
            knockback: 300.0,
            rotation: 0.0,
            spin_speed: 0.0,
            ttl_frames: 100,
            gravity_scale: 0.4,
            bounces: 0,
            bounce_cooldown: 0,
            visual: ProjectileVisual::UiProp {
                object_id: 1,
                sprite_path: None,
                visual_size: Vec2::new(60.0, 40.0),
                is_spear: false,
                heavy_knockdown: false,
            },
        }
    }

    // Hurtbox 100px tall: head is y in [400, 424), legs below 470.
    const HURT: Rect = Rect::new(480.0, 400.0, 40.0, 100.0);
    const SQUARE: Vec2 = Vec2::new(60.0, 55.0);

    fn hit(p: &Projectile, size: Vec2, spear: bool, facing: Facing) -> ThrownImpact {
        thrown_prop_impact(p, size, spear, false, HURT, facing)
    }

    #[test]
    fn faster_impacts_hit_harder() {
        let slow = hit(&card(Vec2::new(300.0, 0.0), 450.0), SQUARE, false, Facing::Left);
        let fast = hit(&card(Vec2::new(950.0, 0.0), 450.0), SQUARE, false, Facing::Left);
        assert!(fast.damage > slow.damage * 2.0, "{} vs {}", fast.damage, slow.damage);
        assert!(fast.knockback > slow.knockback);
        // A lob that is falling fast counts its vertical speed too.
        let falling = hit(&card(Vec2::new(150.0, 800.0), 450.0), SQUARE, false, Facing::Left);
        assert!(falling.damage > slow.damage * 1.5);
    }

    #[test]
    fn hit_location_matters() {
        let v = Vec2::new(700.0, 0.0);
        let head = hit(&card(v, 405.0), SQUARE, false, Facing::Left);
        let body = hit(&card(v, 450.0), SQUARE, false, Facing::Left);
        let legs = hit(&card(v, 490.0), SQUARE, false, Facing::Left);
        assert_eq!(head.zone, HitZone::Head);
        assert_eq!(body.zone, HitZone::Body);
        assert_eq!(legs.zone, HitZone::Legs);
        assert!(head.damage > body.damage * 1.3 && body.damage > legs.damage);
        assert!(legs.knockdown, "a full-speed shot to the legs trips");
        // Moving right into a fighter facing right = hitting their back.
        let back = hit(&card(v, 450.0), SQUARE, false, Facing::Right);
        assert!(back.from_behind && back.damage > body.damage);
    }

    #[test]
    fn shape_changes_damage_and_push() {
        let v = Vec2::new(700.0, 0.0);
        let brick = hit(&card(v, 450.0), SQUARE, false, Facing::Left);
        let blade = hit(&card(v, 450.0), Vec2::new(150.0, 30.0), false, Facing::Left);
        assert!(blade.damage > brick.damage, "thin cards cut deeper");
        assert!(brick.knockback > blade.knockback, "blunt props push further");

        let mut spear = card(v, 450.0);
        let bar = Vec2::new(20.0, 110.0);
        let point_first = hit(&spear, bar, true, Facing::Left);
        spear.bounces = 1;
        let tumbling = hit(&spear, bar, true, Facing::Left);
        assert!(point_first.pierce && !tumbling.pierce);
        assert!(point_first.damage > tumbling.damage * 1.4);
    }

    #[test]
    fn impact_is_finite_for_bad_velocity() {
        let p = card(Vec2::new(f32::NAN, f32::INFINITY), 450.0);
        let i = hit(&p, SQUARE, false, Facing::Left);
        assert!(i.damage.is_finite() && i.knockback.is_finite());
    }
}
