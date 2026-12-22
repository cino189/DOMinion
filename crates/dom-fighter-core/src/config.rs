use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("invalid mapping configuration JSON: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectRole {
    Platform,
    ProjectileAmmo,
    HazardProp,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchRule {
    #[serde(default, alias = "host_glob")]
    pub host_glob: Option<String>,
    #[serde(default, alias = "path_prefix")]
    pub path_prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArenaRule {
    #[serde(default = "default_floor_selector", alias = "floor_selector")]
    pub floor_selector: String,
    #[serde(default = "default_true", alias = "lock_scroll")]
    pub lock_scroll: bool,
    #[serde(default = "default_overlay_z", alias = "overlay_z_index")]
    pub overlay_z_index: u32,
}

fn default_floor_selector() -> String {
    "main, [role='main'], body".to_string()
}

const fn default_true() -> bool {
    true
}

const fn default_overlay_z() -> u32 {
    2_147_483_000
}

const fn default_mass() -> f32 {
    1.0
}

impl Default for ArenaRule {
    fn default() -> Self {
        Self {
            floor_selector: default_floor_selector(),
            lock_scroll: true,
            overlay_z_index: default_overlay_z(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicsRule {
    #[serde(default)]
    pub solid: bool,
    #[serde(default, alias = "one_way_top")]
    pub one_way_top: bool,
    #[serde(default)]
    pub destructible: bool,
    #[serde(default = "default_true", alias = "melee_only")]
    pub melee_only: bool,
    #[serde(default = "default_true", alias = "drop_contents_on_break")]
    pub drop_contents_on_break: bool,
    #[serde(default, alias = "detach_on_grab")]
    pub detach_on_grab: bool,
    #[serde(default = "default_mass")]
    pub mass: f32,
    #[serde(default)]
    pub hp: Option<f32>,
    #[serde(default, alias = "shatter_on_break")]
    pub shatter_on_break: bool,
}

impl Default for PhysicsRule {
    fn default() -> Self {
        Self {
            solid: true,
            one_way_top: true,
            destructible: false,
            melee_only: true,
            drop_contents_on_break: true,
            detach_on_grab: false,
            mass: 1.0,
            hp: None,
            shatter_on_break: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnLandRule {
    #[serde(default)]
    pub dust: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnHeavyHitRule {
    #[serde(default, alias = "screen_shake")]
    pub screen_shake: f32,
    #[serde(default, alias = "hp_damage")]
    pub hp_damage: f32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnGrabRule {
    #[serde(default)]
    pub action: String,
    #[serde(default, alias = "character_affinity")]
    pub character_affinity: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnThrowRule {
    #[serde(default = "default_throw_damage")]
    pub damage: f32,
    #[serde(default = "default_throw_knockback")]
    pub knockback: f32,
    #[serde(default = "default_true")]
    pub spin: bool,
}

const fn default_throw_damage() -> f32 {
    18.0
}

const fn default_throw_knockback() -> f32 {
    380.0
}

impl Default for OnThrowRule {
    fn default() -> Self {
        Self {
            damage: default_throw_damage(),
            knockback: default_throw_knockback(),
            spin: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnSmashRule {
    #[serde(default, alias = "spawn_fragments")]
    pub spawn_fragments: u32,
    #[serde(default, alias = "stun_ms")]
    pub stun_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectEffectKind {
    /// Area-of-effect blast: damages and launches nearby fighters and dislodges nearby props.
    Explode,
    /// Freezes hit fighter(s) solid in ice until timeout or next hit.
    Freeze,
    /// Sets hit fighter(s) on fire (periodic burn damage-over-time).
    Fire,
    /// Inverts gravity on hit fighter(s) so they float upward.
    InvertGravity,
    /// Slows walk, dash, and jump speed on hit fighter(s).
    Slow,
    /// Poisons hit fighter(s) (periodic toxin damage-over-time).
    Poison,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectEffect {
    pub kind: ObjectEffectKind,
    /// Duration in seconds for status effects (`freeze`, `fire`, `invert_gravity`, `slow`, `poison`).
    #[serde(default, alias = "duration_secs")]
    pub duration_secs: Option<f32>,
    /// Blast/splash radius in pixels (primarily for `explode`; optional AoE for others when smashed).
    #[serde(default)]
    pub radius: Option<f32>,
    /// Damage for `explode` blasts, or damage-per-second for `fire`/`poison`.
    #[serde(default)]
    pub damage: Option<f32>,
    /// Trigger when a destructible object is smashed by melee attacks (default: true).
    #[serde(default = "default_true", alias = "on_smash")]
    pub on_smash: bool,
    /// Trigger when thrown as a projectile (default: true).
    #[serde(default = "default_true", alias = "on_throw")]
    pub on_throw: bool,
    /// Trigger when swung as a melee bar/spear (default: true).
    #[serde(default = "default_true", alias = "on_melee_hit")]
    pub on_melee_hit: bool,
}

impl ObjectEffect {
    pub fn effective_duration_secs(&self) -> f32 {
        self.duration_secs
            .unwrap_or(match self.kind {
                ObjectEffectKind::Explode => 0.0,
                ObjectEffectKind::Freeze => 2.2,
                ObjectEffectKind::Fire => 4.0,
                ObjectEffectKind::InvertGravity => 3.0,
                ObjectEffectKind::Slow => 4.0,
                ObjectEffectKind::Poison => 5.0,
            })
            .clamp(0.0, 15.0)
    }

    pub fn effective_duration_frames(&self) -> u16 {
        (self.effective_duration_secs() * 60.0)
            .round()
            .clamp(0.0, 900.0) as u16
    }

    pub fn effective_radius(&self) -> f32 {
        self.radius
            .unwrap_or(match self.kind {
                ObjectEffectKind::Explode => 145.0,
                _ => 115.0,
            })
            .clamp(24.0, 420.0)
    }

    pub fn effective_damage(&self) -> f32 {
        self.damage
            .unwrap_or(match self.kind {
                ObjectEffectKind::Explode => 50.0,
                ObjectEffectKind::Fire => 16.0,
                ObjectEffectKind::Poison => 12.0,
                _ => 0.0,
            })
            .max(0.0)
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionRules {
    #[serde(default, alias = "on_land")]
    pub on_land: Option<OnLandRule>,
    #[serde(default, alias = "on_heavy_hit")]
    pub on_heavy_hit: Option<OnHeavyHitRule>,
    #[serde(default, alias = "on_grab")]
    pub on_grab: Option<OnGrabRule>,
    #[serde(default, alias = "on_throw")]
    pub on_throw: Option<OnThrowRule>,
    #[serde(default, alias = "on_smash")]
    pub on_smash: Option<OnSmashRule>,
    #[serde(default)]
    pub effect: Option<ObjectEffect>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementMapping {
    pub id: String,
    pub selector: String,
    pub role: ObjectRole,
    #[serde(default)]
    pub physics: PhysicsRule,
    #[serde(default)]
    pub interactions: InteractionRules,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappingConfig {
    #[serde(default, rename = "match")]
    pub match_rule: MatchRule,
    #[serde(default)]
    pub arena: ArenaRule,
    pub mappings: Vec<ElementMapping>,
}

impl MappingConfig {
    pub fn from_json_str(json: &str) -> Result<Self, ConfigError> {
        Ok(serde_json::from_str(json)?)
    }

    pub fn to_json_pretty(&self) -> Result<String, ConfigError> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Graceful default heuristic mapping (`table`, `svg rect`, `.card`, `button`, `header`)
    /// used whenever a page does not have a site-specific configuration file.
    pub fn default_heuristic() -> Self {
        Self {
            match_rule: MatchRule {
                host_glob: Some("*".to_string()),
                path_prefix: Some("/".to_string()),
            },
            arena: ArenaRule::default(),
            mappings: vec![
                ElementMapping {
                    id: "headers".to_string(),
                    selector: "header, nav, [role='banner']".to_string(),
                    role: ObjectRole::Platform,
                    physics: PhysicsRule {
                        solid: true,
                        one_way_top: true,
                        destructible: false,
                        melee_only: true,
                        drop_contents_on_break: true,
                        detach_on_grab: false,
                        mass: 5.0,
                        hp: None,
                        shatter_on_break: false,
                    },
                    interactions: InteractionRules {
                        on_land: Some(OnLandRule { dust: true }),
                        on_heavy_hit: Some(OnHeavyHitRule {
                            screen_shake: 4.0,
                            hp_damage: 0.0,
                        }),
                        ..Default::default()
                    },
                },
                ElementMapping {
                    id: "kpi-cards".to_string(),
                    selector: ".kpi-card, .card, [class*='card'], [class*='Card'], [data-testid*='metric'], [data-testid*='card'], article, section > div[class*='panel']".to_string(),
                    role: ObjectRole::Platform,
                    physics: PhysicsRule {
                        solid: true,
                        one_way_top: true,
                        destructible: false,
                        melee_only: true,
                        drop_contents_on_break: false,
                        detach_on_grab: true,
                        mass: 2.0,
                        hp: None,
                        shatter_on_break: false,
                    },
                    interactions: InteractionRules {
                        on_land: Some(OnLandRule { dust: true }),
                        on_heavy_hit: Some(OnHeavyHitRule {
                            screen_shake: 6.0,
                            hp_damage: 15.0,
                        }),
                        on_throw: Some(OnThrowRule {
                            damage: 24.0,
                            knockback: 450.0,
                            spin: true,
                        }),
                        ..Default::default()
                    },
                },
                ElementMapping {
                    id: "histogram-bars".to_string(),
                    selector: "svg .bar, svg rect, .chart rect, .histogram-bar, [data-role='bar']".to_string(),
                    role: ObjectRole::ProjectileAmmo,
                    physics: PhysicsRule {
                        solid: false,
                        one_way_top: false,
                        destructible: false,
                        melee_only: true,
                        drop_contents_on_break: false,
                        detach_on_grab: true,
                        mass: 1.2,
                        hp: Some(40.0),
                        shatter_on_break: false,
                    },
                    interactions: InteractionRules {
                        on_grab: Some(OnGrabRule {
                            action: "pull_bar".to_string(),
                            character_affinity: vec![
                                "finance".to_string(),
                                "engineering".to_string(),
                            ],
                        }),
                        on_throw: Some(OnThrowRule {
                            damage: 22.0,
                            knockback: 420.0,
                            spin: true,
                        }),
                        ..Default::default()
                    },
                },
                ElementMapping {
                    id: "buttons".to_string(),
                    selector: "button, [role='button'], a.btn, .button".to_string(),
                    role: ObjectRole::ProjectileAmmo,
                    physics: PhysicsRule {
                        solid: false,
                        one_way_top: false,
                        destructible: false,
                        melee_only: true,
                        drop_contents_on_break: false,
                        detach_on_grab: true,
                        mass: 0.8,
                        hp: Some(30.0),
                        shatter_on_break: false,
                    },
                    interactions: InteractionRules {
                        on_grab: Some(OnGrabRule {
                            action: "rip_button".to_string(),
                            character_affinity: vec!["sales".to_string(), "hr_legal".to_string()],
                        }),
                        on_throw: Some(OnThrowRule {
                            damage: 16.0,
                            knockback: 340.0,
                            spin: true,
                        }),
                        ..Default::default()
                    },
                },
                ElementMapping {
                    id: "data-tables".to_string(),
                    selector: "table, [role='table'], [role='grid']".to_string(),
                    role: ObjectRole::HazardProp,
                    physics: PhysicsRule {
                        solid: true,
                        one_way_top: true,
                        destructible: true,
                        melee_only: true,
                        drop_contents_on_break: true,
                        detach_on_grab: false,
                        mass: 4.0,
                        hp: Some(120.0),
                        shatter_on_break: true,
                    },
                    interactions: InteractionRules {
                        on_land: Some(OnLandRule { dust: true }),
                        on_heavy_hit: Some(OnHeavyHitRule {
                            screen_shake: 8.0,
                            hp_damage: 35.0,
                        }),
                        on_smash: Some(OnSmashRule {
                            spawn_fragments: 8,
                            stun_ms: 250,
                        }),
                        ..Default::default()
                    },
                },
            ],
        }
    }
}
