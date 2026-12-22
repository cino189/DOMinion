use crate::ai::AiController;
use crate::config::{ObjectEffect, ObjectEffectKind, ObjectRole};
use crate::fighter::{
    AD_POPUP_FRAMES, CARRY_MIN_FRAMES, COMPLIANCE_TRAINING_FRAMES, Department, Facing,
    FighterState, FighterStatus, HeldProp, HeldPropKind, MAX_CARRY_FRAMES, MAX_THROW_CHARGE_FRAMES,
    MoveKind, MoveSpec, SALES_CONFUSION_FRAMES, is_perfect_throw_power, move_spec_for,
    prop_size_damage_factor, throw_power_for_frames,
};

/// Impact speed (px/s) at which a thrown prop deals its nominal damage/knockback.
const THROW_REFERENCE_SPEED: f32 = 700.0;
/// Launch speed multiplier for a throw released in the perfect zone of the meter.
const PERFECT_THROW_SPEED_MULT: f32 = 1.18;
/// Flat damage multiplier for a throw released in the perfect zone of the meter.
const PERFECT_THROW_DAMAGE_MULT: f32 = 1.3;
/// Engineering's "Parallel Deploy" pulls in props whose centers are within this radius.
const DEPLOY_RADIUS: f32 = 270.0;
const DEPLOY_MAX_PROPS: usize = 6;
/// Each deployed prop deals this fraction of a normal max-power throw (several can connect).
const DEPLOY_DAMAGE_MULT: f32 = 0.65;
/// Finance's "Hostile Takeover" shrinks a lifted container to fit within this size.
const CONTAINER_MAX_HELD_SIZE: Vec2 = Vec2::new(200.0, 140.0);
/// Marketing's "Limited Time Offer" puts up this many pop-up ads.
const AD_POPUP_COUNT: usize = 3;
/// Most props an explosion knocks loose from the page.
const EXPLOSION_MAX_DISLODGED: usize = 6;
/// Light hits a pop-up takes before it shatters (a heavy hit counts double; its [X] closes it).
const AD_POPUP_HP: u8 = 2;
/// Side of the square [X] close button in a pop-up's top-right corner.
const AD_POPUP_CLOSE_SIZE: f32 = 26.0;
/// Pieces a shattered pop-up breaks into (loose, throwable props).
const AD_DEBRIS_PIECES: usize = 3;
/// Object ids from here up are pop-up debris created during the round (not from the manifest).
pub const AD_DEBRIS_ID_BASE: u32 = 0xAD00_0000;
/// `mapping_id` of the loose props a shattered pop-up leaves behind.
pub const AD_DEBRIS_MAPPING_ID: &str = "marketing_ad_debris";

/// Whether `object_id` is a piece of a shattered Marketing pop-up rather than a page element.
pub fn is_ad_debris_id(object_id: u32) -> bool {
    object_id >= AD_DEBRIS_ID_BASE
}
use crate::input::{BufferedAction, InputBuffer, RawInput};
use crate::manifest::{ArenaObject, ObjectInteractions, ObjectPhysics, StageManifest};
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
/// Most fighters that can share the arena.
pub const MAX_PLAYERS: usize = 4;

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
        /// A whole container thrown by Finance: it bursts open and sprays its contents on impact.
        #[serde(default)]
        container: bool,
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

/// A "LIMITED TIME OFFER!" pop-up ad from Marketing's special, drawn over the opponent's side
/// of the arena. It goes away on its own after `ttl` frames, or the opponent clears it early by
/// hitting it (it shatters into throwable debris) or hitting its [X] corner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdPopup {
    pub owner: u8,
    /// Center of the pop-up.
    pub pos: Vec2,
    pub size: Vec2,
    /// Offset from the target's feet when the pop-up is stuck over the target fighter.
    pub follow: Option<Vec2>,
    pub target: u8,
    pub ttl: u16,
    pub max_ttl: u16,
    pub hp: u8,
    /// Which ad copy/colour scheme to draw.
    pub variant: u8,
    /// Frames each slot must wait before it can hit this pop-up again (one hit per swing).
    pub hit_lock: [u8; MAX_PLAYERS],
    /// Shake frames after a hit that didn't break it.
    pub shake: u8,
}

impl AdPopup {
    pub fn rect(&self) -> Rect {
        Rect::new(
            self.pos.x - self.size.x * 0.5,
            self.pos.y - self.size.y * 0.5,
            self.size.x,
            self.size.y,
        )
    }

    /// The [X] close button in the top-right corner.
    pub fn close_rect(&self) -> Rect {
        let r = self.rect();
        Rect::new(
            r.right() - AD_POPUP_CLOSE_SIZE - 4.0,
            r.y + 4.0,
            AD_POPUP_CLOSE_SIZE,
            AD_POPUP_CLOSE_SIZE,
        )
    }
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
    /// Two to `MAX_PLAYERS` fighters, indexed by slot. With more than two it is a free-for-all.
    pub fighters: Vec<FighterState>,
    pub buffers: Vec<InputBuffer>,
    /// The CPU plays slot 1. Only applies to two-fighter matches (see `is_cpu`).
    pub p2_ai_enabled: bool,
    pub ai: AiController,
    pub projectiles: Vec<Projectile>,
    pub fragments: Vec<DomFragment>,
    pub particles: Vec<Particle>,
    pub callouts: Vec<FloatingCallout>,
    pub ad_popups: Vec<AdPopup>,
    next_ad_debris_id: u32,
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
        Self::with_players(manifest, &[p1_dept, p2_dept], p2_ai_enabled)
    }

    /// A match between `departments.len()` fighters (two to `MAX_PLAYERS`).
    pub fn with_players(
        manifest: StageManifest,
        departments: &[Department],
        p2_ai_enabled: bool,
    ) -> Self {
        assert_player_count(departments.len());
        let manifest = manifest.normalized_for_gameplay();
        let floor_y = manifest.floor_y.clamp(
            manifest.viewport_height * 0.45,
            manifest.viewport_height - 16.0,
        );
        let mut objects: Vec<RuntimeArenaObject> = manifest
            .objects
            .iter()
            .cloned()
            .map(RuntimeArenaObject::new)
            .collect();
        Self::refresh_locked_children(&mut objects);
        let n = departments.len();
        let fighters: Vec<FighterState> = departments
            .iter()
            .enumerate()
            .map(|(slot, &dept)| {
                let (x, facing) = spawn_point(manifest.viewport_width, slot, n, 1);
                FighterState::new(slot as u8, dept, Vec2::new(x, floor_y), facing)
            })
            .collect();
        let physics = DomPhysicsWorld::new(&manifest, floor_y, &objects, &fighters);

        Self {
            manifest,
            objects,
            fighters,
            buffers: vec![InputBuffer::default(); n],
            p2_ai_enabled,
            ai: AiController::default(),
            projectiles: Vec::new(),
            fragments: Vec::new(),
            particles: Vec::new(),
            callouts: Vec::new(),
            ad_popups: Vec::new(),
            next_ad_debris_id: AD_DEBRIS_ID_BASE,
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

    /// Restarts as a two-fighter match.
    pub fn restart_match(&mut self, p1_dept: Department, p2_dept: Department) {
        self.restart_with_players(&[p1_dept, p2_dept]);
    }

    /// Restarts the match with one fighter per entry of `departments` (two to `MAX_PLAYERS`).
    pub fn restart_with_players(&mut self, departments: &[Department]) {
        assert_player_count(departments.len());
        self.fighters.truncate(departments.len());
        for (slot, &dept) in departments.iter().enumerate() {
            if slot == self.fighters.len() {
                // `start_round` below puts it on its spawn point.
                self.fighters.push(FighterState::new(
                    slot as u8,
                    dept,
                    Vec2::ZERO,
                    Facing::Right,
                ));
            }
            let f = &mut self.fighters[slot];
            f.department = dept;
            f.rounds_won = 0;
            f.meter = 25.0;
        }
        self.buffers
            .resize_with(departments.len(), InputBuffer::default);
        self.round_number = 1;
        self.start_round();
    }

    /// Whether `slot` is played by the CPU.
    pub fn is_cpu(&self, slot: usize) -> bool {
        self.p2_ai_enabled && slot == 1 && self.fighters.len() == 2
    }

    /// Whether `slot` is still in the round.
    fn is_alive(&self, slot: usize) -> bool {
        let f = &self.fighters[slot];
        f.hp > 0.0 && f.status != FighterStatus::Ko
    }

    /// Everyone still in the round except `slot`.
    fn living_opponents(&self, slot: usize) -> Vec<usize> {
        (0..self.fighters.len())
            .filter(|&o| o != slot && self.is_alive(o))
            .collect()
    }

    /// The opponent `slot` is up against: the nearest one still standing, preferring those in
    /// front of the fighter and those not being carried by someone.
    pub fn target_of(&self, slot: usize) -> usize {
        let me = &self.fighters[slot];
        self.living_opponents(slot)
            .into_iter()
            .min_by(|&a, &b| {
                let rank = |o: usize| {
                    let f = &self.fighters[o];
                    let carried = matches!(f.status, FighterStatus::Carried { .. });
                    let behind = (f.pos.x - me.pos.x) * me.facing.sign() < 0.0;
                    (carried, behind)
                };
                rank(a)
                    .cmp(&rank(b))
                    .then(self.distance(slot, a).total_cmp(&self.distance(slot, b)))
            })
            // Everyone else is down: any other fighter will do.
            .unwrap_or(if slot == 0 { 1 } else { 0 })
    }

    fn distance(&self, a: usize, b: usize) -> f32 {
        (self.fighters[a].pos - self.fighters[b].pos).length()
    }

    /// The fighter `slot` is carrying overhead, if any.
    fn carried_by(&self, slot: usize) -> Option<usize> {
        self.fighters
            .iter()
            .position(|f| matches!(f.status, FighterStatus::Carried { by } if by as usize == slot))
    }

    pub fn start_round(&mut self) {
        let floor_y = self.effective_floor_y();
        let n = self.fighters.len();
        for (slot, f) in self.fighters.iter_mut().enumerate() {
            let (x, facing) = spawn_point(self.manifest.viewport_width, slot, n, self.round_number);
            f.reset_for_round(Vec2::new(x, floor_y), facing);
        }
        for buf in &mut self.buffers {
            buf.clear();
        }
        // Pop-up debris only lives for the round it was made in.
        self.objects.retain(|o| !is_ad_debris_id(o.data.id));
        self.next_ad_debris_id = AD_DEBRIS_ID_BASE;
        self.ad_popups.clear();
        for obj in &mut self.objects {
            obj.reset();
        }
        Self::refresh_locked_children(&mut self.objects);
        self.projectiles.clear();
        self.fragments.clear();
        self.particles.clear();
        self.callouts.clear();
        self.physics = DomPhysicsWorld::new(&self.manifest, floor_y, &self.objects, &self.fighters);
        self.timer_frames = ROUND_TIME_SECONDS * 60;
        self.hitstop_frames = 0;
        self.screen_shake = 0.0;
        self.phase = RoundPhase::Intro { frames_left: 55 };
    }

    /// `tick_players` for a two-fighter match.
    pub fn tick(&mut self, p1_input: RawInput, p2_human_input: RawInput) {
        self.tick_players(&[p1_input, p2_human_input]);
    }

    /// Advance the deterministic simulation by exactly one 60 Hz frame (`1/60s`). `inputs` is
    /// indexed by slot; missing entries count as no input.
    pub fn tick_players(&mut self, inputs: &[RawInput]) {
        self.tick_count += 1;

        for slot in 0..self.fighters.len() {
            let mut input = inputs.get(slot).copied().unwrap_or_default();
            if self.is_cpu(slot) {
                input = if matches!(self.phase, RoundPhase::Fighting) {
                    self.ai.next_input(
                        &self.fighters[slot],
                        &self.fighters[0],
                        &self.objects,
                        &self.ad_popups,
                        &mut self.rng,
                    )
                } else {
                    RawInput::default()
                };
            }
            // Sales' "Quick Question" flips the confused fighter's directions before they are
            // buffered.
            if self.fighters[slot].confused_frames > 0 {
                input = input.inverted();
            }
            // Always push inputs into the 6-frame buffer even during hitstop so cancels feel snappy!
            self.buffers[slot].push_frame(input);
        }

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
                for slot in 0..self.fighters.len() {
                    self.step_fighter_physics_only(slot);
                }
                let _ = self.step_box2d_world(false);
                if frames_left <= 1 {
                    if let Some(w) = winner_slot
                        && self.fighters[w as usize].rounds_won >= ROUNDS_TO_WIN
                    {
                        self.phase = RoundPhase::MatchOver { winner_slot: w };
                        return;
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
                for slot in 0..self.fighters.len() {
                    self.step_fighter_physics_only(slot);
                }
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
        for slot in 0..self.fighters.len() {
            self.step_fighter(slot);
        }

        // Prevent fighters from overlapping horizontally (pushbox separation)
        self.resolve_fighter_pushboxes();

        // Resolve melee attacks & command grabs (plus swatting loose Box2D DOM props!)
        self.resolve_melee_hits();

        // Marketing pop-ups: follow their target, age, and break when hit.
        self.step_ad_popups();

        // Step Box2D rigid-body world and resolve projectiles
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
        'objects: for idx in 0..self.objects.len() {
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

            if allow_prop_fighter_hits && let Some(owner) = self.objects[idx].hazard_owner {
                for enemy_slot in self.living_opponents(owner as usize) {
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
                        continue 'objects;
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
                        continue 'objects;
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
            self.damage_single_arena_object(table_id, impact_dmg, false, None);
        }

        events
    }

    /// Turns neutral grounded fighters toward an opponent: the nearest one on the side they are
    /// holding, otherwise the nearest one. So with opponents on both sides the stick picks who to
    /// face, while backing away from everyone still faces (and blocks) them.
    fn update_auto_facing(&mut self) {
        for slot in 0..self.fighters.len() {
            let f = &self.fighters[slot];
            if !f.grounded || !f.can_act() {
                continue;
            }
            let axis = self.buffers[slot].current().axis_x();
            let nearest = self
                .living_opponents(slot)
                .into_iter()
                .map(|o| (self.fighters[o].pos.x - f.pos.x, self.distance(slot, o)))
                .min_by(|a, b| {
                    let off_side = |dx: f32| axis == 0.0 || dx * axis <= 0.0;
                    off_side(a.0).cmp(&off_side(b.0)).then(a.1.total_cmp(&b.1))
                });
            if let Some((dx, _)) = nearest.filter(|(dx, _)| dx.abs() > 4.0) {
                self.fighters[slot].facing = if dx >= 0.0 {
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
        self.fighters[slot].confused_frames = self.fighters[slot].confused_frames.saturating_sub(1);
        self.fighters[slot].slow_frames = self.fighters[slot].slow_frames.saturating_sub(1);
        self.fighters[slot].invert_gravity_frames =
            self.fighters[slot].invert_gravity_frames.saturating_sub(1);

        // Damage-over-time effects: fire (burn) and poison.
        if self.phase == RoundPhase::Fighting && self.fighters[slot].hp > 0.0 {
            if self.fighters[slot].burn_frames > 0 {
                let tick_dmg = self.fighters[slot].burn_dps * FIXED_DT;
                self.fighters[slot].burn_frames = self.fighters[slot].burn_frames.saturating_sub(1);
                self.fighters[slot].hp = (self.fighters[slot].hp - tick_dmg).max(0.0);
                if self.fighters[slot].burn_frames.is_multiple_of(8) {
                    let body = self.fighters[slot].body_rect().center();
                    let jitter =
                        Vec2::new(self.rng.next_signed() * 14.0, self.rng.next_signed() * 18.0);
                    self.spawn_sparks(body + jitter, ParticleKind::HitSpark, 1);
                }
                if self.fighters[slot].burn_frames == 0 {
                    self.fighters[slot].burn_dps = 0.0;
                }
            }
            if self.fighters[slot].poison_frames > 0 && self.fighters[slot].hp > 0.0 {
                let tick_dmg = self.fighters[slot].poison_dps * FIXED_DT;
                self.fighters[slot].poison_frames =
                    self.fighters[slot].poison_frames.saturating_sub(1);
                self.fighters[slot].hp = (self.fighters[slot].hp - tick_dmg).max(0.0);
                if self.fighters[slot].poison_frames == 0 {
                    self.fighters[slot].poison_dps = 0.0;
                }
            }
            if self.fighters[slot].hp <= 0.0
                && !matches!(
                    self.fighters[slot].status,
                    FighterStatus::Ko | FighterStatus::Knockdown { .. }
                )
            {
                self.fighters[slot].status = FighterStatus::Knockdown { frames_left: 42 };
                self.fighters[slot].vel = Vec2::new(0.0, -200.0);
                self.fighters[slot].grounded = false;
            }
        }

        let slow_mult = if self.fighters[slot].slow_frames > 0 {
            0.50
        } else {
            1.0
        };
        let jump_mult = if self.fighters[slot].slow_frames > 0 {
            0.78
        } else {
            1.0
        };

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
            FighterStatus::ComplianceTraining { frames_left } => {
                if self.fighters[slot].grounded {
                    self.fighters[slot].vel.x *= 0.7;
                }
                self.fighters[slot].status = if frames_left <= 1 {
                    FighterStatus::Idle
                } else {
                    FighterStatus::ComplianceTraining {
                        frames_left: frames_left - 1,
                    }
                };
            }
            FighterStatus::Frozen { frames_left } => {
                if self.fighters[slot].grounded {
                    self.fighters[slot].vel.x *= 0.75;
                }
                self.fighters[slot].status = if frames_left <= 1 {
                    self.fighters[slot].combo_hits_taken = 0;
                    FighterStatus::Idle
                } else {
                    FighterStatus::Frozen {
                        frames_left: frames_left - 1,
                    }
                };
            }
            FighterStatus::CarryingFighter { frames, aim } => {
                if self.carried_by(slot).is_none() {
                    self.fighters[slot].status = FighterStatus::Idle;
                } else {
                    // Rooted while carrying: the stick aims, Special throws.
                    if self.fighters[slot].grounded {
                        self.fighters[slot].vel.x *= 0.5;
                    }
                    let aim = self.update_throw_aim(slot, aim, raw);
                    // Presses in the first few frames are swallowed so a mashed Special doesn't
                    // throw straight away.
                    let pressed = self.buffers[slot].consume(BufferedAction::Special);
                    if (pressed && frames >= CARRY_MIN_FRAMES) || frames >= MAX_CARRY_FRAMES {
                        self.throw_carried_fighter(slot, frames, aim);
                    } else {
                        self.fighters[slot].status = FighterStatus::CarryingFighter {
                            frames: frames + 1,
                            aim,
                        };
                    }
                }
            }
            FighterStatus::Carried { by } => {
                let carrier = by as usize;
                let carried = carrier < self.fighters.len()
                    && carrier != slot
                    && matches!(
                        self.fighters[carrier].status,
                        FighterStatus::CarryingFighter { .. }
                    );
                if carried {
                    // Held overhead: feet just above the carrier's head, no physics of our own.
                    let carrier_pos = self.fighters[carrier].pos;
                    let lift = self.fighters[carrier].department.stats().height + 4.0;
                    self.fighters[slot].pos = Vec2::new(carrier_pos.x, carrier_pos.y - lift);
                    self.fighters[slot].vel = Vec2::ZERO;
                    self.fighters[slot].grounded = false;
                    self.fighters[slot].standing_on_object = None;
                    return;
                }
                // The carrier was interrupted: drop.
                self.fighters[slot].status = FighterStatus::Hitstun { frames_left: 12 };
            }
            FighterStatus::Dash { frames_left, dir } => {
                self.fighters[slot].vel.x = dir * stats.dash_speed * slow_mult;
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
                    self.start_special_move(slot);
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
                        self.fighters[slot].vel.y = -stats.jump_speed * jump_mult;
                        self.fighters[slot].grounded = false;
                        self.fighters[slot].standing_on_object = None;
                        self.fighters[slot].air_jumps_left = 1;
                        let foot = self.fighters[slot].pos;
                        self.spawn_dust(foot, 5);
                    } else {
                        self.fighters[slot].air_jumps_left -= 1;
                        self.fighters[slot].vel.y = -stats.jump_speed * 0.88 * jump_mult;
                        let axis = raw.axis_x();
                        if axis != 0.0 {
                            self.fighters[slot].vel.x = axis * stats.walk_speed * 1.05 * slow_mult;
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
                            let walk_speed = stats.walk_speed * slow_mult;
                            if self.fighters[slot].grounded {
                                self.fighters[slot].vel.x = axis * walk_speed;
                                self.fighters[slot].status = FighterStatus::Walk;
                            } else {
                                // Smooth air control while preserving faster dash-jump momentum
                                let target_vx = axis * walk_speed;
                                if self.fighters[slot].vel.x * axis < walk_speed {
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

        let pre_vel = self.fighters[slot].vel;
        self.apply_fighter_kinematics(slot);
        self.check_thrown_fighter_crash(slot, pre_vel);
    }

    fn start_special_move(&mut self, slot: usize) {
        let dept = self.fighters[slot].department;
        let dir = self.fighters[slot].facing.sign();
        match dept {
            Department::Finance => {
                // Hostile Takeover: lift a whole table/image if one is in reach. Otherwise step in
                // with the Forensic Audit smash.
                if self.fighters[slot].held_prop.is_none() && self.try_take_container(slot) {
                    return;
                }
                self.fighters[slot].vel.x = dir * 210.0;
            }
            // Restructuring: lunge into the command grab.
            Department::Corporate => self.fighters[slot].vel.x = dir * 380.0,
            // Effect-only specials: the wind-up plays, the effect fires when it becomes active.
            Department::Engineering
            | Department::Sales
            | Department::HrLegal
            | Department::Marketing => {}
        }
        self.fighters[slot].status = FighterStatus::Attack {
            spec: move_spec_for(dept, MoveKind::Special),
            frame: 0,
            hit_connected: false,
            spawned_effect: false,
        };
    }

    fn trigger_move_side_effects(&mut self, slot: usize, kind: MoveKind, _raw: RawInput) {
        let dept = self.fighters[slot].department;
        let pos = self.fighters[slot].pos;
        let head = Vec2::new(pos.x, pos.y - 108.0);
        let opp = self.target_of(slot);
        let opp_head = Vec2::new(self.fighters[opp].pos.x, self.fighters[opp].pos.y - 112.0);
        let opp_targetable = self.is_alive(opp)
            && !matches!(self.fighters[opp].status, FighterStatus::Carried { .. });

        match (dept, kind) {
            (Department::Engineering, MoveKind::Special) => {
                let launched = self.parallel_deploy(slot);
                if launched == 0 {
                    // Nothing in range: most of the cooldown comes back.
                    let cd = &mut self.fighters[slot].special_cooldown_frames;
                    *cd = (*cd).min(60);
                    self.spawn_callout(head, "NOTHING TO DEPLOY", [170, 185, 200, 255]);
                } else {
                    self.screen_shake = self.screen_shake.max(6.0);
                    self.spawn_sparks(Vec2::new(pos.x, pos.y - 64.0), ParticleKind::HitSpark, 12);
                    self.spawn_callout(
                        head,
                        &format!("PARALLEL DEPLOY x{launched}!"),
                        [80, 235, 255, 255],
                    );
                }
            }
            (Department::Sales, MoveKind::Special) => {
                // Quick Question: the opponent's directions are swapped for a while.
                self.spawn_callout(head, "GOT A QUICK QUESTION?", [255, 200, 70, 255]);
                if opp_targetable {
                    self.fighters[opp].confused_frames = SALES_CONFUSION_FRAMES;
                    self.spawn_callout(opp_head, "CONTROLS INVERTED?!", [255, 160, 50, 255]);
                }
            }
            (Department::HrLegal, MoveKind::Special) => {
                // Mandatory Training: the opponent stops to watch a compliance video.
                self.spawn_callout(head, "MANDATORY TRAINING!", [245, 85, 110, 255]);
                if opp_targetable && self.fighters[opp].thrown_by.is_none() {
                    self.fighters[opp].status = FighterStatus::ComplianceTraining {
                        frames_left: COMPLIANCE_TRAINING_FRAMES,
                    };
                    self.fighters[opp].vel.x = 0.0;
                    self.spawn_callout(opp_head, "COMPLIANCE VIDEO", [200, 150, 255, 255]);
                }
            }
            (Department::Marketing, MoveKind::Special) => {
                // Limited Time Offer: pop-up ads all over the opponent's side of the arena.
                self.spawn_callout(head, "LIMITED TIME OFFER!", [255, 95, 160, 255]);
                if opp_targetable {
                    self.spawn_ad_popups(slot, opp);
                    self.spawn_callout(opp_head, "SUBSCRIBE NOW!", [255, 150, 200, 255]);
                }
            }
            (Department::Finance, MoveKind::Special) => {
                // Forensic Audit: melee golden ledger smash that shakes loose nearby UI widgets!
                self.screen_shake = self.screen_shake.max(8.0);
                self.spawn_callout(head, "FORENSIC AUDIT!", [245, 215, 95, 255]);
                let audit_zone = Rect::new(pos.x - 115.0, pos.y - 115.0, 230.0, 140.0);
                self.dislodge_props_in_rect(audit_zone, pos, 3);
                self.damage_arena_objects_in_rect(audit_zone, 45.0, true, slot);
                self.physics.apply_radial_blast(pos, 155.0, 3.2);
            }
            (Department::Finance, MoveKind::Heavy) => {
                // Q4 Audit Slam: local melee ground tremor (no traveling projectile!)
                self.screen_shake = self.screen_shake.max(8.5);
                self.spawn_callout(head, "Q4 AUDIT SLAM!", [110, 255, 160, 255]);
                let slam_zone = Rect::new(pos.x - 160.0, pos.y - 130.0, 320.0, 160.0);
                self.dislodge_props_in_rect(slam_zone.expand(45.0), pos, 3);
                self.damage_arena_objects_in_rect(slam_zone, 40.0, true, slot);
                self.physics.apply_radial_blast(pos, 210.0, 4.0);
            }
            _ => {}
        }
    }

    /// Marketing (`owner`) puts up pop-up ads over `target`: one stuck over the target fighter,
    /// the rest scattered around them on their side of the arena. Replaces any still up.
    fn spawn_ad_popups(&mut self, owner: usize, target: usize) {
        self.ad_popups.retain(|p| p.owner as usize != owner);
        let arena_w = self.manifest.viewport_width;
        let floor_y = self.effective_floor_y();
        let tpos = self.fighters[target].pos;
        let theight = self.fighters[target].department.stats().height;
        // "Their side": away from the owner, unless the target is backed into a wall.
        let away = if tpos.x >= self.fighters[owner].pos.x {
            1.0
        } else {
            -1.0
        };
        let variant_base = (self.rng.next_u32() % 4) as u8;

        for i in 0..AD_POPUP_COUNT {
            let size = Vec2::new(
                210.0 + self.rng.next_f32() * 60.0,
                135.0 + self.rng.next_f32() * 35.0,
            );
            let (pos, follow) = if i == 0 {
                let off = Vec2::new(0.0, -theight * 0.55);
                (tpos + off, Some(off))
            } else {
                let side = if i == 1 { away } else { -away };
                let dx = side * (150.0 + self.rng.next_f32() * 90.0);
                let dy = -theight - 40.0 - self.rng.next_f32() * 110.0;
                (Vec2::new(tpos.x + dx, tpos.y + dy), None)
            };
            let half = size * 0.5;
            let pos = Vec2::new(
                pos.x
                    .clamp(half.x + 4.0, (arena_w - half.x - 4.0).max(half.x + 4.0)),
                pos.y
                    .clamp(half.y + 4.0, (floor_y - half.y).max(half.y + 4.0)),
            );
            // Stagger the expiry a little so they don't all vanish on the same frame.
            let ttl = AD_POPUP_FRAMES + i as u16 * 8;
            self.ad_popups.push(AdPopup {
                owner: owner as u8,
                pos,
                size,
                follow,
                target: target as u8,
                ttl,
                max_ttl: ttl,
                hp: AD_POPUP_HP,
                variant: (variant_base + i as u8) % 4,
                hit_lock: [0; MAX_PLAYERS],
                shake: 0,
            });
        }
    }

    /// Ages the pop-ups, keeps the stuck one over its target, and lets anyone but the owner
    /// break them with attacks: a hit on the [X] closes one outright, a light hit cracks it and a
    /// heavy hit (or a second light one) shatters it into throwable debris.
    fn step_ad_popups(&mut self) {
        if self.ad_popups.is_empty() {
            return;
        }
        let hitboxes: Vec<_> = self.fighters.iter().map(|f| f.attack_reach()).collect();
        let mut shattered: Vec<(AdPopup, usize, bool)> = Vec::new();
        let mut i = 0;
        while i < self.ad_popups.len() {
            let p = &mut self.ad_popups[i];
            p.ttl = p.ttl.saturating_sub(1);
            p.shake = p.shake.saturating_sub(1);
            for l in &mut p.hit_lock {
                *l = l.saturating_sub(1);
            }
            if let Some(off) = p.follow {
                let t = &self.fighters[p.target as usize];
                p.pos = t.pos + off;
            }

            let mut broken: Option<(usize, bool)> = None;
            for (slot, hb) in hitboxes.iter().enumerate() {
                let Some((rect, heavy)) = *hb else {
                    continue;
                };
                if slot == p.owner as usize || p.hit_lock[slot] > 0 || !rect.intersects(p.rect()) {
                    continue;
                }
                p.hit_lock[slot] = 24;
                if rect.intersects(p.close_rect()) {
                    p.hp = 0;
                    broken = Some((slot, true));
                    break;
                }
                p.hp = p.hp.saturating_sub(if heavy { 2 } else { 1 });
                p.shake = 10;
                if p.hp == 0 {
                    broken = Some((slot, false));
                    break;
                }
            }

            if let Some((slot, closed)) = broken {
                shattered.push((self.ad_popups.remove(i), slot, closed));
            } else if self.ad_popups[i].ttl == 0 {
                self.ad_popups.remove(i);
            } else {
                i += 1;
            }
        }

        for (popup, slot, closed) in shattered {
            self.shatter_ad_popup(&popup, slot, closed);
        }
    }

    /// Breaks `popup` (hit by `slot`) into loose props that `slot` can pick up and throw.
    fn shatter_ad_popup(&mut self, popup: &AdPopup, slot: usize, closed: bool) {
        // The pieces fly the way the punch was thrown.
        let dir = self.fighters[slot].facing.sign();
        let floor_y = self.effective_floor_y();
        let piece = Vec2::new(
            (popup.size.x / AD_DEBRIS_PIECES as f32).clamp(36.0, 96.0),
            (popup.size.y * 0.45).clamp(26.0, 72.0),
        );
        let r = popup.rect();
        for k in 0..AD_DEBRIS_PIECES {
            let fx = (k as f32 + 0.5) / AD_DEBRIS_PIECES as f32;
            let center = Vec2::new(
                r.x + r.w * fx,
                (r.y + r.h * (0.3 + 0.4 * (k % 2) as f32)).min(floor_y - piece.y * 0.5 - 2.0),
            );
            let vel = Vec2::new(
                dir * (180.0 + self.rng.next_f32() * 200.0) + (fx - 0.5) * 220.0,
                -200.0 - self.rng.next_f32() * 160.0,
            );
            let spin = self.rng.next_signed() * 8.0;
            self.spawn_ad_debris(center, piece, vel, spin, slot as u8);
        }
        self.spawn_prop_shards(popup.pos, 6);
        let text = if closed { "[X] CLOSED!" } else { "AD BLOCKED!" };
        self.spawn_callout(Vec2::new(popup.pos.x, r.y), text, [255, 150, 200, 255]);
    }

    /// Adds a loose prop for a piece of a shattered pop-up. It behaves like any page debris:
    /// grabbable, throwable, and a hazard to the other fighter while flying fast.
    fn spawn_ad_debris(&mut self, center: Vec2, size: Vec2, vel: Vec2, spin: f32, owner: u8) {
        let id = self.next_ad_debris_id;
        self.next_ad_debris_id = self
            .next_ad_debris_id
            .wrapping_add(1)
            .max(AD_DEBRIS_ID_BASE);
        let data = ArenaObject {
            id,
            mapping_id: AD_DEBRIS_MAPPING_ID.to_string(),
            role: ObjectRole::ProjectileAmmo,
            rect: Rect::new(
                center.x - size.x * 0.5,
                center.y - size.y * 0.5,
                size.x,
                size.y,
            ),
            sprite_path: None,
            parent_id: None,
            sprite_source_id: None,
            sprite_uv: None,
            dom_selector_ref: None,
            label: Some("AD".to_string()),
            physics: ObjectPhysics {
                solid: false,
                one_way_top: false,
                destructible: true,
                melee_only: true,
                drop_contents_on_break: false,
                hp: 30.0,
                max_hp: 30.0,
                mass: 0.8,
                detach_on_grab: true,
                shatter_on_break: true,
            },
            interactions: ObjectInteractions {
                dust_on_land: false,
                heavy_hit_shake: 2.0,
                heavy_hit_hp_damage: 30.0,
                grab_action: "throw".to_string(),
                character_affinity: vec!["marketing".to_string()],
                throw_damage: 55.0,
                throw_knockback: 300.0,
                throw_spin: true,
                smash_fragments: 4,
                smash_stun_ms: 0,
                effect: None,
            },
        };
        let mut obj = RuntimeArenaObject::new(data);
        obj.dislodged = true;
        obj.dynamic_pos = center;
        obj.dynamic_vel = vel;
        obj.dynamic_size = size;
        obj.angular_vel = spin;
        obj.hazard_owner = Some(owner);
        self.objects.push(obj);
        self.physics
            .spawn_loose_prop(id, center, size, 0.8, vel, spin);
    }

    /// Whether any fighter is using object `id` as a platform.
    fn is_stood_on(&self, id: u32) -> bool {
        self.fighters
            .iter()
            .any(|f| f.standing_on_object == Some(id))
    }

    /// Whether `obj` can be ripped off the page and thrown (by a grab or Parallel Deploy).
    fn is_grabbable_prop(&self, obj: &RuntimeArenaObject) -> bool {
        let is_oversized = (obj.data.rect.w > 260.0 && obj.data.rect.h > 140.0)
            || obj.data.rect.w > self.manifest.viewport_width * 0.30;
        obj.intact
            && !obj.locked_in_parent
            && obj.grabbed_by.is_none()
            && !self.is_stood_on(obj.data.id)
            && (!is_oversized || obj.data.is_melee_bar())
            && (obj.data.role == ObjectRole::ProjectileAmmo || obj.data.physics.detach_on_grab)
    }

    /// Engineering's "Parallel Deploy": every grabbable prop near the fighter (up to
    /// `DEPLOY_MAX_PROPS`) is pulled off the page and fired outward in a fan at full power.
    /// Returns how many were launched.
    fn parallel_deploy(&mut self, slot: usize) -> usize {
        let center = self.fighters[slot].body_rect().center();
        let mut picks: Vec<(usize, f32, f32)> = self
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| self.is_grabbable_prop(o))
            .filter_map(|(idx, o)| {
                let c = o.world_rect().center();
                let d = (c - center).length();
                (d <= DEPLOY_RADIUS).then_some((idx, d, c.x))
            })
            .collect();
        picks.sort_by(|a, b| a.1.total_cmp(&b.1));
        picks.truncate(DEPLOY_MAX_PROPS);
        // Left-most prop flies left, right-most flies right, the rest fan out over the top.
        picks.sort_by(|a, b| a.2.total_cmp(&b.2));

        let n = picks.len();
        let pos = self.fighters[slot].pos;
        for (i, &(idx, _, _)) in picks.iter().enumerate() {
            let aim = if n == 1 {
                let to_opp = self.fighters[self.target_of(slot)].body_rect().center() - center;
                Vec2::new(to_opp.x, to_opp.y - 40.0).normalized_or_zero()
            } else {
                // From 200 degrees (left, a little down) to -20 degrees (right, a little down).
                let t = i as f32 / (n - 1) as f32;
                let angle = (200.0 - 220.0 * t).to_radians();
                Vec2::new(angle.cos(), -angle.sin())
            };
            let aim = if aim.length_sq() > 1e-6 {
                aim
            } else {
                self.fighters[slot].default_throw_aim()
            };
            let from = self.objects[idx].world_rect().center();
            self.spawn_dust(from, 4);
            let held = self.take_object_as_prop(slot, idx);
            self.launch_prop_projectile(slot, held, 1.0, false, aim, pos, 62.0, DEPLOY_DAMAGE_MULT);
        }
        n
    }

    /// Finance's "Hostile Takeover": lifts the nearest intact destructible container (data table,
    /// image) whole, contents and all. Returns false when none is in reach.
    fn try_take_container(&mut self, slot: usize) -> bool {
        let reach = self.fighters[slot].body_rect().expand(56.0);
        let fighter_center = reach.center();
        let max_w = self.manifest.viewport_width * 0.75;
        let best = self
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| {
                o.intact
                    && !o.dislodged
                    && !o.locked_in_parent
                    && o.grabbed_by.is_none()
                    && o.data.is_destructible_container()
                    && o.data.rect.w <= max_w
                    && o.world_rect().intersects(reach)
            })
            .map(|(idx, o)| (idx, (o.world_rect().center() - fighter_center).length()))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((idx, _)) = best else {
            return false;
        };

        let dept = self.fighters[slot].department;
        let obj_id = self.objects[idx].data.id;
        let raw = self.objects[idx].data.rect;
        let center = raw.center();
        let affinity_bonus = self.affinity_bonus(idx, dept);
        let k = (CONTAINER_MAX_HELD_SIZE.x / raw.w.max(1.0))
            .min(CONTAINER_MAX_HELD_SIZE.y / raw.h.max(1.0))
            .min(1.0);
        let size = Vec2::new((raw.w * k).max(24.0), (raw.h * k).max(18.0));

        self.physics.remove_static_object(obj_id);
        self.physics.remove_loose_prop(obj_id);
        let obj = &mut self.objects[idx];
        obj.intact = false;
        obj.dislodged = false;
        obj.hazard_owner = None;
        obj.shake_frames = 0;
        obj.offset = Vec2::ZERO;
        obj.grabbed_by = Some(slot as u8);
        // Its contents stay locked (hidden) inside it until it bursts.

        self.fighters[slot].held_prop = Some(HeldProp {
            object_id: obj_id,
            kind: HeldPropKind::Container,
            durability: 1,
            max_durability: 1,
            size,
            size_factor: prop_size_damage_factor(Vec2::new(raw.w, raw.h)),
            affinity_bonus,
        });
        let cargo = self.container_cargo_count(obj_id);
        self.screen_shake = self.screen_shake.max(4.0);
        self.spawn_dust(center, 10);
        let pos = self.fighters[slot].pos;
        let label = if cargo > 0 {
            format!("HOSTILE TAKEOVER! +{cargo}")
        } else {
            "HOSTILE TAKEOVER!".to_string()
        };
        self.spawn_callout(Vec2::new(pos.x, pos.y - 108.0), &label, [245, 215, 95, 255]);
        true
    }

    /// Contents still sealed inside container `parent_id`.
    fn container_cargo_count(&self, parent_id: u32) -> usize {
        self.objects
            .iter()
            .filter(|o| o.data.parent_id == Some(parent_id) && o.intact && !o.dislodged)
            .count()
    }

    fn affinity_bonus(&self, idx: usize, dept: Department) -> f32 {
        if self.objects[idx]
            .data
            .interactions
            .character_affinity
            .iter()
            .any(|a| a.eq_ignore_ascii_case(dept.affinity_tag()))
        {
            1.25
        } else {
            1.0
        }
    }

    /// Rips object `idx` off the page into a `HeldProp` owned by `slot` (not yet stored on the
    /// fighter).
    fn take_object_as_prop(&mut self, slot: usize, idx: usize) -> HeldProp {
        let dept = self.fighters[slot].department;
        let obj_id = self.objects[idx].data.id;
        let raw_rect = self.objects[idx].data.rect;
        let is_bar = self.objects[idx].data.is_melee_bar();
        let affinity_bonus = self.affinity_bonus(idx, dept);
        let size = if is_bar {
            Vec2::new(raw_rect.w.clamp(14.0, 136.0), raw_rect.h.clamp(14.0, 136.0))
        } else {
            Vec2::new(raw_rect.w.clamp(20.0, 175.0), raw_rect.h.clamp(16.0, 108.0))
        };

        self.physics.remove_static_object(obj_id);
        self.physics.remove_loose_prop(obj_id);
        let obj = &mut self.objects[idx];
        obj.intact = false;
        obj.dislodged = false;
        obj.hazard_owner = None;
        obj.grabbed_by = Some(slot as u8);
        HeldProp {
            object_id: obj_id,
            kind: if is_bar {
                HeldPropKind::MeleeBar
            } else {
                HeldPropKind::ThrowableCard
            },
            durability: 3,
            max_durability: 3,
            size,
            size_factor: prop_size_damage_factor(Vec2::new(raw_rect.w, raw_rect.h)),
            affinity_bonus,
        }
    }

    /// Corporate throws the opponent it is carrying along `aim`, with the power from the meter.
    fn throw_carried_fighter(&mut self, slot: usize, frames: u16, aim: Vec2) {
        let Some(victim) = self.carried_by(slot) else {
            return;
        };
        let dept = self.fighters[slot].department;
        let pos = self.fighters[slot].pos;
        let power = throw_power_for_frames(frames);
        let perfect = is_perfect_throw_power(power);
        let speed_mult = if perfect {
            PERFECT_THROW_SPEED_MULT
        } else {
            1.0
        };
        let dmg_mult = if perfect {
            PERFECT_THROW_DAMAGE_MULT
        } else {
            1.0
        };

        let v = &mut self.fighters[victim];
        v.status = FighterStatus::Knockdown { frames_left: 150 };
        v.vel = aim * ((560.0 + 760.0 * power) * speed_mult);
        v.grounded = false;
        v.standing_on_object = None;
        v.thrown_by = Some(slot as u8);
        v.thrown_damage = (55.0 + 85.0 * power) * dmg_mult;

        self.fighters[slot].status = FighterStatus::Attack {
            spec: move_spec_for(dept, MoveKind::PropGrabThrow),
            frame: 0,
            hit_connected: true,
            spawned_effect: true,
        };
        let pct = (power * 100.0).round() as u32;
        let (label, col) = if perfect {
            ("PERFECT RESTRUCTURE!!".to_string(), [255, 90, 220, 255])
        } else {
            (format!("RESTRUCTURING {pct}%"), [230, 190, 90, 255])
        };
        self.spawn_callout(Vec2::new(pos.x, pos.y - 112.0), &label, col);
        if perfect {
            self.screen_shake = self.screen_shake.max(5.0);
        }
    }

    /// A fighter thrown by Corporate flies until it hits a wall, the floor or a platform; the
    /// crash deals the throw damage (more for a fast or wall impact) and smashes what it lands on.
    fn check_thrown_fighter_crash(&mut self, slot: usize, pre_vel: Vec2) {
        let Some(thrower) = self.fighters[slot].thrown_by else {
            return;
        };
        let thrower = (thrower as usize).min(self.fighters.len() - 1);
        let half_w = self.fighters[slot].department.stats().width * 0.5;
        let min_x = half_w + 16.0;
        let max_x = (self.manifest.viewport_width - half_w - 16.0).max(min_x + 40.0);
        let x = self.fighters[slot].pos.x;
        let hit_wall =
            (x <= min_x + 0.5 && pre_vel.x < -150.0) || (x >= max_x - 0.5 && pre_vel.x > 150.0);
        let landed = self.fighters[slot].grounded;
        let body = self.fighters[slot].body_rect();

        if !hit_wall && !landed {
            // Still flying: bowl loose props out of the way.
            if pre_vel.length_sq() > 300.0 * 300.0 {
                let dir = if pre_vel.x >= 0.0 { 1.0 } else { -1.0 };
                self.physics.swat_bodies_in_rect(body, pre_vel * 0.6, dir);
            }
            return;
        }

        let speed = pre_vel.length();
        let speed = if speed.is_finite() { speed } else { 0.0 };
        let speed_mult = (speed / 900.0).clamp(0.6, 1.35);
        let wall_mult = if hit_wall { 1.2 } else { 1.0 };
        let dmg = self.fighters[slot].thrown_damage * speed_mult * wall_mult;
        let standing_on = self.fighters[slot].standing_on_object;

        let f = &mut self.fighters[slot];
        f.thrown_by = None;
        f.thrown_damage = 0.0;
        f.hp = (f.hp - dmg).max(0.0);
        f.combo_hits_taken = f.combo_hits_taken.saturating_add(1);
        f.status = FighterStatus::Knockdown { frames_left: 48 };
        if hit_wall {
            f.vel = Vec2::new(-pre_vel.x * 0.25, -140.0);
            f.grounded = false;
            f.standing_on_object = None;
        } else {
            f.vel = Vec2::new(pre_vel.x * 0.2, 0.0);
        }
        self.fighters[thrower].meter = (self.fighters[thrower].meter + 15.0).min(100.0);

        let crash_pt = if hit_wall {
            body.center()
        } else {
            self.fighters[slot].pos
        };
        // Smash whatever they crashed onto (a table used as a platform) and anything around it.
        if let Some(stand_id) = standing_on {
            self.damage_single_arena_object(stand_id, 40.0 + dmg * 0.8, true, Some(thrower));
        }
        self.damage_arena_objects_in_rect(body.expand(40.0), 30.0 + dmg * 0.3, true, thrower);
        self.dislodge_props_in_rect(body.expand(70.0), crash_pt, 3);
        self.physics.apply_radial_blast(crash_pt, 170.0, 3.5);

        self.hitstop_frames = 9;
        self.screen_shake = self.screen_shake.max(9.0);
        self.spawn_sparks(crash_pt, ParticleKind::HitSpark, 16);
        self.spawn_dust(self.fighters[slot].pos, 10);
        let tag = if hit_wall {
            "WALL SPLAT!"
        } else {
            "RESTRUCTURED!"
        };
        let dmg_i = dmg.round() as i32;
        self.spawn_callout(
            Vec2::new(crash_pt.x, crash_pt.y - 40.0),
            &format!("{tag} -{dmg_i}"),
            [255, 80, 80, 255],
        );
    }

    fn try_prop_grab_or_start_throw(&mut self, slot: usize, raw: RawInput) -> bool {
        let pos = self.fighters[slot].pos;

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
        let mut best_idx: Option<(usize, f32)> = None;
        for (idx, obj) in self.objects.iter().enumerate() {
            let live_rect = obj.world_rect();
            if self.is_grabbable_prop(obj) && live_rect.intersects(reach) {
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
            let obj_center = self.objects[idx].world_rect().center();
            let held = self.take_object_as_prop(slot, idx);
            self.fighters[slot].held_prop = Some(held);
            self.spawn_dust(obj_center, 6);
            if held.kind == HeldPropKind::MeleeBar {
                self.spawn_callout(
                    Vec2::new(pos.x, pos.y - 102.0),
                    "BAR EQUIPPED! (3x)",
                    [115, 255, 175, 255],
                );
            } else {
                let tier = if held.size_factor >= 1.45 {
                    "HEAVY DOM RIPPED!"
                } else if held.size_factor <= 0.72 {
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
        let pos = self.fighters[slot].pos;
        let dept = self.fighters[slot].department;
        let power = throw_power_for_frames(charge_frames);
        let perfect = is_perfect_throw_power(power);

        let Some(held) = self.fighters[slot].held_prop.take() else {
            self.fighters[slot].status = FighterStatus::Idle;
            return;
        };
        self.launch_prop_projectile(slot, held, power, perfect, aim, pos, 43.0, 1.0);

        let spec = move_spec_for(dept, MoveKind::PropGrabThrow);
        self.fighters[slot].status = FighterStatus::Attack {
            spec,
            frame: 0,
            hit_connected: true,
            spawned_effect: true,
        };
        let pct = (power * 100.0).round() as u32;
        let noun = match held.kind {
            HeldPropKind::MeleeBar => "SPEAR",
            HeldPropKind::ThrowableCard => "YEET",
            HeldPropKind::Container => "TAKEOVER",
        };
        let (label, col) = if perfect {
            (format!("PERFECT {noun}!!"), [255, 90, 220, 255])
        } else if power >= 0.92 {
            (format!("BIG {noun} {pct}%"), [255, 145, 70, 255])
        } else if held.kind == HeldPropKind::MeleeBar {
            (format!("{noun} {pct}%"), [120, 255, 190, 255])
        } else {
            (format!("{noun} {pct}%"), [255, 210, 90, 255])
        };
        self.spawn_callout(Vec2::new(pos.x, pos.y - 102.0), &label, col);
        if perfect {
            self.screen_shake = self.screen_shake.max(5.0);
            self.spawn_sparks(Vec2::new(pos.x, pos.y - 80.0), ParticleKind::HitSpark, 10);
        }
    }

    /// Launches `held` as a thrown projectile from `slot`'s chest along `aim` (unit vector).
    /// `power` is the throw meter `[0, 1]`; `reach` is how far from the chest it spawns;
    /// `dmg_mult` scales its damage.
    #[allow(clippy::too_many_arguments)]
    fn launch_prop_projectile(
        &mut self,
        slot: usize,
        held: HeldProp,
        power: f32,
        perfect: bool,
        aim: Vec2,
        pos: Vec2,
        reach: f32,
        dmg_mult: f32,
    ) {
        let dir = if aim.x < 0.0 { -1.0 } else { 1.0 };
        let proj_uid = self.alloc_physics_uid();
        let cargo = if held.kind == HeldPropKind::Container {
            self.container_cargo_count(held.object_id)
        } else {
            0
        };
        let Some((base_dmg, base_kb, sprite_path, throw_spin, scaled_mass)) = self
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
            })
        else {
            return;
        };

        // Worms-style force scaling: the charge sets the launch speed. Damage and knockback are
        // settled on impact from the speed the prop actually hits with (see `thrown_prop_impact`),
        // so `damage`/`knockback` here are the values at THROW_REFERENCE_SPEED. A throw released in
        // the perfect zone at the top of the meter flies faster and gets a flat damage bonus.
        let speed_mult = if perfect {
            PERFECT_THROW_SPEED_MULT
        } else {
            1.0
        };
        let mass_mult = (scaled_mass / 1.5).powf(0.3).clamp(0.8, 1.3);
        let perfect_mult = if perfect {
            PERFECT_THROW_DAMAGE_MULT
        } else {
            1.0
        };
        // A thrown container hits harder for every item still sealed inside it.
        let cargo_mult = 1.0 + 0.04 * cargo.min(15) as f32;
        let dmg = base_dmg * mass_mult * perfect_mult * cargo_mult * dmg_mult;
        let kb = base_kb * (0.80 + 0.25 * held.size_factor) * mass_mult;
        let visual_size = held.size;
        // Containers are big and carried overhead, so they leave from above the head; anything
        // else leaves from the chest.
        let release_height = if held.kind == HeldPropKind::Container {
            self.fighters[slot].department.stats().height + visual_size.y * 0.5
        } else {
            64.0
        };
        let spawn_pos = Vec2::new(
            pos.x + aim.x * reach,
            pos.y - release_height + aim.y * reach,
        );

        let is_spear = held.kind == HeldPropKind::MeleeBar;
        let (vel, rotation, spin, gravity_scale, size, damage, knockback, heavy_knockdown) =
            match held.kind {
                HeldPropKind::MeleeBar => {
                    let long_side = visual_size.x.max(visual_size.y).clamp(36.0, 145.0);
                    let short_side = visual_size.x.min(visual_size.y).clamp(16.0, 48.0);
                    let vel = aim * ((350.0 + 730.0 * power) * speed_mult);
                    (
                        vel,
                        spear_rotation(visual_size, vel, dir),
                        0.0,
                        0.28,
                        Vec2::new(long_side, short_side),
                        dmg * 1.15,
                        kb * 1.12,
                        perfect || power >= 0.45 || held.size_factor >= 1.35,
                    )
                }
                HeldPropKind::ThrowableCard => {
                    let spin = if throw_spin {
                        dir * (5.5 + 8.5 * power)
                    } else {
                        0.0
                    };
                    (
                        aim * ((275.0 + 715.0 * power) * speed_mult),
                        0.0,
                        spin,
                        0.42,
                        visual_size,
                        dmg,
                        kb,
                        perfect || power >= 0.90 || (held.size_factor >= 1.35 && power >= 0.55),
                    )
                }
                HeldPropKind::Container => (
                    // Heavier: a bit slower and droppier, slow tumble, always a knockdown.
                    aim * ((240.0 + 620.0 * power) * speed_mult),
                    0.0,
                    dir * (1.0 + 1.5 * power),
                    0.55,
                    visual_size,
                    dmg,
                    kb * 1.2,
                    true,
                ),
            };

        self.physics.spawn_thrown_prop(
            proj_uid,
            spawn_pos,
            vel,
            visual_size,
            rotation,
            spin,
            gravity_scale,
            scaled_mass,
            is_spear,
        );
        self.projectiles.push(Projectile {
            uid: proj_uid,
            owner_slot: slot as u8,
            pos: spawn_pos,
            vel,
            size,
            damage,
            knockback,
            rotation,
            spin_speed: spin,
            ttl_frames: 175,
            gravity_scale,
            bounces: 0,
            bounce_cooldown: 0,
            visual: ProjectileVisual::UiProp {
                object_id: held.object_id,
                sprite_path,
                visual_size,
                is_spear,
                heavy_knockdown,
                container: held.kind == HeldPropKind::Container,
            },
        });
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

        if self.fighters[slot].invert_gravity_frames > 0 {
            self.fighters[slot].grounded = false;
            self.fighters[slot].standing_on_object = None;
            self.fighters[slot].vel.y -= GRAVITY * 0.55 * FIXED_DT;
            self.fighters[slot].vel.y = self.fighters[slot].vel.y.max(-420.0);
        } else if self.fighters[slot].grounded {
            self.fighters[slot].vel.y = 0.0;
        } else {
            self.fighters[slot].vel.y += GRAVITY * FIXED_DT;
        }

        let vel = self.fighters[slot].vel;
        self.fighters[slot].pos += vel * FIXED_DT;

        // Clamp horizontal arena boundaries & top ceiling so fighters can never fly off-screen
        let min_x = half_w + 16.0;
        let max_x = (self.manifest.viewport_width - half_w - 16.0).max(min_x + 40.0);
        self.fighters[slot].pos.x = self.fighters[slot].pos.x.clamp(min_x, max_x);

        let mut min_y = (stats.height * 0.55).min(48.0);
        if self.fighters[slot].invert_gravity_frames > 0 {
            // Floating fighters stay fully in view, unless they had already jumped higher.
            min_y = min_y.max((stats.height + 8.0).min(prev_y));
        }
        let mut at_ceiling = false;
        if self.fighters[slot].pos.y < min_y {
            at_ceiling = true;
            self.fighters[slot].pos.y = min_y;
            if self.fighters[slot].vel.y < 0.0 {
                self.fighters[slot].vel.y = 0.0;
            }
        }

        // One-way platform top landing when descending
        let new_y = self.fighters[slot].pos.y;
        let fx = self.fighters[slot].pos.x;
        let mut landed_on: Option<(u32, f32, bool)> = None;

        if self.fighters[slot].vel.y >= 0.0
            && self.fighters[slot].drop_through_frames == 0
            && !at_ceiling
        {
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

        if let Some((obj_id, plat_y, dust)) = landed_on
            && plat_y <= floor_y
        {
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
        // Fighters who are out or held overhead don't take up floor space.
        let solid: Vec<usize> = (0..self.fighters.len())
            .filter(|&s| {
                self.is_alive(s)
                    && !matches!(self.fighters[s].status, FighterStatus::Carried { .. })
            })
            .collect();
        for (i, &a) in solid.iter().enumerate() {
            for &b in &solid[i + 1..] {
                let ra = self.fighters[a].body_rect();
                let rb = self.fighters[b].body_rect();
                let Some(overlap) = ra.intersection(rb) else {
                    continue;
                };
                let push = (overlap.w * 0.5).min(14.0);
                let dir = if self.fighters[a].pos.x <= self.fighters[b].pos.x {
                    1.0
                } else {
                    -1.0
                };
                self.fighters[a].pos.x -= dir * push;
                self.fighters[b].pos.x += dir * push;
            }
        }
    }

    fn select_attack_spec(&self, slot: usize, base_kind: MoveKind) -> MoveSpec {
        let dept = self.fighters[slot].department;
        if let Some(prop) = self.fighters[slot].held_prop
            && prop.kind == HeldPropKind::MeleeBar
        {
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
        let hitboxes: Vec<Option<Hitbox>> =
            self.fighters.iter().map(|f| f.active_hitbox()).collect();
        let mut bat_used = vec![false; self.fighters.len()];

        // Allow melee attacks & bat swings to swat loose Box2D props, kick debris, and damage HazardProps!
        for (slot, &maybe_hb) in hitboxes.iter().enumerate() {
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

                    // All melee strikes (Light, Heavy, Bat swings)
                    // damage destructible containers, including tables the fighter is standing on.
                    let dept = self.fighters[slot].department;
                    let side_effect_handled_special =
                        spec.kind == MoveKind::Special && dept == Department::Finance;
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
                            slot,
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

        for (attacker, &maybe_hb) in hitboxes.iter().enumerate() {
            let Some(hb) = maybe_hb else {
                continue;
            };
            // A swing hits everyone it reaches, nearest first; a command grab takes one of them.
            let mut hits: Vec<(usize, Rect)> = self
                .living_opponents(attacker)
                .into_iter()
                .filter_map(|d| Some((d, self.fighters[d].hurtbox()?.rect)))
                .filter(|(_, hurt)| hb.rect.intersects(*hurt))
                .collect();
            hits.sort_by(|a, b| {
                self.distance(attacker, a.0)
                    .total_cmp(&self.distance(attacker, b.0))
            });
            if hb.unblockable_grab {
                hits.truncate(1);
            }
            let Some(&(_, first_hurt)) = hits.first() else {
                continue;
            };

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
            let melee_effect = if is_bat_swing {
                self.fighters[attacker]
                    .held_prop
                    .and_then(|hp| self.object_effect(hp.object_id))
                    .filter(|e| e.on_melee_hit)
            } else {
                None
            };

            for &(defender, _) in &hits {
                self.apply_hit_to_fighter(attacker, defender, hb);
                if let Some(ref eff) = melee_effect {
                    let landed = matches!(
                        self.fighters[defender].status,
                        FighterStatus::Hitstun { .. }
                            | FighterStatus::Knockdown { .. }
                            | FighterStatus::Ko
                    );
                    if landed {
                        self.apply_object_effect_to_fighter(
                            eff,
                            defender,
                            Some(attacker),
                            self.fighters[attacker].body_rect().center(),
                        );
                    }
                }
            }

            if is_bat_swing && !bat_used[attacker] {
                let contact_pt = hb
                    .rect
                    .intersection(first_hurt)
                    .map(|r| r.center())
                    .unwrap_or_else(|| first_hurt.center());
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

        // Corporate "Restructuring" command grab: lift the opponent overhead to throw them.
        if hb.unblockable_grab && self.fighters[attacker].department == Department::Corporate {
            self.start_carry(attacker, defender, hb.damage, contact_pt);
            return;
        }

        let total_damage = hb.damage;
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

    /// `attacker` (Corporate) has grabbed `defender`: deal the grab damage and lift them.
    fn start_carry(&mut self, attacker: usize, defender: usize, damage: f32, contact_pt: Vec2) {
        let d = &mut self.fighters[defender];
        d.hp = (d.hp - damage).max(0.0);
        d.combo_hits_taken = d.combo_hits_taken.saturating_add(1);
        d.thrown_by = None;
        d.vel = Vec2::ZERO;
        if d.hp <= 0.0 {
            d.status = FighterStatus::Knockdown { frames_left: 42 };
            return;
        }
        d.status = FighterStatus::Carried { by: attacker as u8 };
        d.grounded = false;
        d.standing_on_object = None;
        // Lift right away (the carried fighter's own step keeps them there).
        let carrier_pos = self.fighters[attacker].pos;
        let lift = self.fighters[attacker].department.stats().height + 4.0;
        self.fighters[defender].pos = Vec2::new(carrier_pos.x, carrier_pos.y - lift);
        self.fighters[attacker].meter = (self.fighters[attacker].meter + 12.0).min(100.0);
        let aim = self.fighters[attacker].default_throw_aim();
        self.fighters[attacker].status = FighterStatus::CarryingFighter { frames: 1, aim };
        self.fighters[attacker].vel.x = 0.0;
        self.hitstop_frames = 8;
        self.screen_shake = self.screen_shake.max(5.0);
        self.spawn_sparks(contact_pt, ParticleKind::HitSpark, 10);
        self.spawn_callout(contact_pt, "LET'S TAKE THIS OFFLINE!", [230, 190, 90, 255]);
    }

    fn step_projectiles(&mut self, phys_events: &PhysicsStepEvents) {
        let old_projectiles = std::mem::take(&mut self.projectiles);
        let mut remaining = Vec::with_capacity(old_projectiles.len());
        let arena_w = self.manifest.viewport_width;
        let floor_y = self.effective_floor_y();

        for mut proj in old_projectiles {
            proj.ttl_frames = proj.ttl_frames.saturating_sub(1);
            if proj.ttl_frames == 0 {
                self.physics.remove_thrown_prop(proj.uid);
                let ProjectileVisual::UiProp {
                    object_id,
                    visual_size,
                    container,
                    ..
                } = proj.visual;
                if container {
                    self.burst_container_cargo(
                        object_id,
                        proj.pos,
                        visual_size,
                        proj.vel,
                        proj.owner_slot,
                    );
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
                container,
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
                    ThrownImpactTarget::HazardTable(table_id) => {
                        let is_melee_only = self
                            .objects
                            .iter()
                            .find(|o| o.data.id == table_id)
                            .map(|o| o.data.physics.melee_only)
                            .unwrap_or(true);
                        if !is_melee_only && proj.bounce_cooldown == 0 {
                            self.damage_single_arena_object(
                                table_id,
                                proj.damage * 0.65,
                                false,
                                Some(proj.owner_slot as usize),
                            );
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
                let at = Vec2::new(
                    proj.pos.x.clamp(20.0, arena_w - 20.0),
                    proj.pos.y.min(floor_y - visual_size.y.min(36.0) * 0.4),
                );
                self.spawn_uv_shatter(
                    object_id,
                    at,
                    visual_size,
                    proj.rotation,
                    Vec2::new(proj.vel.x * 0.30, -115.0),
                    8,
                );
                if container {
                    self.burst_container_cargo(
                        object_id,
                        at,
                        visual_size,
                        proj.vel,
                        proj.owner_slot,
                    );
                }
                if let Some(eff) = self.object_effect(object_id).filter(|e| e.on_throw)
                    && eff.kind == ObjectEffectKind::Explode
                {
                    self.trigger_object_effect_aoe(&eff, at, None, None);
                }
                continue;
            }

            let pr = proj.rect();

            // Check collision with enemy fighters (the closest one if it touches several)!
            let attacker_slot = proj.owner_slot as usize;
            let struck = self
                .living_opponents(attacker_slot)
                .into_iter()
                .filter_map(|o| Some((o, self.fighters[o].hurtbox()?)))
                .filter(|(_, hurt)| pr.intersects(hurt.rect))
                .min_by(|(_, a), (_, b)| {
                    let d = |r: Rect| (r.center() - proj.pos).length_sq();
                    d(a.rect).total_cmp(&d(b.rect))
                });
            if let Some((enemy_slot, hurt)) = struck {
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
                if let Some(eff) = self.object_effect(object_id).filter(|e| e.on_throw) {
                    if landed {
                        self.apply_object_effect_to_fighter(
                            &eff,
                            enemy_slot,
                            Some(attacker_slot),
                            proj.pos,
                        );
                    }
                    // The blast also catches bystanders; whoever blocked the prop is spared.
                    if eff.kind == ObjectEffectKind::Explode {
                        self.trigger_object_effect_aoe(
                            &eff,
                            proj.pos,
                            Some(attacker_slot),
                            Some(enemy_slot),
                        );
                    }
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
                if container {
                    self.burst_container_cargo(
                        object_id,
                        proj.pos,
                        visual_size,
                        proj.vel,
                        proj.owner_slot,
                    );
                }
                continue;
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
                    && !self.is_stood_on(obj.data.id)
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

    /// `smasher` is the fighter responsible, if any: the object's effect spares them.
    fn damage_single_arena_object(
        &mut self,
        object_id: u32,
        damage: f32,
        is_melee: bool,
        smasher: Option<usize>,
    ) {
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
            self.handle_broken_arena_object(oid, rect, count, drop_contents, smasher);
        }
    }

    /// Damages every object in `zone` on behalf of fighter `smasher`, who is spared by the
    /// effects of whatever breaks.
    fn damage_arena_objects_in_rect(
        &mut self,
        zone: Rect,
        damage: f32,
        enforce_heavy_floor: bool,
        smasher: usize,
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
            self.handle_broken_arena_object(obj_id, rect, count, drop_contents, Some(smasher));
        }

        damaged_destructibles
    }

    fn handle_broken_arena_object(
        &mut self,
        obj_id: u32,
        rect: Rect,
        smash_fragments: usize,
        drop_contents: bool,
        smasher: Option<usize>,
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

        if let Some(eff) = self.object_effect(obj_id).filter(|e| e.on_smash) {
            self.trigger_object_effect_aoe(&eff, center, smasher, None);
        }
    }

    fn object_effect(&self, object_id: u32) -> Option<ObjectEffect> {
        self.objects
            .iter()
            .find(|o| o.data.id == object_id)
            .and_then(|o| o.data.interactions.effect.clone())
    }

    /// Applies `effect` to `target`. `origin` is where it came from: explosions launch the
    /// target away from it.
    fn apply_object_effect_to_fighter(
        &mut self,
        effect: &ObjectEffect,
        target: usize,
        attacker: Option<usize>,
        origin: Vec2,
    ) {
        if self.fighters[target].hp <= 0.0
            || matches!(
                self.fighters[target].status,
                FighterStatus::Ko | FighterStatus::Carried { .. }
            )
        {
            return;
        }
        let at = self.fighters[target].body_rect().center();
        let frames = effect.effective_duration_frames().max(1);
        match effect.kind {
            ObjectEffectKind::Explode => {
                let dmg = effect.effective_damage();
                let dir = if self.fighters[target].pos.x >= origin.x {
                    1.0
                } else {
                    -1.0
                };
                self.fighters[target].hp = (self.fighters[target].hp - dmg).max(0.0);
                self.fighters[target].vel = Vec2::new(dir * 480.0, -420.0);
                self.fighters[target].grounded = false;
                self.fighters[target].standing_on_object = None;
                self.fighters[target].status = FighterStatus::Knockdown { frames_left: 36 };
                if let Some(att) = attacker {
                    self.fighters[att].meter = (self.fighters[att].meter + 8.0).min(100.0);
                }
            }
            ObjectEffectKind::Freeze => {
                self.fighters[target].status = FighterStatus::Frozen {
                    frames_left: frames,
                };
                self.fighters[target].vel.x = 0.0;
                self.spawn_sparks(at, ParticleKind::BlockSpark, 10);
                self.spawn_callout(at, "FROZEN!", [130, 225, 255, 255]);
            }
            ObjectEffectKind::Fire => {
                self.fighters[target].burn_frames = self.fighters[target].burn_frames.max(frames);
                self.fighters[target].burn_dps = self.fighters[target]
                    .burn_dps
                    .max(effect.effective_damage());
                self.spawn_sparks(at, ParticleKind::HitSpark, 8);
                self.spawn_callout(at, "BURNING!", [255, 130, 45, 255]);
            }
            ObjectEffectKind::InvertGravity => {
                self.fighters[target].invert_gravity_frames =
                    self.fighters[target].invert_gravity_frames.max(frames);
                self.fighters[target].grounded = false;
                self.fighters[target].standing_on_object = None;
                self.fighters[target].vel.y = self.fighters[target].vel.y.min(-180.0);
                self.spawn_callout(at, "ANTI-GRAV!", [195, 120, 255, 255]);
            }
            ObjectEffectKind::Slow => {
                self.fighters[target].slow_frames = self.fighters[target].slow_frames.max(frames);
                self.spawn_callout(at, "SLOWED!", [110, 185, 255, 255]);
            }
            ObjectEffectKind::Poison => {
                self.fighters[target].poison_frames =
                    self.fighters[target].poison_frames.max(frames);
                self.fighters[target].poison_dps = self.fighters[target]
                    .poison_dps
                    .max(effect.effective_damage());
                self.spawn_callout(at, "POISONED!", [95, 240, 115, 255]);
            }
        }
    }

    /// Applies `effect` to every fighter near `origin` except `exclude_owner` (who caused it) and
    /// `already_hit`. Knocked-down fighters can't be hit, as with any other attack.
    fn trigger_object_effect_aoe(
        &mut self,
        effect: &ObjectEffect,
        origin: Vec2,
        exclude_owner: Option<usize>,
        already_hit: Option<usize>,
    ) {
        let radius = effect.effective_radius();
        let radius_sq = radius * radius;
        if effect.kind == ObjectEffectKind::Explode {
            self.screen_shake = self.screen_shake.max(12.0);
            self.spawn_sparks(origin, ParticleKind::HitSpark, 22);
            self.spawn_dust(origin, 10);
            let zone = Rect::new(
                origin.x - radius,
                origin.y - radius,
                radius * 2.0,
                radius * 2.0,
            );
            self.dislodge_props_in_rect(zone, origin, EXPLOSION_MAX_DISLODGED);
            self.physics.apply_radial_blast(origin, radius, 8.5);
            self.spawn_callout(origin, "BOOM!", [255, 120, 40, 255]);
        }
        let targets: Vec<usize> = (0..self.fighters.len())
            .filter(|&slot| {
                if exclude_owner == Some(slot) || already_hit == Some(slot) {
                    return false;
                }
                self.fighters[slot]
                    .hurtbox()
                    .is_some_and(|h| (h.rect.center() - origin).length_sq() <= radius_sq)
            })
            .collect();
        for slot in targets {
            self.apply_object_effect_to_fighter(effect, slot, exclude_owner, origin);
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
        let half_w = (parent_rect.w * 0.5).max(1.0);
        let parent_cx = parent_rect.center().x;
        let children = self.sealed_children(parent_id);
        for &idx in &children {
            let raw = self.objects[idx].data.rect;
            let center = raw.center();
            let size = Vec2::new(raw.w.clamp(14.0, 175.0), raw.h.clamp(11.0, 120.0));
            let rel_x = ((center.x - parent_cx) / half_w).clamp(-1.0, 1.0);
            let vel = Vec2::new(
                rel_x * 55.0 + self.rng.next_signed() * 48.0,
                -45.0 - self.rng.next_f32() * 75.0,
            );
            let spin = self.rng.next_signed() * 4.2;
            self.drop_child_as_loose_prop(idx, center, size, vel, spin);
        }
        children.len()
    }

    /// A container thrown by Finance bursts at `at` (drawn at `visual_size`): its contents fly
    /// out as loose props owned by `owner`, so they can still hit the opponent. Returns how many.
    fn burst_container_cargo(
        &mut self,
        parent_id: u32,
        at: Vec2,
        visual_size: Vec2,
        incoming_vel: Vec2,
        owner: u8,
    ) -> usize {
        let Some(parent_rect) = self
            .objects
            .iter()
            .find(|o| o.data.id == parent_id)
            .map(|o| o.data.rect)
        else {
            return 0;
        };
        let kx = visual_size.x / parent_rect.w.max(1.0);
        let ky = visual_size.y / parent_rect.h.max(1.0);
        let parent_c = parent_rect.center();
        let floor_y = self.effective_floor_y();
        let arena_w = self.manifest.viewport_width;
        let carry = Vec2::new(incoming_vel.x * 0.3, incoming_vel.y.min(0.0) * 0.3);

        let children = self.sealed_children(parent_id);
        for &idx in &children {
            let raw = self.objects[idx].data.rect;
            let size = Vec2::new(
                (raw.w * kx).clamp(14.0, 175.0),
                (raw.h * ky).clamp(11.0, 120.0),
            );
            let rel = raw.center() - parent_c;
            let center = Vec2::new(
                (at.x + rel.x * kx).clamp(20.0, (arena_w - 20.0).max(20.0)),
                (at.y + rel.y * ky).min(floor_y - size.y * 0.5 - 2.0),
            );
            let out = Vec2::new(rel.x * kx, rel.y * ky);
            let out = if out.length_sq() > 1.0 {
                out.normalized_or_zero()
            } else {
                Vec2::new(self.rng.next_signed(), -0.5).normalized_or_zero()
            };
            let burst = 260.0 + self.rng.next_f32() * 200.0;
            let vel = carry + out * burst + Vec2::new(0.0, -180.0 - self.rng.next_f32() * 120.0);
            let spin = self.rng.next_signed() * 9.0;
            self.drop_child_as_loose_prop(idx, center, size, vel, spin);
            self.objects[idx].hazard_owner = Some(owner);
        }
        if !children.is_empty() {
            self.spawn_prop_shards(at, 8);
            self.spawn_callout(
                Vec2::new(at.x, at.y - 30.0),
                &format!("ASSETS LIQUIDATED x{}", children.len()),
                [245, 215, 95, 255],
            );
        }
        children.len()
    }

    /// Indices of the intact contents still sealed inside container `parent_id`.
    fn sealed_children(&self, parent_id: u32) -> Vec<usize> {
        self.objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.data.parent_id == Some(parent_id) && o.intact && !o.dislodged)
            .map(|(idx, _)| idx)
            .collect()
    }

    /// Turns contained object `idx` into a loose, grabbable Box2D prop at `center`.
    fn drop_child_as_loose_prop(
        &mut self,
        idx: usize,
        center: Vec2,
        size: Vec2,
        vel: Vec2,
        spin: f32,
    ) {
        let oid = self.objects[idx].data.id;
        let raw = self.objects[idx].data.rect;
        let mass = (self.objects[idx].data.physics.mass
            * prop_size_damage_factor(Vec2::new(raw.w, raw.h)))
        .clamp(0.45, 3.2);
        let obj = &mut self.objects[idx];
        obj.locked_in_parent = false;
        obj.dislodged = true;
        obj.dynamic_pos = center;
        obj.dynamic_vel = vel;
        obj.dynamic_size = size;
        obj.rotation = 0.0;
        obj.angular_vel = spin;
        obj.offset = Vec2::ZERO;
        obj.shake_frames = 0;
        obj.data.role = ObjectRole::ProjectileAmmo;
        obj.data.physics.solid = false;
        obj.data.physics.detach_on_grab = true;
        self.physics
            .spawn_loose_prop(oid, center, size, mass, vel, spin);
    }

    fn check_round_end(&mut self) {
        let timeout = self.timer_frames == 0;
        let mut newly_out = Vec::new();
        for (slot, f) in self.fighters.iter_mut().enumerate() {
            if f.hp <= 0.0 && f.status != FighterStatus::Ko {
                f.status = FighterStatus::Ko;
                f.thrown_by = None;
                f.confused_frames = 0;
                f.clear_object_effects();
                newly_out.push(slot);
            }
        }
        let alive: Vec<usize> = (0..self.fighters.len())
            .filter(|&s| self.is_alive(s))
            .collect();

        if alive.len() > 1 && !timeout {
            for slot in newly_out {
                self.eliminate_fighter(slot);
            }
            return;
        }

        // Last one standing, or the healthiest at time over; a tie is a draw.
        let pct = |s: usize| self.fighters[s].hp / self.fighters[s].max_hp;
        let winner_slot = alive
            .iter()
            .copied()
            .max_by(|&a, &b| pct(a).total_cmp(&pct(b)))
            .filter(|&best| {
                alive
                    .iter()
                    .all(|&o| o == best || pct(best) - pct(o) >= 1e-4)
            })
            .map(|s| s as u8);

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

        // Effect timers don't run once the round is over, so end the effects here.
        for f in &mut self.fighters {
            f.clear_object_effects();
        }

        self.phase = RoundPhase::RoundOver {
            winner_slot,
            frames_left: 110,
        };
    }

    /// `slot` was knocked out while others fight on: break what it was holding and clear the
    /// pop-ups that were covering it.
    fn eliminate_fighter(&mut self, slot: usize) {
        let pos = self.fighters[slot].pos;
        self.ad_popups.retain(|p| p.target as usize != slot);
        if let Some(held) = self.fighters[slot].held_prop.take() {
            if let Some(obj) = self
                .objects
                .iter_mut()
                .find(|o| o.data.id == held.object_id)
            {
                obj.grabbed_by = None;
            }
            let at = Vec2::new(pos.x, pos.y - 80.0);
            let vel = Vec2::new(0.0, -120.0);
            self.spawn_uv_shatter(held.object_id, at, held.size, 0.0, vel, 6);
            if held.kind == HeldPropKind::Container {
                self.burst_container_cargo(held.object_id, at, held.size, vel, slot as u8);
            }
        }
        self.screen_shake = self.screen_shake.max(9.0);
        self.spawn_callout(
            Vec2::new(pos.x, pos.y - 120.0),
            &format!("P{} IS OUT!", slot + 1),
            [255, 85, 85, 255],
        );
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

fn assert_player_count(n: usize) {
    assert!(
        (2..=MAX_PLAYERS).contains(&n),
        "a match needs 2 to {MAX_PLAYERS} fighters, got {n}"
    );
}

/// Where `slot` of `n` starts the round: x position and facing. Two fighters start on opposite
/// sides; more are spread evenly and move one place along each round, so nobody is stuck in the
/// middle all match.
fn spawn_point(arena_w: f32, slot: usize, n: usize, round: u8) -> (f32, Facing) {
    let frac = if n == 2 {
        [0.24, 0.76][slot]
    } else {
        let place = (slot + (round as usize).saturating_sub(1)) % n;
        0.12 + 0.76 * place as f32 / (n - 1) as f32
    };
    let x = (arena_w * frac).max(110.0).min(arena_w - 110.0);
    let facing = if frac <= 0.5 {
        Facing::Right
    } else {
        Facing::Left
    };
    (x, facing)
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
        knockback: if knockback.is_finite() {
            knockback
        } else {
            0.0
        },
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
                container: false,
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
        let slow = hit(
            &card(Vec2::new(300.0, 0.0), 450.0),
            SQUARE,
            false,
            Facing::Left,
        );
        let fast = hit(
            &card(Vec2::new(950.0, 0.0), 450.0),
            SQUARE,
            false,
            Facing::Left,
        );
        assert!(
            fast.damage > slow.damage * 2.0,
            "{} vs {}",
            fast.damage,
            slow.damage
        );
        assert!(fast.knockback > slow.knockback);
        // A lob that is falling fast counts its vertical speed too.
        let falling = hit(
            &card(Vec2::new(150.0, 800.0), 450.0),
            SQUARE,
            false,
            Facing::Left,
        );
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
        assert!(
            brick.knockback > blade.knockback,
            "blunt props push further"
        );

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

#[cfg(test)]
mod object_effect_tests {
    use super::*;

    const COPIER: u32 = 11;

    /// A two-fighter match on the bundled office stage, whose copier (#11) explodes.
    fn office() -> MatchState {
        let json = include_str!("../../../stages/office_arena/manifest.json");
        let manifest: StageManifest = serde_json::from_str(json).expect("valid stage");
        let mut s = MatchState::new(
            manifest,
            Department::Engineering,
            Department::Finance,
            false,
        );
        s.phase = RoundPhase::Fighting;
        s
    }

    fn effect(kind: ObjectEffectKind) -> ObjectEffect {
        ObjectEffect {
            kind,
            duration_secs: Some(0.5),
            radius: Some(155.0),
            damage: Some(48.0),
            on_smash: true,
            on_throw: true,
            on_melee_hit: true,
        }
    }

    fn center_of(s: &MatchState, id: u32) -> Vec2 {
        let obj = s.objects.iter().find(|o| o.data.id == id);
        obj.expect("object").data.rect.center()
    }

    fn idle(s: &mut MatchState, frames: usize) {
        for _ in 0..frames {
            s.tick(RawInput::default(), RawInput::default());
        }
    }

    #[test]
    fn explosions_launch_away_from_the_blast() {
        for side in [-1.0, 1.0] {
            let mut s = office();
            let c = center_of(&s, COPIER);
            s.fighters[0].pos = Vec2::new(c.x + side * 60.0, s.effective_floor_y());
            let e = effect(ObjectEffectKind::Explode);
            s.trigger_object_effect_aoe(&e, c, None, None);
            assert_eq!(s.fighters[0].vel.x.signum(), side);
            // Already on the ground: a second blast can't hit them.
            let hp = s.fighters[0].hp;
            s.trigger_object_effect_aoe(&e, c, None, None);
            assert_eq!(s.fighters[0].hp, hp);
        }
    }

    #[test]
    fn explosions_dislodge_nearby_props() {
        let mut s = office();
        let c = center_of(&s, COPIER);
        s.trigger_object_effect_aoe(&effect(ObjectEffectKind::Explode), c, None, None);
        assert!(s.objects.iter().any(|o| o.dislodged));
    }

    #[test]
    fn smashing_the_copier_spares_the_smasher_only() {
        let mut s = office();
        let c = center_of(&s, COPIER);
        let floor_y = s.effective_floor_y();
        s.fighters[0].pos = Vec2::new(c.x - 60.0, floor_y);
        s.fighters[0].facing = Facing::Right;
        // In the blast, but out of reach of the punches.
        s.fighters[1].pos = Vec2::new(c.x + 130.0, floor_y);
        let hp = [s.fighters[0].hp, s.fighters[1].hp];
        let intact = |s: &MatchState| s.objects.iter().any(|o| o.data.id == COPIER && o.intact);
        for i in 0..900 {
            if !intact(&s) {
                break;
            }
            let input = RawInput {
                heavy: i % 45 == 0,
                ..Default::default()
            };
            s.tick(input, RawInput::default());
        }
        assert!(!intact(&s), "the copier should break");
        assert_eq!(s.fighters[0].hp, hp[0]);
        assert!(s.fighters[1].hp <= hp[1] - 48.0);
    }

    /// Throws the copier at fighter 1 and returns the damage it took. `block` holds back.
    fn throw_copier(explodes: bool, block: bool) -> f32 {
        let mut s = office();
        let floor_y = s.effective_floor_y();
        s.fighters[0].pos = Vec2::new(300.0, floor_y);
        s.fighters[1].pos = Vec2::new(480.0, floor_y);
        if !explodes {
            let obj = s.objects.iter_mut().find(|o| o.data.id == COPIER);
            obj.expect("copier").data.interactions.effect = None;
        }
        let hp = s.fighters[1].hp;
        let (pos, vel) = (Vec2::new(420.0, floor_y - 65.0), Vec2::new(650.0, 0.0));
        let size = Vec2::new(80.0, 80.0);
        s.physics
            .spawn_thrown_prop(9999, pos, vel, size, 0.0, 0.0, 0.1, 1.0, false);
        s.projectiles.push(Projectile {
            uid: 9999,
            owner_slot: 0,
            pos,
            vel,
            size,
            damage: 50.0,
            knockback: 300.0,
            rotation: 0.0,
            spin_speed: 0.0,
            ttl_frames: 175,
            gravity_scale: 0.1,
            bounces: 0,
            bounce_cooldown: 0,
            visual: ProjectileVisual::UiProp {
                object_id: COPIER,
                sprite_path: None,
                visual_size: size,
                is_spear: false,
                heavy_knockdown: true,
                container: false,
            },
        });
        for _ in 0..30 {
            let input = RawInput {
                right: block,
                ..Default::default()
            };
            s.tick(RawInput::default(), input);
            if s.projectiles.is_empty() {
                let status = &s.fighters[1].status;
                let blocked = matches!(status, FighterStatus::Blockstun { .. });
                assert_eq!(blocked, block, "{status:?}");
                return hp - s.fighters[1].hp;
            }
        }
        panic!("the copier never connected");
    }

    #[test]
    fn thrown_explosive_blasts_its_target_unless_blocked() {
        assert!((throw_copier(true, false) - throw_copier(false, false) - 48.0).abs() < 0.01);
        assert_eq!(throw_copier(true, true), throw_copier(false, true));
    }

    #[test]
    fn effects_end_with_the_round() {
        let mut s = office();
        s.fighters[0].rounds_won = 1;
        s.fighters[0].invert_gravity_frames = 600;
        s.fighters[0].burn_frames = 600;
        idle(&mut s, 60);
        assert!(s.fighters[0].pos.y < s.effective_floor_y());
        s.fighters[1].hp = 0.0;
        idle(&mut s, 200);
        assert_eq!(s.phase, RoundPhase::MatchOver { winner_slot: 0 });
        assert_eq!(s.fighters[0].burn_frames, 0);
        assert!(s.fighters[0].grounded);
    }

    #[test]
    fn floating_fighters_stay_on_screen() {
        let mut s = office();
        s.fighters[0].invert_gravity_frames = 300;
        for _ in 0..290 {
            idle(&mut s, 1);
            assert!(s.fighters[0].body_rect().y >= 0.0);
            assert!(!s.fighters[0].grounded);
        }
    }

    #[test]
    fn thawing_ends_the_combo() {
        let mut s = office();
        s.fighters[1].combo_hits_taken = 1;
        let e = effect(ObjectEffectKind::Freeze);
        s.apply_object_effect_to_fighter(&e, 1, Some(0), Vec2::ZERO);
        idle(&mut s, 40);
        assert_eq!(s.fighters[1].status, FighterStatus::Idle);
        assert_eq!(s.fighters[1].combo_hits_taken, 0);
    }

    #[test]
    fn contents_inherit_their_containers_effect() {
        let s = office();
        let mut inherited = 0;
        for o in s.objects.iter().filter(|o| o.data.parent_id.is_some()) {
            let parent = o.data.parent_id.unwrap();
            assert!(s.object_effect(parent).is_some());
            assert_eq!(s.object_effect(o.data.id), s.object_effect(parent));
            inherited += 1;
        }
        assert!(inherited > 0);

        // A child's own effect wins over its parent's.
        let mut m = s.manifest.clone();
        let own = Some(effect(ObjectEffectKind::Freeze));
        let child = m.objects.iter_mut().find(|o| o.parent_id == Some(COPIER));
        let child = child.expect("copier contents");
        child.interactions.effect = own.clone();
        let id = child.id;
        let m = m.normalized_for_gameplay();
        let child = m.objects.iter().find(|o| o.id == id).unwrap();
        assert_eq!(child.interactions.effect, own);
    }
}
