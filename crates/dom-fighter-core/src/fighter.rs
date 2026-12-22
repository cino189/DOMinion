use crate::math::{Hitbox, Hurtbox, Rect, Vec2};
use serde::{Deserialize, Serialize};

/// Frames for the throw power meter to travel from empty to full. Holding past the top makes it
/// bounce back down (and up again), so the release timing matters.
pub const MAX_THROW_CHARGE_FRAMES: u16 = 45;
/// Power at or above this (the top ~4% of the meter) is a "perfect" throw: faster, harder hitting
/// and always a knockdown. With the bouncing meter that is a 5-frame (~83 ms) window per peak.
pub const PERFECT_THROW_POWER: f32 = 0.955;

/// Throw power `[0, 1]` for a charge counter: a triangle wave that rises for
/// `MAX_THROW_CHARGE_FRAMES`, then falls back, and repeats.
pub fn throw_power_for_frames(frames: u16) -> f32 {
    let period = MAX_THROW_CHARGE_FRAMES * 2;
    let phase = frames % period;
    let level = if phase <= MAX_THROW_CHARGE_FRAMES {
        phase
    } else {
        period - phase
    };
    level as f32 / MAX_THROW_CHARGE_FRAMES as f32
}

pub fn is_perfect_throw_power(power: f32) -> bool {
    power >= PERFECT_THROW_POWER
}
/// Neutral throw direction (facing right): about 20 degrees above horizontal.
pub const DEFAULT_THROW_AIM: Vec2 = Vec2::new(0.94, -0.342);

/// Computes a smooth damage and mass multiplier from a DOM element's logical dimensions.
/// Tiny badges/icons (~20x16) yield ~0.55x, medium buttons/bars (~70x35 or 28x80) yield ~1.0x,
/// and large KPI cards/panels (~240x135) scale up to 2.15x.
pub fn prop_size_damage_factor(size: Vec2) -> f32 {
    let w = size.x.abs().max(8.0);
    let h = size.y.abs().max(8.0);
    let eff_dim = (w * h).sqrt();
    if !eff_dim.is_finite() {
        return 1.0;
    }
    (eff_dim / 50.0).powf(0.58).clamp(0.50, 2.15)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Department {
    Engineering,
    Finance,
    Sales,
    HrLegal,
    Corporate,
    Marketing,
}

/// How long Sales' "Quick Question" keeps the opponent's directions inverted (4 s).
pub const SALES_CONFUSION_FRAMES: u16 = 240;
/// How long HR's "Mandatory Training" keeps the opponent watching a compliance video (2.5 s).
/// The first hit they take ends it.
pub const COMPLIANCE_TRAINING_FRAMES: u16 = 150;
/// Corporate auto-throws a carried opponent after this long (2.5 s).
pub const MAX_CARRY_FRAMES: u16 = 150;
/// Corporate ignores Special presses for this long after the grab so a mashed press doesn't
/// throw the opponent straight away.
pub const CARRY_MIN_FRAMES: u16 = 10;
/// How long Marketing's "Limited Time Offer" pop-up ads stay up unless closed (3 s).
pub const AD_POPUP_FRAMES: u16 = 180;

impl Department {
    pub const ALL: [Self; 6] = [
        Self::Engineering,
        Self::Finance,
        Self::Sales,
        Self::HrLegal,
        Self::Corporate,
        Self::Marketing,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Engineering => "ENGINEERING",
            Self::Finance => "FINANCE",
            Self::Sales => "SALES",
            Self::HrLegal => "HR / LEGAL",
            Self::Corporate => "CORPORATE",
            Self::Marketing => "MARKETING",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Engineering => "Scatter / Parallel Deploy",
            Self::Finance => "Breaker / Hostile Takeover",
            Self::Sales => "Trickster / Quick Question",
            Self::HrLegal => "Control / Mandatory Training",
            Self::Corporate => "Grappler / Restructuring",
            Self::Marketing => "Zoner / Limited Time Offer",
        }
    }

    /// Name of the department's special move, as shown on the character select screen.
    pub fn special_name(self) -> &'static str {
        match self {
            Self::Engineering => "Parallel Deploy",
            Self::Finance => "Hostile Takeover",
            Self::Sales => "Quick Question",
            Self::HrLegal => "Mandatory Training",
            Self::Corporate => "Restructuring",
            Self::Marketing => "Limited Time Offer",
        }
    }

    /// One- or two-sentence summary of the special move for the character select screen.
    pub fn special_summary(self) -> &'static str {
        match self {
            Self::Engineering => {
                "Rips up to 6 nearby props off the page and fires them outward in a fan. \
                 With nothing in reach, most of the cooldown comes back."
            }
            Self::Finance => {
                "Lifts a whole data table or image to throw; it bursts into live debris on \
                 impact. No container nearby: a Forensic Audit ledger smash."
            }
            Self::Sales => "Swaps the opponent's directions (left/right, up/down) for 4 s.",
            Self::HrLegal => {
                "The opponent stops to watch a compliance video for 2.5 s. The first hit \
                 they take ends it."
            }
            Self::Corporate => {
                "Unblockable lunging grab. Lift the opponent overhead, aim, and slam them \
                 into the floor, a platform or a wall."
            }
            Self::Marketing => {
                "Three pop-up ads cover the opponent's side for 3 s. Punch them or hit [X] \
                 to clear them; they shatter into throwable debris."
            }
        }
    }

    /// Cooldown in 60 Hz simulation frames after triggering a department special move.
    pub fn special_cooldown_frames(self) -> u16 {
        match self {
            Self::Engineering => 360, // 6s
            Self::Finance => 300,     // 5s
            Self::Sales => 540,       // 9s (the confusion itself lasts 4s)
            Self::HrLegal => 600,     // 10s (the training itself lasts 2.5s)
            Self::Corporate => 330,   // 5.5s
            Self::Marketing => 480,   // 8s (the pop-ups themselves last 3s)
        }
    }

    pub fn affinity_tag(self) -> &'static str {
        match self {
            Self::Engineering => "engineering",
            Self::Finance => "finance",
            Self::Sales => "sales",
            Self::HrLegal => "hr_legal",
            Self::Corporate => "corporate",
            Self::Marketing => "marketing",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "engineering" | "eng" | "dev" | "tech" => Some(Self::Engineering),
            "finance" | "fin" | "accounting" => Some(Self::Finance),
            "sales" | "growth" | "bizdev" => Some(Self::Sales),
            "hr" | "legal" | "hr_legal" | "hr-legal" | "hr/legal" => Some(Self::HrLegal),
            "corporate" | "corp" | "exec" | "executive" | "management" => Some(Self::Corporate),
            "marketing" | "mkt" | "brand" | "pr" | "comms" => Some(Self::Marketing),
            _ => None,
        }
    }

    pub fn stats(self) -> FighterStats {
        match self {
            Self::Engineering => FighterStats {
                max_hp: 960.0,
                walk_speed: 315.0,
                dash_speed: 560.0,
                jump_speed: 960.0,
                width: 48.0,
                height: 92.0,
                damage_taken_meter_mult: 1.85,
            },
            Self::Finance => FighterStats {
                max_hp: 1000.0,
                walk_speed: 255.0,
                dash_speed: 440.0,
                jump_speed: 915.0,
                width: 50.0,
                height: 96.0,
                damage_taken_meter_mult: 1.0,
            },
            Self::Sales => FighterStats {
                max_hp: 1080.0,
                walk_speed: 295.0,
                dash_speed: 510.0,
                jump_speed: 990.0,
                width: 54.0,
                height: 98.0,
                damage_taken_meter_mult: 1.1,
            },
            Self::HrLegal => FighterStats {
                max_hp: 1020.0,
                walk_speed: 265.0,
                dash_speed: 460.0,
                jump_speed: 930.0,
                width: 50.0,
                height: 96.0,
                damage_taken_meter_mult: 1.2,
            },
            Self::Corporate => FighterStats {
                max_hp: 1100.0,
                walk_speed: 250.0,
                dash_speed: 430.0,
                jump_speed: 900.0,
                width: 56.0,
                height: 102.0,
                damage_taken_meter_mult: 1.0,
            },
            Self::Marketing => FighterStats {
                max_hp: 990.0,
                walk_speed: 300.0,
                dash_speed: 530.0,
                jump_speed: 970.0,
                width: 50.0,
                height: 96.0,
                damage_taken_meter_mult: 1.15,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct FighterStats {
    pub max_hp: f32,
    pub walk_speed: f32,
    pub dash_speed: f32,
    pub jump_speed: f32,
    pub width: f32,
    pub height: f32,
    pub damage_taken_meter_mult: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Facing {
    Left,
    Right,
}

impl Facing {
    pub fn sign(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }
}

/// Visual pose enum (kept minimal per spec: 6 key poses + crouch/block).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pose {
    Idle,
    Move,
    Jump,
    Block,
    LightAttack,
    HeavySpecial,
    Hit,
    Ko,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MoveKind {
    Light,
    Heavy,
    Special,
    PropGrabThrow,
    BatLight,
    BatHeavy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeldPropKind {
    /// Dashboard card, button, or control ripped from the page to throw.
    ThrowableCard,
    /// Histogram/chart bar or elongated UI bar that can be swung as a 3-hit melee bat
    /// (`Light`/`Heavy`) or hurled like a spear (`Grab`).
    MeleeBar,
    /// A whole destructible container (data table, image) lifted by Finance's special. It is
    /// thrown like a card and bursts open on impact, spraying its contents.
    Container,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct HeldProp {
    pub object_id: u32,
    pub kind: HeldPropKind,
    pub durability: u8,
    pub max_durability: u8,
    pub size: Vec2,
    pub size_factor: f32,
    pub affinity_bonus: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MoveSpec {
    pub kind: MoveKind,
    pub startup_frames: u16,
    pub active_frames: u16,
    pub recovery_frames: u16,
    pub forward_offset: f32,
    pub vertical_offset: f32,
    pub box_w: f32,
    pub box_h: f32,
    pub damage: f32,
    pub chip_damage: f32,
    pub hitstun_frames: u16,
    pub blockstun_frames: u16,
    pub hitstop_frames: u16,
    pub knockback: Vec2,
    pub is_heavy: bool,
    pub unblockable_grab: bool,
    pub knockdown: bool,
}

impl MoveSpec {
    pub fn total_frames(self) -> u16 {
        self.startup_frames + self.active_frames + self.recovery_frames
    }
}

pub fn move_spec_for(dept: Department, kind: MoveKind) -> MoveSpec {
    match (dept, kind) {
        (_, MoveKind::Light) => MoveSpec {
            kind,
            startup_frames: 4,
            active_frames: 4,
            recovery_frames: 8,
            forward_offset: 22.0,
            vertical_offset: -64.0,
            box_w: 52.0,
            box_h: 28.0,
            damage: 42.0,
            chip_damage: 4.0,
            hitstun_frames: 13,
            blockstun_frames: 9,
            hitstop_frames: 5,
            knockback: Vec2::new(190.0, -40.0),
            is_heavy: false,
            unblockable_grab: false,
            knockdown: false,
        },
        (Department::Finance, MoveKind::Heavy) => {
            // Q4 Audit Slam: heavy ground shockwave that shakes/damages nearby cards & opponents
            MoveSpec {
                kind,
                startup_frames: 11,
                active_frames: 7,
                recovery_frames: 17,
                forward_offset: -16.0,
                vertical_offset: -54.0,
                box_w: 132.0,
                box_h: 54.0,
                damage: 98.0,
                chip_damage: 16.0,
                hitstun_frames: 22,
                blockstun_frames: 15,
                hitstop_frames: 9,
                knockback: Vec2::new(370.0, -240.0),
                is_heavy: true,
                unblockable_grab: false,
                knockdown: true,
            }
        }
        (_, MoveKind::Heavy) => MoveSpec {
            kind,
            startup_frames: 9,
            active_frames: 6,
            recovery_frames: 15,
            forward_offset: 24.0,
            vertical_offset: -72.0,
            box_w: 68.0,
            box_h: 40.0,
            damage: 88.0,
            chip_damage: 12.0,
            hitstun_frames: 20,
            blockstun_frames: 14,
            hitstop_frames: 8,
            knockback: Vec2::new(340.0, -180.0),
            is_heavy: true,
            unblockable_grab: false,
            knockdown: false,
        },
        // Effect-only specials: no hitbox, the effect fires on the first active frame (see
        // `MatchState::trigger_move_side_effects`). Startup is the wind-up the opponent can punish.
        (Department::Engineering, MoveKind::Special) => effect_only_spec(kind, 12, 16),
        (Department::Sales, MoveKind::Special) => effect_only_spec(kind, 14, 18),
        (Department::HrLegal, MoveKind::Special) => effect_only_spec(kind, 16, 20),
        (Department::Marketing, MoveKind::Special) => effect_only_spec(kind, 12, 18),
        (Department::Finance, MoveKind::Special) => {
            // Forensic Audit: the fallback when no container is in reach for Hostile Takeover.
            MoveSpec {
                kind,
                startup_frames: 9,
                active_frames: 7,
                recovery_frames: 16,
                forward_offset: 18.0,
                vertical_offset: -86.0,
                box_w: 84.0,
                box_h: 72.0,
                damage: 112.0,
                chip_damage: 18.0,
                hitstun_frames: 24,
                blockstun_frames: 15,
                hitstop_frames: 10,
                knockback: Vec2::new(380.0, -250.0),
                is_heavy: true,
                unblockable_grab: false,
                knockdown: true,
            }
        }
        (Department::Corporate, MoveKind::Special) => {
            // "Restructuring": lunging command grab. On contact the opponent is lifted overhead and
            // thrown with the next Special press (see `FighterStatus::CarryingFighter`).
            MoveSpec {
                kind,
                startup_frames: 7,
                active_frames: 7,
                recovery_frames: 18,
                forward_offset: 18.0,
                vertical_offset: -78.0,
                box_w: 66.0,
                box_h: 58.0,
                damage: 30.0,
                chip_damage: 0.0,
                hitstun_frames: 28,
                blockstun_frames: 0,
                hitstop_frames: 8,
                knockback: Vec2::ZERO,
                is_heavy: true,
                unblockable_grab: true,
                knockdown: false,
            }
        }
        (_, MoveKind::PropGrabThrow) => MoveSpec {
            kind,
            startup_frames: 5,
            active_frames: 5,
            recovery_frames: 10,
            forward_offset: 16.0,
            vertical_offset: -68.0,
            box_w: 50.0,
            box_h: 46.0,
            damage: 35.0,
            chip_damage: 5.0,
            hitstun_frames: 14,
            blockstun_frames: 9,
            hitstop_frames: 5,
            knockback: Vec2::new(220.0, -80.0),
            is_heavy: false,
            unblockable_grab: false,
            knockdown: false,
        },
        (_, MoveKind::BatLight) => MoveSpec {
            kind,
            startup_frames: 5,
            active_frames: 5,
            recovery_frames: 9,
            forward_offset: 18.0,
            vertical_offset: -72.0,
            box_w: 84.0,
            box_h: 36.0,
            damage: 58.0,
            chip_damage: 8.0,
            hitstun_frames: 16,
            blockstun_frames: 11,
            hitstop_frames: 7,
            knockback: Vec2::new(265.0, -55.0),
            is_heavy: false,
            unblockable_grab: false,
            knockdown: false,
        },
        (_, MoveKind::BatHeavy) => MoveSpec {
            kind,
            startup_frames: 9,
            active_frames: 7,
            recovery_frames: 15,
            forward_offset: 16.0,
            vertical_offset: -86.0,
            box_w: 102.0,
            box_h: 62.0,
            damage: 116.0,
            chip_damage: 18.0,
            hitstun_frames: 24,
            blockstun_frames: 16,
            hitstop_frames: 10,
            knockback: Vec2::new(425.0, -225.0),
            is_heavy: true,
            unblockable_grab: false,
            knockdown: true,
        },
    }
}

/// A special with no hitbox of its own (its effect is applied when it becomes active).
fn effect_only_spec(kind: MoveKind, startup_frames: u16, recovery_frames: u16) -> MoveSpec {
    MoveSpec {
        kind,
        startup_frames,
        active_frames: 2,
        recovery_frames,
        forward_offset: 0.0,
        vertical_offset: 0.0,
        box_w: 0.0,
        box_h: 0.0,
        damage: 0.0,
        chip_damage: 0.0,
        hitstun_frames: 0,
        blockstun_frames: 0,
        hitstop_frames: 0,
        knockback: Vec2::ZERO,
        is_heavy: false,
        unblockable_grab: false,
        knockdown: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum FighterStatus {
    Idle,
    Walk,
    Crouch,
    Dash {
        frames_left: u16,
        dir: f32,
    },
    Attack {
        spec: MoveSpec,
        frame: u16,
        hit_connected: bool,
        spawned_effect: bool,
    },
    /// Holding a ripped prop and charging a throw. The fighter is rooted in place while the
    /// stick/d-pad sets `aim` (a unit vector in screen space, y down).
    ChargingThrow {
        frames: u16,
        aim: Vec2,
    },
    /// HR's "Mandatory Training": stuck watching a compliance video. Can't act or block; the
    /// first hit taken ends it.
    ComplianceTraining {
        frames_left: u16,
    },
    /// Frozen solid by an ice object effect. Can't act or block; ends early on next hit.
    Frozen {
        frames_left: u16,
    },
    /// Corporate holding the opponent overhead. The throw power meter bounces while `frames`
    /// counts up; the next Special press throws along `aim`.
    CarryingFighter {
        frames: u16,
        aim: Vec2,
    },
    /// Being carried by the fighter in slot `by`.
    Carried {
        by: u8,
    },
    Hitstun {
        frames_left: u16,
    },
    Blockstun {
        frames_left: u16,
    },
    Knockdown {
        frames_left: u16,
    },
    Ko,
}

/// Number of art versions each department has.
pub const VARIANT_COUNT: u8 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FighterState {
    pub slot: u8,
    pub department: Department,
    /// Bottom-center foot position in arena coordinates.
    pub pos: Vec2,
    pub vel: Vec2,
    pub facing: Facing,
    pub grounded: bool,
    pub air_jumps_left: u8,
    pub standing_on_object: Option<u32>,
    pub drop_through_frames: u8,
    pub hp: f32,
    pub display_hp: f32,
    pub max_hp: f32,
    pub meter: f32,
    pub special_cooldown_frames: u16,
    pub special_cooldown_max: u16,
    pub status: FighterStatus,
    pub held_prop: Option<HeldProp>,
    pub anim_tick: u32,
    pub rounds_won: u8,
    pub combo_hits_taken: u8,
    /// Frames left with left/right and up/down swapped (Sales' "Quick Question").
    #[serde(default)]
    pub confused_frames: u16,
    /// Frames left burning from a fire object effect.
    #[serde(default)]
    pub burn_frames: u16,
    /// Burn damage per second while `burn_frames > 0`.
    #[serde(default)]
    pub burn_dps: f32,
    /// Frames left poisoned from a poison object effect.
    #[serde(default)]
    pub poison_frames: u16,
    /// Poison damage per second while `poison_frames > 0`.
    #[serde(default)]
    pub poison_dps: f32,
    /// Frames left slowed by a slow object effect.
    #[serde(default)]
    pub slow_frames: u16,
    /// Frames left with inverted gravity from an `invert_gravity` object effect.
    #[serde(default)]
    pub invert_gravity_frames: u16,
    /// Set while flying after being thrown by Corporate: the slot that threw this fighter and
    /// the damage the crash will deal.
    #[serde(default)]
    pub thrown_by: Option<u8>,
    #[serde(default)]
    pub thrown_damage: f32,
    /// Cosmetic art version (0 = version 1, 1 = version 2). Has no gameplay effect.
    #[serde(default)]
    pub variant: u8,
}

impl FighterState {
    pub fn new(slot: u8, department: Department, spawn_pos: Vec2, facing: Facing) -> Self {
        let stats = department.stats();
        Self {
            slot,
            department,
            pos: spawn_pos,
            vel: Vec2::ZERO,
            facing,
            grounded: true,
            air_jumps_left: 1,
            standing_on_object: None,
            drop_through_frames: 0,
            hp: stats.max_hp,
            display_hp: stats.max_hp,
            max_hp: stats.max_hp,
            meter: 25.0,
            special_cooldown_frames: 0,
            special_cooldown_max: department.special_cooldown_frames(),
            status: FighterStatus::Idle,
            held_prop: None,
            anim_tick: 0,
            rounds_won: 0,
            combo_hits_taken: 0,
            confused_frames: 0,
            burn_frames: 0,
            burn_dps: 0.0,
            poison_frames: 0,
            poison_dps: 0.0,
            slow_frames: 0,
            invert_gravity_frames: 0,
            thrown_by: None,
            thrown_damage: 0.0,
            variant: 0,
        }
    }

    pub fn reset_for_round(&mut self, spawn_pos: Vec2, facing: Facing) {
        let stats = self.department.stats();
        self.pos = spawn_pos;
        self.vel = Vec2::ZERO;
        self.facing = facing;
        self.grounded = true;
        self.air_jumps_left = 1;
        self.standing_on_object = None;
        self.drop_through_frames = 0;
        self.hp = stats.max_hp;
        self.display_hp = stats.max_hp;
        self.max_hp = stats.max_hp;
        self.special_cooldown_frames = 0;
        self.special_cooldown_max = self.department.special_cooldown_frames();
        self.status = FighterStatus::Idle;
        self.held_prop = None;
        self.combo_hits_taken = 0;
        self.confused_frames = 0;
        self.clear_object_effects();
        self.thrown_by = None;
        self.thrown_damage = 0.0;
    }

    /// Ends every effect picked up from arena objects.
    pub fn clear_object_effects(&mut self) {
        self.burn_frames = 0;
        self.burn_dps = 0.0;
        self.poison_frames = 0;
        self.poison_dps = 0.0;
        self.slow_frames = 0;
        self.invert_gravity_frames = 0;
        if matches!(self.status, FighterStatus::Frozen { .. }) {
            self.status = FighterStatus::Idle;
        }
    }

    pub fn held_prop_id(&self) -> Option<u32> {
        self.held_prop.map(|p| p.object_id)
    }

    pub fn special_ready(&self) -> bool {
        self.special_cooldown_frames == 0
    }

    pub fn special_cooldown_progress(&self) -> f32 {
        if self.special_cooldown_frames == 0 || self.special_cooldown_max == 0 {
            1.0
        } else {
            (1.0 - self.special_cooldown_frames as f32 / self.special_cooldown_max as f32)
                .clamp(0.0, 1.0)
        }
    }

    pub fn throw_charge_ratio(&self) -> Option<f32> {
        match self.status {
            FighterStatus::ChargingThrow { frames, .. }
            | FighterStatus::CarryingFighter { frames, .. } => Some(throw_power_for_frames(frames)),
            _ => None,
        }
    }

    /// Current throw aim (unit vector, screen space) while charging a throw.
    pub fn throw_aim(&self) -> Option<Vec2> {
        match self.status {
            FighterStatus::ChargingThrow { aim, .. }
            | FighterStatus::CarryingFighter { aim, .. } => Some(aim),
            _ => None,
        }
    }

    /// Aim used when no direction is held: forward with a slight upward arc.
    pub fn default_throw_aim(&self) -> Vec2 {
        Vec2::new(
            self.facing.sign() * DEFAULT_THROW_AIM.x,
            DEFAULT_THROW_AIM.y,
        )
    }

    pub fn body_rect(&self) -> Rect {
        let stats = self.department.stats();
        let crouch_scale = if matches!(self.status, FighterStatus::Crouch) {
            0.72
        } else {
            1.0
        };
        let h = stats.height * crouch_scale;
        Rect::new(
            self.pos.x - stats.width * 0.5,
            self.pos.y - h,
            stats.width,
            h,
        )
    }

    pub fn hurtbox(&self) -> Option<Hurtbox> {
        if matches!(
            self.status,
            FighterStatus::Knockdown { .. } | FighterStatus::Ko | FighterStatus::Carried { .. }
        ) {
            None
        } else {
            Some(Hurtbox {
                rect: self.body_rect(),
            })
        }
    }

    pub fn active_hitbox(&self) -> Option<Hitbox> {
        if let FighterStatus::Attack {
            spec,
            frame,
            hit_connected,
            ..
        } = self.status
            && !hit_connected
            && spec.box_w > 0.0
            && spec.box_h > 0.0
            && frame >= spec.startup_frames
            && frame < spec.startup_frames + spec.active_frames
        {
            let dir = self.facing.sign();
            let x = if dir > 0.0 {
                self.pos.x + spec.forward_offset
            } else {
                self.pos.x - spec.forward_offset - spec.box_w
            };
            let y = self.pos.y + spec.vertical_offset;
            return Some(Hitbox {
                rect: Rect::new(x, y, spec.box_w, spec.box_h),
                damage: spec.damage,
                chip_damage: spec.chip_damage,
                hitstun_frames: spec.hitstun_frames,
                blockstun_frames: spec.blockstun_frames,
                hitstop_frames: spec.hitstop_frames,
                knockback: Vec2::new(spec.knockback.x * dir, spec.knockback.y),
                is_heavy: spec.is_heavy,
                unblockable_grab: spec.unblockable_grab,
                knockdown: spec.knockdown,
            });
        }
        None
    }

    /// Where this fighter's strike reaches while it is active, even after it has already hit the
    /// opponent, and whether it is a heavy hit. Used for things that any swing can break, such as
    /// Marketing's pop-up ads. Grabs and throws don't count.
    pub fn attack_reach(&self) -> Option<(Rect, bool)> {
        let FighterStatus::Attack { spec, frame, .. } = self.status else {
            return None;
        };
        if spec.box_w <= 0.0
            || spec.box_h <= 0.0
            || spec.unblockable_grab
            || spec.kind == MoveKind::PropGrabThrow
            || frame < spec.startup_frames
            || frame >= spec.startup_frames + spec.active_frames
        {
            return None;
        }
        let x = if self.facing.sign() > 0.0 {
            self.pos.x + spec.forward_offset
        } else {
            self.pos.x - spec.forward_offset - spec.box_w
        };
        let heavy = spec.is_heavy || matches!(spec.kind, MoveKind::Heavy | MoveKind::BatHeavy);
        Some((
            Rect::new(x, self.pos.y + spec.vertical_offset, spec.box_w, spec.box_h),
            heavy,
        ))
    }

    pub fn pose(&self, holding_back: bool) -> Pose {
        match self.status {
            FighterStatus::Ko | FighterStatus::Knockdown { .. } => Pose::Ko,
            FighterStatus::Hitstun { .. } | FighterStatus::Carried { .. } => Pose::Hit,
            FighterStatus::Blockstun { .. } => Pose::Block,
            FighterStatus::ComplianceTraining { .. } | FighterStatus::Frozen { .. } => Pose::Idle,
            FighterStatus::CarryingFighter { .. } => Pose::HeavySpecial,
            FighterStatus::Attack { spec, .. } => match spec.kind {
                MoveKind::Light | MoveKind::PropGrabThrow | MoveKind::BatLight => Pose::LightAttack,
                MoveKind::Heavy | MoveKind::Special | MoveKind::BatHeavy => Pose::HeavySpecial,
            },
            FighterStatus::ChargingThrow { .. } => {
                if !self.grounded {
                    Pose::Jump
                } else {
                    Pose::Idle
                }
            }
            FighterStatus::Dash { .. } | FighterStatus::Walk => {
                if !self.grounded {
                    Pose::Jump
                } else {
                    Pose::Move
                }
            }
            FighterStatus::Crouch => Pose::Block,
            FighterStatus::Idle => {
                if !self.grounded {
                    Pose::Jump
                } else if holding_back {
                    Pose::Block
                } else {
                    Pose::Idle
                }
            }
        }
    }

    pub fn can_act(&self) -> bool {
        matches!(
            self.status,
            FighterStatus::Idle | FighterStatus::Walk | FighterStatus::Crouch
        )
    }
}
