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
}

impl Department {
    pub const ALL: [Self; 4] = [Self::Engineering, Self::Finance, Self::Sales, Self::HrLegal];

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Engineering => "ENGINEERING",
            Self::Finance => "FINANCE",
            Self::Sales => "SALES",
            Self::HrLegal => "HR / LEGAL",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Engineering => "Rushdown / Hotfix Tech",
            Self::Finance => "Breaker / Q4 Audit",
            Self::Sales => "Grappler / Deal Closer",
            Self::HrLegal => "Counter / Policy Control",
        }
    }

    /// Cooldown in 60 Hz simulation frames after triggering a department special move.
    pub fn special_cooldown_frames(self) -> u16 {
        match self {
            Self::Engineering => 270, // 4.5s
            Self::Finance => 240,     // 4.0s
            Self::Sales => 270,       // 4.5s
            Self::HrLegal => 210,     // 3.5s
        }
    }

    pub fn affinity_tag(self) -> &'static str {
        match self {
            Self::Engineering => "engineering",
            Self::Finance => "finance",
            Self::Sales => "sales",
            Self::HrLegal => "hr_legal",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "engineering" | "eng" | "dev" | "tech" => Some(Self::Engineering),
            "finance" | "fin" | "accounting" => Some(Self::Finance),
            "sales" | "growth" | "bizdev" => Some(Self::Sales),
            "hr" | "legal" | "hr_legal" | "hr-legal" | "hr/legal" => Some(Self::HrLegal),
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
        (Department::Engineering, MoveKind::Special) => {
            // Hotfix Firewall deployment strike + temporary barrier spawn
            MoveSpec {
                kind,
                startup_frames: 6,
                active_frames: 6,
                recovery_frames: 12,
                forward_offset: 28.0,
                vertical_offset: -86.0,
                box_w: 54.0,
                box_h: 82.0,
                damage: 65.0,
                chip_damage: 10.0,
                hitstun_frames: 18,
                blockstun_frames: 12,
                hitstop_frames: 7,
                knockback: Vec2::new(280.0, -150.0),
                is_heavy: true,
                unblockable_grab: false,
                knockdown: false,
            }
        }
        (Department::Finance, MoveKind::Special) => {
            // Forensic Audit: close-range golden ledger overhead smash (no ranged projectile!)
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
        (Department::Sales, MoveKind::Special) => {
            // "Close the Deal" lunging command grab -> slams opponent onto nearest KPI card/table!
            MoveSpec {
                kind,
                startup_frames: 7,
                active_frames: 7,
                recovery_frames: 18,
                forward_offset: 18.0,
                vertical_offset: -78.0,
                box_w: 66.0,
                box_h: 58.0,
                damage: 125.0,
                chip_damage: 0.0,
                hitstun_frames: 28,
                blockstun_frames: 0,
                hitstop_frames: 11,
                knockback: Vec2::new(310.0, -320.0),
                is_heavy: true,
                unblockable_grab: true,
                knockdown: true,
            }
        }
        (Department::HrLegal, MoveKind::Special) => {
            // "Cease & Desist" close-range crimson gavel slam (neutral grounded Special enters Policy Freeze parry)
            MoveSpec {
                kind,
                startup_frames: 8,
                active_frames: 6,
                recovery_frames: 15,
                forward_offset: 20.0,
                vertical_offset: -84.0,
                box_w: 76.0,
                box_h: 72.0,
                damage: 104.0,
                chip_damage: 16.0,
                hitstun_frames: 23,
                blockstun_frames: 14,
                hitstop_frames: 9,
                knockback: Vec2::new(345.0, -225.0),
                is_heavy: true,
                unblockable_grab: false,
                knockdown: true,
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
    ParryStance {
        frames_left: u16,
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
            FighterStatus::ChargingThrow { frames, .. } => Some(throw_power_for_frames(frames)),
            _ => None,
        }
    }

    /// Current throw aim (unit vector, screen space) while charging a throw.
    pub fn throw_aim(&self) -> Option<Vec2> {
        match self.status {
            FighterStatus::ChargingThrow { aim, .. } => Some(aim),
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
            FighterStatus::Knockdown { .. } | FighterStatus::Ko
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
        {
            if !hit_connected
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
        }
        None
    }

    pub fn pose(&self, holding_back: bool) -> Pose {
        match self.status {
            FighterStatus::Ko | FighterStatus::Knockdown { .. } => Pose::Ko,
            FighterStatus::Hitstun { .. } => Pose::Hit,
            FighterStatus::Blockstun { .. } | FighterStatus::ParryStance { .. } => Pose::Block,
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
