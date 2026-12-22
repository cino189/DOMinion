use crate::config::{ElementMapping, InteractionRules, ObjectEffect, ObjectRole, PhysicsRule};
use crate::math::Rect;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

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
    #[serde(default = "default_true")]
    pub melee_only: bool,
    #[serde(default = "default_true")]
    pub drop_contents_on_break: bool,
    pub hp: f32,
    pub max_hp: f32,
    pub mass: f32,
    pub detach_on_grab: bool,
    pub shatter_on_break: bool,
}

const fn default_true() -> bool {
    true
}

impl From<&PhysicsRule> for ObjectPhysics {
    fn from(rule: &PhysicsRule) -> Self {
        let max_hp = rule
            .hp
            .unwrap_or(if rule.destructible { 100.0 } else { 9999.0 });
        Self {
            solid: rule.solid,
            one_way_top: rule.one_way_top,
            destructible: rule.destructible || rule.hp.is_some(),
            melee_only: rule.melee_only,
            drop_contents_on_break: rule.drop_contents_on_break,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<ObjectEffect>,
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
            effect: rules.effect.clone(),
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprite_source_id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sprite_uv: Option<Rect>,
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
            parent_id: None,
            sprite_source_id: None,
            sprite_uv: None,
            dom_selector_ref,
            label,
            physics: ObjectPhysics::from(&mapping.physics),
            interactions: ObjectInteractions::from(&mapping.interactions),
        }
    }

    /// Creates a throwable child object (e.g. a table cell, editable text box, or in-table chip)
    /// held inside a destructible parent container until the parent is smashed by melee attacks.
    pub fn contained_cell(
        id: u32,
        parent_id: u32,
        rect: Rect,
        sprite_source_id: u32,
        sprite_uv: Rect,
        dom_selector_ref: Option<String>,
        label: Option<String>,
    ) -> Self {
        Self {
            id,
            mapping_id: "table-cells".to_string(),
            role: ObjectRole::ProjectileAmmo,
            rect,
            sprite_path: None,
            parent_id: Some(parent_id),
            sprite_source_id: Some(sprite_source_id),
            sprite_uv: Some(sprite_uv),
            dom_selector_ref,
            label,
            physics: ObjectPhysics {
                solid: false,
                one_way_top: false,
                destructible: false,
                melee_only: true,
                drop_contents_on_break: false,
                hp: 9999.0,
                max_hp: 9999.0,
                mass: 0.85,
                detach_on_grab: true,
                shatter_on_break: false,
            },
            interactions: ObjectInteractions {
                dust_on_land: true,
                heavy_hit_shake: 4.0,
                heavy_hit_hp_damage: 25.0,
                grab_action: "rip_cell".to_string(),
                character_affinity: Vec::new(),
                throw_damage: 18.0,
                throw_knockback: 360.0,
                throw_spin: true,
                smash_fragments: 6,
                smash_stun_ms: 200,
                effect: None,
            },
        }
    }

    /// Creates a throwable shard of a smashed picture (an icon, figure, or tile of a photo),
    /// UV-mapped onto the image sprite and held inside it until the image breaks.
    pub fn image_piece(
        id: u32,
        parent_id: u32,
        rect: Rect,
        sprite_uv: Rect,
        piece_index: usize,
    ) -> Self {
        let mut piece = Self::contained_cell(
            id,
            parent_id,
            rect,
            parent_id,
            sprite_uv,
            Some(format!(
                "img[data-dom-fighter-id=\"{parent_id}\"] > piece[data-piece-index=\"{piece_index}\"]"
            )),
            None,
        );
        piece.mapping_id = "image-pieces".to_string();
        piece.interactions.grab_action = "rip_piece".to_string();
        piece.physics.mass = 1.0;
        piece
    }

    /// True for a destructible `<img>`/`<picture>` (or an image mapping), which breaks into
    /// pieces cut from its own pixels instead of table cells.
    pub fn is_image_container(&self) -> bool {
        if !self.is_destructible_container() || !self.physics.drop_contents_on_break {
            return false;
        }
        let tag = self
            .dom_selector_ref
            .as_deref()
            .map(|r| {
                r.split(['.', '[', ' ', '>', ':', '#'])
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        tag == "img" || tag == "picture" || self.mapping_id.to_ascii_lowercase().contains("image")
    }

    pub fn is_destructible_container(&self) -> bool {
        self.parent_id.is_none()
            && (self.role == ObjectRole::HazardProp
                || (self.physics.destructible && self.role != ObjectRole::ProjectileAmmo))
    }

    /// Returns true if this DOM element is a histogram/chart bar (or elongated UI bar)
    /// that can be wielded as a melee bat when uprooted and hurled like a spear.
    pub fn is_melee_bar(&self) -> bool {
        if self
            .interactions
            .grab_action
            .eq_ignore_ascii_case("pull_bar")
            || self.mapping_id.to_ascii_lowercase().contains("bar")
        {
            return true;
        }
        if self.parent_id.is_some()
            || self
                .interactions
                .grab_action
                .to_ascii_lowercase()
                .starts_with("rip_")
            || self.mapping_id.to_ascii_lowercase().contains("cell")
            || self.mapping_id.to_ascii_lowercase().contains("button")
            || self.mapping_id.to_ascii_lowercase().contains("control")
        {
            return false;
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

        // Associate standalone interactive items (buttons, cells, badges) whose centers lie
        // inside a destructible container (e.g. a data table) so smashing the container drops them.
        let containers: Vec<(u32, Rect, f32)> = self
            .objects
            .iter()
            .filter(|o| o.is_destructible_container() && o.physics.drop_contents_on_break)
            .map(|o| (o.id, o.rect, o.rect.w * o.rect.h))
            .collect();
        let container_ids: Vec<u32> = containers.iter().map(|c| c.0).collect();

        for obj in &mut self.objects {
            if let Some(pid) = obj.parent_id
                && !container_ids.contains(&pid)
            {
                obj.parent_id = None;
            }
            if obj.parent_id.is_none()
                && !obj.is_destructible_container()
                && !obj.is_melee_bar()
                && (obj.role == ObjectRole::ProjectileAmmo || obj.physics.detach_on_grab)
            {
                let obj_area = obj.rect.w * obj.rect.h;
                let center = obj.rect.center();
                let enclosing = containers
                    .iter()
                    .filter(|&&(cid, crect, carea)| {
                        cid != obj.id && crect.contains(center) && obj_area < carea * 0.65
                    })
                    .min_by(|a, b| a.2.total_cmp(&b.2))
                    .map(|c| c.0);
                if let Some(pid) = enclosing {
                    obj.parent_id = Some(pid);
                }
            }
        }

        self.inherit_parent_effects();

        let eff_floor = self
            .floor_y
            .clamp(self.viewport_height * 0.45, self.viewport_height - 16.0);
        for obj in &mut self.objects {
            if obj.parent_id.is_some() {
                // Contained children stay non-solid throwable props locked inside their parent
                // until the parent breaks and drops them onto the floor.
                obj.role = ObjectRole::ProjectileAmmo;
                obj.physics.solid = false;
                obj.physics.one_way_top = false;
                obj.physics.detach_on_grab = true;
                continue;
            }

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

    /// Gives objects without an effect of their own the effect of their nearest ancestor that has
    /// one, so e.g. the pieces of an exploding copier explode too.
    fn inherit_parent_effects(&mut self) {
        let by_id: HashMap<u32, (Option<u32>, Option<ObjectEffect>)> = self
            .objects
            .iter()
            .map(|o| (o.id, (o.parent_id, o.interactions.effect.clone())))
            .collect();
        for obj in &mut self.objects {
            let mut parent = obj.parent_id;
            // Bounded, in case a malformed manifest has a parent cycle.
            for _ in 0..by_id.len() {
                if obj.interactions.effect.is_some() {
                    break;
                }
                let Some((next, effect)) = parent.and_then(|id| by_id.get(&id)) else {
                    break;
                };
                obj.interactions.effect = effect.clone();
                parent = *next;
            }
        }
    }

    /// Ensures every destructible container (`table`, `[role='grid']`, etc.) with
    /// `drop_contents_on_break` has throwable child objects to drop when smashed.
    ///
    /// When DOM capture already extracted the table's cells or text boxes, this is a no-op for
    /// that container. When loading an older stage bundle or a `<canvas>`/virtualized grid whose
    /// DOM had no individual cell nodes, this detects cell/text-box regions directly from the
    /// container's RGBA sprite texture and registers them as UV-mapped child `ArenaObject`s.
    pub fn populate_missing_container_cells<'a, F>(&mut self, mut sprite_rgba: F) -> usize
    where
        F: FnMut(u32) -> Option<(&'a [u8], u32, u32)>,
    {
        const MAX_CELLS_PER_CONTAINER: usize = 28;
        const MAX_PIECES_PER_IMAGE: usize = 16;

        let mut next_id = self
            .objects
            .iter()
            .map(|o| o.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);

        let containers: Vec<(u32, Rect)> = self
            .objects
            .iter()
            .filter(|o| o.is_destructible_container() && o.physics.drop_contents_on_break)
            .map(|o| (o.id, o.rect))
            .collect();

        let image_containers: Vec<u32> = self
            .objects
            .iter()
            .filter(|o| o.is_image_container())
            .map(|o| o.id)
            .collect();

        let mut synthesized = Vec::new();
        for &(cid, crect) in &containers {
            let existing_children: Vec<&ArenaObject> = self
                .objects
                .iter()
                .filter(|o| {
                    o.id != cid
                        && (o.parent_id == Some(cid)
                            || (!o.is_destructible_container()
                                && crect.contains(o.rect.center())
                                && (o.rect.w * o.rect.h) < (crect.w * crect.h * 0.65)))
                })
                .collect();

            // Skip bitmap synthesis if DOM capture already populated body cells inside this table.
            let body_top = crect.y + crect.h * 0.22;
            let body_bot = crect.bottom() - crect.h * 0.12;
            let has_dom_body_cells = existing_children
                .iter()
                .filter(|o| {
                    o.mapping_id == "table-cells"
                        || (o.parent_id == Some(cid)
                            && o.rect.center().y >= body_top
                            && o.rect.center().y <= body_bot)
                })
                .count()
                >= 2;
            if has_dom_body_cells {
                continue;
            }

            let Some((rgba, img_w, img_h)) = sprite_rgba(cid) else {
                continue;
            };

            let mut excluded_rects: Vec<Rect> = existing_children.iter().map(|o| o.rect).collect();
            // Also exclude lower overlapping sibling tables if an unclipped scroll table bled downward
            for &(other_id, other_rect) in &containers {
                if other_id != cid && other_rect.y > crect.y + 24.0 && crect.intersects(other_rect)
                {
                    excluded_rects.push(other_rect);
                }
            }

            if image_containers.contains(&cid) {
                // Pictures and illustrations have no cells: split them into their visible shapes
                // (icons, badges, figures), or into tiles when nothing stands out.
                let pieces = detect_image_pieces_from_rgba(
                    rgba,
                    img_w,
                    img_h,
                    crect,
                    &excluded_rects,
                    MAX_PIECES_PER_IMAGE,
                );
                for (piece_idx, (piece_rect, uv_rect)) in pieces.into_iter().enumerate() {
                    let id = next_id;
                    next_id = next_id.saturating_add(1);
                    synthesized.push(ArenaObject::image_piece(
                        id,
                        cid,
                        piece_rect,
                        uv_rect,
                        piece_idx + 1,
                    ));
                }
                continue;
            }

            let detected = detect_table_cells_from_rgba(
                rgba,
                img_w,
                img_h,
                crect,
                &excluded_rects,
                MAX_CELLS_PER_CONTAINER,
            );
            for (cell_idx, (cell_rect, uv_rect)) in detected.into_iter().enumerate() {
                let id = next_id;
                next_id = next_id.saturating_add(1);
                synthesized.push(ArenaObject::contained_cell(
                    id,
                    cid,
                    cell_rect,
                    cid,
                    uv_rect,
                    Some(format!(
                        "table[data-dom-fighter-id=\"{cid}\"] > cell[data-cell-index=\"{}\"]",
                        cell_idx + 1
                    )),
                    None,
                ));
            }
        }

        let added = synthesized.len();
        self.objects.extend(synthesized);
        added
    }
}

/// Detects individual table cells / text boxes from a cropped table RGBA sprite by locating
/// horizontal text/control rows (using per-scanline median background estimation so full-width
/// divider lines act as natural separators) and splitting columns across inter-column padding.
pub fn detect_table_cells_from_rgba(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    table_rect: Rect,
    excluded_rects: &[Rect],
    max_cells: usize,
) -> Vec<(Rect, Rect)> {
    let expected_bytes = (img_w as usize)
        .saturating_mul(img_h as usize)
        .saturating_mul(4);
    if max_cells == 0
        || img_w < 48
        || img_h < 24
        || rgba.len() < expected_bytes
        || table_rect.w < 40.0
        || table_rect.h < 20.0
    {
        return Vec::new();
    }

    let scale_x = (img_w as f32 / table_rect.w).max(0.25);
    let scale_y = (img_h as f32 / table_rect.h).max(0.25);

    let margin_x = ((3.0 * scale_x).round() as u32).clamp(2, img_w / 8);
    let margin_y = ((3.0 * scale_y).round() as u32).clamp(2, img_h / 8);
    let x0 = margin_x;
    let x1 = img_w - margin_x;
    let y0 = margin_y;
    let y1 = img_h - margin_y;
    if x1 <= x0 + 16 || y1 <= y0 + 10 {
        return Vec::new();
    }

    let px_at = |x: u32, y: u32| -> [u8; 4] {
        let off = ((y as usize) * (img_w as usize) + (x as usize)) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    };

    // 1. Estimate per-scanline background RGB (median of 17 horizontal samples) and count foreground pixels
    let mut row_bg = vec![[0u8; 3]; img_h as usize];
    let mut row_fg = vec![0u32; img_h as usize];
    let span_w = x1 - x0;

    for y in y0..y1 {
        let mut rs = [0u8; 17];
        let mut gs = [0u8; 17];
        let mut bs = [0u8; 17];
        for i in 0..17u32 {
            let sx = x0 + ((span_w - 1) * i) / 16;
            let p = px_at(sx, y);
            rs[i as usize] = p[0];
            gs[i as usize] = p[1];
            bs[i as usize] = p[2];
        }
        rs.sort_unstable();
        gs.sort_unstable();
        bs.sort_unstable();
        let bg = [rs[8], gs[8], bs[8]];
        row_bg[y as usize] = bg;

        let mut fg = 0u32;
        for x in x0..x1 {
            let p = px_at(x, y);
            if p[3] >= 80 {
                let diff = (p[0] as i32 - bg[0] as i32).abs()
                    + (p[1] as i32 - bg[1] as i32).abs()
                    + (p[2] as i32 - bg[2] as i32).abs();
                if diff >= 46 {
                    fg += 1;
                }
            }
        }
        // Full-width border lines or solid banners (>72% foreground) act as row separators, not text
        if fg <= (span_w * 72) / 100 {
            row_fg[y as usize] = fg;
        }
    }

    // 2. Group active scanlines into horizontal text/input row bands
    let min_row_fg = ((3.0 * scale_x).round() as u32).max(3);
    let max_row_gap = ((2.0 * scale_y).round() as u32).max(1);
    let min_band_h = ((6.0 * scale_y).round() as u32).max(5);
    let max_band_h = ((38.0 * scale_y).round() as u32).max(28);

    let mut row_bands: Vec<(u32, u32)> = Vec::new();
    let mut y = y0;
    while y < y1 {
        if row_fg[y as usize] >= min_row_fg {
            let start = y;
            let mut last_active = y;
            let mut gap = 0u32;
            y += 1;
            while y < y1 {
                if row_fg[y as usize] >= min_row_fg {
                    last_active = y;
                    gap = 0;
                } else {
                    gap += 1;
                    if gap > max_row_gap {
                        break;
                    }
                }
                y += 1;
            }
            let end = last_active + 1;
            let bh = end - start;
            if bh >= min_band_h && bh <= max_band_h {
                row_bands.push((start, end));
            }
        } else {
            y += 1;
        }
    }

    // 3. Within each row band, split horizontally across inter-column gaps into cell boxes
    let max_col_gap = ((13.0 * scale_x).round() as u32).max(8);
    let pad_x = ((6.0 * scale_x).round() as u32).max(4);
    let pad_y = ((5.0 * scale_y).round() as u32).max(3);
    let min_ink_px_w = ((12.0 * scale_x).round() as u32).max(9);

    let mut candidates: Vec<(Rect, Rect)> = Vec::new();
    let mut col_has_fg = vec![false; img_w as usize];

    for (band_idx, &(ry0, ry1)) in row_bands.iter().enumerate() {
        col_has_fg[x0 as usize..x1 as usize].fill(false);
        for yy in ry0..ry1 {
            let bg = row_bg[yy as usize];
            for xx in x0..x1 {
                if col_has_fg[xx as usize] {
                    continue;
                }
                let p = px_at(xx, yy);
                if p[3] >= 80 {
                    let diff = (p[0] as i32 - bg[0] as i32).abs()
                        + (p[1] as i32 - bg[1] as i32).abs()
                        + (p[2] as i32 - bg[2] as i32).abs();
                    if diff >= 46 {
                        col_has_fg[xx as usize] = true;
                    }
                }
            }
        }

        let mut runs: Vec<(u32, u32)> = Vec::new();
        let mut x = x0;
        while x < x1 {
            if col_has_fg[x as usize] {
                let start = x;
                let mut last_fg = x;
                let mut gap = 0u32;
                x += 1;
                while x < x1 {
                    if col_has_fg[x as usize] {
                        last_fg = x;
                        gap = 0;
                    } else {
                        gap += 1;
                        if gap > max_col_gap {
                            break;
                        }
                    }
                    x += 1;
                }
                let end = last_fg + 1;
                if end - start >= min_ink_px_w {
                    runs.push((start, end));
                }
            } else {
                x += 1;
            }
        }

        let py0_bound = if band_idx > 0 {
            (row_bands[band_idx - 1].1 + ry0) / 2
        } else {
            1
        };
        let py1_bound = if band_idx + 1 < row_bands.len() {
            (ry1 + row_bands[band_idx + 1].0) / 2
        } else {
            img_h - 1
        };
        let py0 = ry0.saturating_sub(pad_y).max(py0_bound);
        let py1 = (ry1 + pad_y).min(py1_bound).max(py0 + 6);

        for (run_idx, &(cx0, cx1)) in runs.iter().enumerate() {
            let left_bound = if run_idx > 0 {
                (runs[run_idx - 1].1 + cx0) / 2
            } else {
                1
            };
            let right_bound = if run_idx + 1 < runs.len() {
                (cx1 + runs[run_idx + 1].0) / 2
            } else {
                img_w - 1
            };
            let px0 = cx0.saturating_sub(pad_x).max(left_bound);
            let px1 = (cx1 + pad_x).min(right_bound);
            if px1 <= px0 + 8 {
                continue;
            }

            let css_w = (px1 - px0) as f32 / scale_x;
            let css_h = (py1 - py0) as f32 / scale_y;
            // Keep cell/textbox-sized items; skip full-width sentence headings
            if css_w < 20.0 || css_h < 13.0 || css_w > 220.0 || css_w > table_rect.w * 0.65 {
                continue;
            }

            let cell_rect = Rect::new(
                table_rect.x + px0 as f32 / scale_x,
                table_rect.y + py0 as f32 / scale_y,
                css_w,
                css_h,
            );
            let overlaps_excluded = excluded_rects.iter().any(|ex| {
                if let Some(inter) = cell_rect.intersection(*ex) {
                    let inter_area = inter.w * inter.h;
                    let cell_area = (cell_rect.w * cell_rect.h).max(1.0);
                    let ex_area = (ex.w * ex.h).max(1.0);
                    inter_area > 0.25 * cell_area.min(ex_area)
                } else {
                    false
                }
            });
            if overlaps_excluded {
                continue;
            }

            let uv_rect = Rect::new(
                px0 as f32 / img_w as f32,
                py0 as f32 / img_h as f32,
                (px1 - px0) as f32 / img_w as f32,
                (py1 - py0) as f32 / img_h as f32,
            );
            candidates.push((cell_rect, uv_rect));
        }
    }

    if candidates.len() > max_cells {
        // Sample evenly across the detected cells so all rows/columns of a large table are represented
        let total = candidates.len();
        let mut sampled = Vec::with_capacity(max_cells);
        for i in 0..max_cells {
            let idx = (i * total) / max_cells;
            sampled.push(candidates[idx]);
        }
        return sampled;
    }

    candidates
}

/// Splits a picture sprite into throwable pieces. Illustrations on a flat backdrop (icon hubs,
/// diagrams, badges) yield one piece per distinct shape found by connected-component analysis
/// against the backdrop color. Photos, or images where no shapes stand out, are cut into a grid
/// of tiles instead, so every image can be smashed into something to throw.
///
/// Returns `(css_rect, uv_rect)` pairs, like [`detect_table_cells_from_rgba`].
pub fn detect_image_pieces_from_rgba(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    image_rect: Rect,
    excluded_rects: &[Rect],
    max_pieces: usize,
) -> Vec<(Rect, Rect)> {
    let expected_bytes = (img_w as usize)
        .saturating_mul(img_h as usize)
        .saturating_mul(4);
    if max_pieces == 0
        || img_w < 16
        || img_h < 16
        || rgba.len() < expected_bytes
        || !(image_rect.w >= 32.0 && image_rect.h >= 24.0)
    {
        return Vec::new();
    }

    let shapes = detect_image_shapes(rgba, img_w, img_h, image_rect, excluded_rects, max_pieces);
    if shapes.len() >= 2 {
        return shapes;
    }
    tile_image_pieces(image_rect, excluded_rects, max_pieces)
}

fn overlaps_any(rect: Rect, others: &[Rect], frac: f32) -> bool {
    others.iter().any(|o| {
        rect.intersection(*o).is_some_and(|inter| {
            let smaller = (rect.w * rect.h).min(o.w * o.h).max(1.0);
            inter.w * inter.h > frac * smaller
        })
    })
}

fn detect_image_shapes(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    image_rect: Rect,
    excluded_rects: &[Rect],
    max_pieces: usize,
) -> Vec<(Rect, Rect)> {
    const FG_DIFF: i32 = 45;
    const MIN_SIDE_CSS: f32 = 18.0;
    const MAX_SIDE_CSS: f32 = 260.0;
    const PAD_CSS: f32 = 3.0;

    let scale_x = img_w as f32 / image_rect.w;
    let scale_y = img_h as f32 / image_rect.h;
    let px_at = |x: u32, y: u32| -> [u8; 4] {
        let off = ((y as usize) * (img_w as usize) + (x as usize)) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    };

    // 1. Backdrop color = per-channel median of the border pixels.
    let mut border: Vec<[u8; 4]> = Vec::with_capacity(2 * (img_w + img_h) as usize);
    for x in 0..img_w {
        border.push(px_at(x, 0));
        border.push(px_at(x, img_h - 1));
    }
    for y in 0..img_h {
        border.push(px_at(0, y));
        border.push(px_at(img_w - 1, y));
    }
    let mut bg = [0u8; 3];
    for (c, slot) in bg.iter_mut().enumerate() {
        let mut ch: Vec<u8> = border.iter().map(|p| p[c]).collect();
        ch.sort_unstable();
        *slot = ch[ch.len() / 2];
    }

    // 2. Coarse foreground grid (~4 CSS px per cell) to merge anti-aliased edges and ignore noise.
    let cell = ((4.0 * scale_x).round() as u32).max(2);
    let gw = (img_w / cell) as usize;
    let gh = (img_h / cell) as usize;
    if gw < 4 || gh < 4 {
        return Vec::new();
    }
    let mut fg = vec![false; gw * gh];
    let min_count = (cell * cell).div_ceil(3);
    for gy in 0..gh {
        for gx in 0..gw {
            let mut count = 0u32;
            for yy in (gy as u32 * cell)..(gy as u32 * cell + cell) {
                for xx in (gx as u32 * cell)..(gx as u32 * cell + cell) {
                    let p = px_at(xx, yy);
                    if p[3] < 80 {
                        continue;
                    }
                    let diff = (p[0] as i32 - bg[0] as i32).abs()
                        + (p[1] as i32 - bg[1] as i32).abs()
                        + (p[2] as i32 - bg[2] as i32).abs();
                    if diff >= FG_DIFF {
                        count += 1;
                    }
                }
            }
            fg[gy * gw + gx] = count >= min_count;
        }
    }

    // A busy picture (photo, screenshot) has no single backdrop: let the caller tile it.
    let fg_cells = fg.iter().filter(|&&f| f).count();
    if fg_cells * 100 > gw * gh * 45 {
        return Vec::new();
    }

    // 3. Connected components (4-neighbour flood fill).
    let mut label = vec![false; gw * gh];
    let mut stack: Vec<usize> = Vec::new();
    let mut candidates: Vec<(Rect, Rect, f32)> = Vec::new();
    for start in 0..gw * gh {
        if !fg[start] || label[start] {
            continue;
        }
        label[start] = true;
        stack.push(start);
        let (mut minx, mut miny, mut maxx, mut maxy) = (gw, gh, 0usize, 0usize);
        let mut count = 0usize;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % gw, i / gw);
            count += 1;
            minx = minx.min(x);
            maxx = maxx.max(x);
            miny = miny.min(y);
            maxy = maxy.max(y);
            let mut visit = |j: usize| {
                if fg[j] && !label[j] {
                    label[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < gw {
                visit(i + 1);
            }
            if y > 0 {
                visit(i - gw);
            }
            if y + 1 < gh {
                visit(i + gw);
            }
        }

        let bw = maxx - minx + 1;
        let bh = maxy - miny + 1;
        let fill = count as f32 / (bw * bh) as f32;
        let css_w = (bw as u32 * cell) as f32 / scale_x;
        let css_h = (bh as u32 * cell) as f32 / scale_y;
        let (short, long) = (css_w.min(css_h), css_w.max(css_h));
        // Keep solid, roughly compact shapes: drop specks, hairlines, rings and whole-image blobs.
        if short < MIN_SIDE_CSS
            || long > MAX_SIDE_CSS
            || css_w > image_rect.w * 0.6
            || css_h > image_rect.h * 0.6
            || long > short * 4.0
            || fill < 0.3
        {
            continue;
        }

        let pad_x = (PAD_CSS * scale_x).round() as u32;
        let pad_y = (PAD_CSS * scale_y).round() as u32;
        let px0 = (minx as u32 * cell).saturating_sub(pad_x);
        let py0 = (miny as u32 * cell).saturating_sub(pad_y);
        let px1 = ((maxx as u32 + 1) * cell + pad_x).min(img_w);
        let py1 = ((maxy as u32 + 1) * cell + pad_y).min(img_h);

        let css_rect = Rect::new(
            image_rect.x + px0 as f32 / scale_x,
            image_rect.y + py0 as f32 / scale_y,
            (px1 - px0) as f32 / scale_x,
            (py1 - py0) as f32 / scale_y,
        );
        let uv_rect = Rect::new(
            px0 as f32 / img_w as f32,
            py0 as f32 / img_h as f32,
            (px1 - px0) as f32 / img_w as f32,
            (py1 - py0) as f32 / img_h as f32,
        );
        candidates.push((css_rect, uv_rect, css_rect.w * css_rect.h));
    }

    // 4. Biggest shapes first; skip ones overlapping a kept piece or an existing object.
    candidates.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut kept: Vec<(Rect, Rect)> = Vec::new();
    for (css_rect, uv_rect, _) in candidates {
        if kept.len() >= max_pieces {
            break;
        }
        let kept_rects: Vec<Rect> = kept.iter().map(|k| k.0).collect();
        if overlaps_any(css_rect, &kept_rects, 0.25) || overlaps_any(css_rect, excluded_rects, 0.25)
        {
            continue;
        }
        kept.push((css_rect, uv_rect));
    }
    // Reading order (top-left first) keeps piece ids stable and predictable.
    kept.sort_by(|a, b| {
        (a.0.y, a.0.x)
            .partial_cmp(&(b.0.y, b.0.x))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    kept
}

/// Cuts an image into a grid of roughly 140 CSS px tiles (2..=5 columns, 1..=4 rows).
fn tile_image_pieces(
    image_rect: Rect,
    excluded_rects: &[Rect],
    max_pieces: usize,
) -> Vec<(Rect, Rect)> {
    let cols = ((image_rect.w / 140.0).round() as usize).clamp(2, 5);
    let mut rows = ((image_rect.h / 140.0).round() as usize).clamp(1, 4);
    while cols * rows > max_pieces && rows > 1 {
        rows -= 1;
    }
    let cols = cols.min(max_pieces.max(1));
    let mut out = Vec::with_capacity(cols * rows);
    for r in 0..rows {
        for c in 0..cols {
            let uv = Rect::new(
                c as f32 / cols as f32,
                r as f32 / rows as f32,
                1.0 / cols as f32,
                1.0 / rows as f32,
            );
            let css = Rect::new(
                image_rect.x + uv.x * image_rect.w,
                image_rect.y + uv.y * image_rect.h,
                uv.w * image_rect.w,
                uv.h * image_rect.h,
            );
            if overlaps_any(css, excluded_rects, 0.5) {
                continue;
            }
            out.push((css, uv));
        }
    }
    out
}

#[cfg(test)]
mod image_piece_tests {
    use super::*;

    fn canvas(w: u32, h: u32, bg: [u8; 3]) -> Vec<u8> {
        let mut v = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h {
            v.extend_from_slice(&[bg[0], bg[1], bg[2], 255]);
        }
        v
    }

    fn paint(buf: &mut [u8], w: u32, x: u32, y: u32, rgb: [u8; 3]) {
        let off = ((y * w + x) * 4) as usize;
        buf[off..off + 3].copy_from_slice(&rgb);
    }

    fn disc(buf: &mut [u8], w: u32, cx: f32, cy: f32, r: f32, rgb: [u8; 3]) {
        let h = buf.len() as u32 / 4 / w;
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                if d <= r {
                    paint(buf, w, x, y, rgb);
                }
            }
        }
    }

    #[test]
    fn illustration_splits_into_its_icons() {
        // 2x DPR sprite of a 360x240 CSS illustration: three icon discs, a thin ring, specks.
        let (w, h) = (720u32, 480u32);
        let mut img = canvas(w, h, [75, 113, 149]);
        let h_f = h as f32;
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f32 - 360.0).powi(2) + (y as f32 - h_f / 2.0).powi(2)).sqrt();
                if (d - 220.0).abs() < 2.0 {
                    paint(&mut img, w, x, y, [120, 160, 220]);
                }
            }
        }
        disc(&mut img, w, 360.0, 240.0, 60.0, [102, 145, 232]);
        disc(&mut img, w, 140.0, 110.0, 40.0, [73, 163, 176]);
        disc(&mut img, w, 590.0, 380.0, 40.0, [170, 150, 210]);
        for i in 0..12 {
            paint(&mut img, w, 30 + i * 50, 20, [255, 255, 255]);
        }

        let rect = Rect::new(100.0, 50.0, 360.0, 240.0);
        let pieces = detect_image_pieces_from_rgba(&img, w, h, rect, &[], 16);
        assert_eq!(pieces.len(), 3, "expected the three icons, got {pieces:?}");
        for (css, uv) in &pieces {
            assert!(rect.contains(css.center()));
            assert!(
                uv.x >= 0.0
                    && uv.y >= 0.0
                    && uv.x + uv.w <= 1.0 + 1e-4
                    && uv.y + uv.h <= 1.0 + 1e-4
            );
            assert!(
                css.w >= 40.0 && css.w <= 70.0,
                "icon-sized piece, got {css:?}"
            );
        }
        // Reading order: top-left icon first.
        assert!(pieces[0].0.y < pieces[1].0.y);
    }

    #[test]
    fn busy_photo_is_cut_into_tiles() {
        let (w, h) = (600u32, 400u32);
        let mut img = canvas(w, h, [0, 0, 0]);
        let mut seed = 12345u32;
        for y in 0..h {
            for x in 0..w {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let v = (seed >> 16) as u8;
                paint(
                    &mut img,
                    w,
                    x,
                    y,
                    [v, v.wrapping_mul(3), v.wrapping_add(90)],
                );
            }
        }
        let rect = Rect::new(0.0, 0.0, 600.0, 400.0);
        let pieces = detect_image_pieces_from_rgba(&img, w, h, rect, &[], 16);
        assert_eq!(pieces.len(), 4 * 3);
        let area: f32 = pieces.iter().map(|(c, _)| c.w * c.h).sum();
        assert!(
            (area - rect.w * rect.h).abs() < 1.0,
            "tiles cover the whole image"
        );
    }

    #[test]
    fn blank_or_bad_input_never_panics() {
        let rect = Rect::new(0.0, 0.0, 200.0, 100.0);
        assert!(detect_image_pieces_from_rgba(&[], 200, 100, rect, &[], 16).is_empty());
        let img = canvas(200, 100, [10, 10, 10]);
        // A flat image has no shapes, so it falls back to tiles.
        assert_eq!(
            detect_image_pieces_from_rgba(&img, 200, 100, rect, &[], 16).len(),
            2
        );
        assert!(detect_image_pieces_from_rgba(&img, 200, 100, rect, &[], 0).is_empty());
        let nan = Rect::new(0.0, 0.0, f32::NAN, 100.0);
        assert!(detect_image_pieces_from_rgba(&img, 200, 100, nan, &[], 16).is_empty());
    }

    #[test]
    fn image_container_breaks_into_pieces_on_populate() {
        let mapping = crate::config::MappingConfig::default_heuristic()
            .mappings
            .into_iter()
            .find(|m| m.physics.drop_contents_on_break && m.physics.destructible)
            .expect("a destructible container mapping");
        let mut img_obj = ArenaObject::from_mapping(
            7,
            &mapping,
            Rect::new(100.0, 200.0, 360.0, 240.0),
            Some("sprites/img_07.png".into()),
            Some("img.block.mx-auto[data-dom-fighter-id=\"7\"]".into()),
            None,
        );
        img_obj.physics.drop_contents_on_break = true;
        assert!(img_obj.is_image_container());
        let mut manifest = StageManifest {
            title: "t".into(),
            source_url: "u".into(),
            viewport_width: 1280.0,
            viewport_height: 720.0,
            device_pixel_ratio: 1.0,
            floor_y: 680.0,
            background_path: "background.png".into(),
            objects: vec![img_obj],
        };
        let (w, h) = (360u32, 240u32);
        let mut px = canvas(w, h, [240, 240, 240]);
        disc(&mut px, w, 80.0, 80.0, 30.0, [200, 40, 40]);
        disc(&mut px, w, 260.0, 160.0, 30.0, [40, 40, 200]);
        let added = manifest
            .populate_missing_container_cells(|cid| (cid == 7).then_some((px.as_slice(), w, h)));
        assert_eq!(added, 2);
        assert!(
            manifest
                .objects
                .iter()
                .skip(1)
                .all(|o| o.parent_id == Some(7)
                    && o.mapping_id == "image-pieces"
                    && o.sprite_source_id == Some(7)
                    && !o.is_melee_bar())
        );
    }
}
