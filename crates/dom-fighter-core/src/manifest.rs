use crate::config::{ElementMapping, InteractionRules, ObjectRole, PhysicsRule};
use crate::math::Rect;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StageSource {
    SnapshotBundle { bundle_dir: String },
    LiveDom { origin_url: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectPhysics {
    pub solid: bool,
    pub one_way_top: bool,
    pub destructible: bool,
    pub hp: f32,
    pub max_hp: f32,
    pub mass: f32,
    pub detach_on_grab: bool,
    pub shatter_on_break: bool,
}

impl From<&PhysicsRule> for ObjectPhysics {
    fn from(rule: &PhysicsRule) -> Self {
        let max_hp = rule.hp.unwrap_or(if rule.destructible { 100.0 } else { 9999.0 });
        Self {
            solid: rule.solid,
            one_way_top: rule.one_way_top,
            destructible: rule.destructible || rule.hp.is_some(),
            hp: max_hp,
            max_hp,
            mass: rule.mass.max(0.2),
            detach_on_grab: rule.detach_on_grab,
            shatter_on_break: rule.shatter_on_break,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectInteractions {
    pub dust_on_land: bool,
    pub heavy_hit_shake: f32,
    pub heavy_hit_hp_damage: f32,
    pub grab_action: String,
    pub character_affinity: Vec<String>,
    pub throw_damage: f32,
    pub throw_knockback: f32,
    pub throw_spin: bool,
    pub smash_fragments: u32,
    pub smash_stun_ms: u32,
}

impl From<&InteractionRules> for ObjectInteractions {
    fn from(rules: &InteractionRules) -> Self {
        let dust_on_land = rules.on_land.as_ref().map(|r| r.dust).unwrap_or(true);
        let (heavy_hit_shake, heavy_hit_hp_damage) = rules
            .on_heavy_hit
            .as_ref()
            .map(|r| (r.screen_shake, r.hp_damage))
            .unwrap_or((4.0, 25.0));
        let (grab_action, character_affinity) = rules
            .on_grab
            .as_ref()
            .map(|r| (r.action.clone(), r.character_affinity.clone()))
            .unwrap_or_else(|| ("grab_prop".to_string(), Vec::new()));
        let (throw_damage, throw_knockback, throw_spin) = rules
            .on_throw
            .as_ref()
            .map(|r| (r.damage, r.knockback, r.spin))
            .unwrap_or((20.0, 400.0, true));
        let (smash_fragments, smash_stun_ms) = rules
            .on_smash
            .as_ref()
            .map(|r| (r.spawn_fragments, r.stun_ms))
            .unwrap_or((6, 200));

        Self {
            dust_on_land,
            heavy_hit_shake,
            heavy_hit_hp_damage: if heavy_hit_hp_damage > 0.0 {
                heavy_hit_hp_damage
            } else {
                25.0
            },
            grab_action,
            character_affinity,
            throw_damage,
            throw_knockback,
            throw_spin,
            smash_fragments,
            smash_stun_ms,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArenaObject {
    pub id: u32,
    pub mapping_id: String,
    pub role: ObjectRole,
    pub rect: Rect,
    #[serde(default)]
    pub sprite_path: Option<String>,
    #[serde(default)]
    pub dom_selector_ref: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    pub physics: ObjectPhysics,
    pub interactions: ObjectInteractions,
}

impl ArenaObject {
    pub fn from_mapping(
        id: u32,
        mapping: &ElementMapping,
        rect: Rect,
        sprite_path: Option<String>,
        dom_selector_ref: Option<String>,
        label: Option<String>,
    ) -> Self {
        Self {
            id,
            mapping_id: mapping.id.clone(),
            role: mapping.role,
            rect,
            sprite_path,
            dom_selector_ref,
            label,
            physics: ObjectPhysics::from(&mapping.physics),
            interactions: ObjectInteractions::from(&mapping.interactions),
        }
    }

    /// Returns true if this DOM element is a histogram/chart bar (or elongated UI bar)
    /// that can be wielded as a melee bat when uprooted and hurled like a spear.
    pub fn is_melee_bar(&self) -> bool {
        if self.interactions.grab_action.eq_ignore_ascii_case("pull_bar")
            || self.mapping_id.to_ascii_lowercase().contains("bar")
        {
            return true;
        }
        let w = self.rect.w.max(1.0);
        let h = self.rect.h.max(1.0);
        // Tall vertical bars or long slender horizontal bars act as melee bats
        (h / w >= 1.85 && w <= 64.0) || (w / h >= 3.6 && h <= 42.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageManifest {
    pub title: String,
    pub source_url: String,
    pub viewport_width: f32,
    pub viewport_height: f32,
    #[serde(default = "default_dpr")]
    pub device_pixel_ratio: f32,
    pub floor_y: f32,
    pub background_path: String,
    pub objects: Vec<ArenaObject>,
}

const fn default_dpr() -> f32 {
    1.0
}

impl StageManifest {
    /// Reference maximum logical arena dimensions so gameplay physics (fighter size,
    /// walk/jump speed, and attack reach) stay consistent whether a page was captured
    /// at 1280x720 or in a maximized 4K browser window (e.g., 3072x1610 CSS px).
    pub const MAX_GAMEPLAY_WIDTH: f32 = 1366.0;
    pub const MAX_GAMEPLAY_HEIGHT: f32 = 820.0;

    pub fn from_json_str(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Uniformly scales oversized viewport & DOM rect coordinates into the reference
    /// arcade coordinate space while leaving high-DPI background/sprite textures untouched,
    /// and ensures card/panel-sized UI elements provide one-way top platform ledges.
    pub fn normalized_for_gameplay(mut self) -> Self {
        let vw = self.viewport_width.max(320.0);
        let vh = self.viewport_height.max(240.0);
        let scale = (Self::MAX_GAMEPLAY_WIDTH / vw)
            .min(Self::MAX_GAMEPLAY_HEIGHT / vh)
            .min(1.0);

        if scale < 0.999 {
            self.viewport_width = vw * scale;
            self.viewport_height = vh * scale;
            self.floor_y *= scale;
            for obj in &mut self.objects {
                obj.rect = Rect::new(
                    obj.rect.x * scale,
                    obj.rect.y * scale,
                    obj.rect.w * scale,
                    obj.rect.h * scale,
                );
            }
        }

        let eff_floor = self
            .floor_y
            .clamp(self.viewport_height * 0.45, self.viewport_height - 16.0);
        for obj in &mut self.objects {
            // Safety guardrail: oversized chart/layout panels can act as platform ledges
            // or destructible tables, never as single detachable hand-props!
            let is_oversized_panel = (obj.rect.w > 260.0 && obj.rect.h > 140.0)
                || obj.rect.w > self.viewport_width * 0.30;
            if is_oversized_panel && !obj.is_melee_bar() {
                obj.physics.detach_on_grab = false;
                if obj.role == ObjectRole::ProjectileAmmo {
                    obj.role = ObjectRole::Platform;
                }
            }

            // Card/tile-sized UI elements (e.g., clickable module cards matched by `button`)
            // act as jumpable one-way platforms while intact, even if also grabbable/throwable.
            let is_card_sized = !obj.is_melee_bar()
                && obj.rect.w >= 72.0
                && obj.rect.h >= 44.0
                && obj.rect.y >= 48.0
                && obj.rect.y <= eff_floor - 36.0;
            if is_card_sized && !obj.physics.solid {
                obj.physics.solid = true;
                obj.physics.one_way_top = true;
            }
        }

        self
    }
}
