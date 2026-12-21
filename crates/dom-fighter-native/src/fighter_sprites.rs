//! Department fighter sprite atlases from `assets/sprites/`.
//!
//! The atlases and their `manifest.json` are embedded in the binary so the game runs from any
//! working directory. Each atlas is a grid of cells; every cell shares one anchor point (the
//! fighter's feet), so drawing a frame is "put the cell's anchor on `FighterState::pos`".

use anyhow::{anyhow, Context, Result};
use dom_fighter_core::fighter::{
    Department, Facing, FighterState, FighterStatus, Pose, VARIANT_COUNT,
};
use egui::{
    Color32, Context as EguiContext, Mesh, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2,
};
use serde::Deserialize;
use std::collections::HashMap;

use crate::render::StageTransform;

const MANIFEST_JSON: &str = include_str!("../../../assets/sprites/manifest.json");

fn embedded_atlas(file: &str) -> Option<&'static [u8]> {
    Some(match file {
        "engineering_v1.png" => include_bytes!("../../../assets/sprites/engineering_v1.png"),
        "engineering_v2.png" => include_bytes!("../../../assets/sprites/engineering_v2.png"),
        "finance_v1.png" => include_bytes!("../../../assets/sprites/finance_v1.png"),
        "finance_v2.png" => include_bytes!("../../../assets/sprites/finance_v2.png"),
        "sales_v1.png" => include_bytes!("../../../assets/sprites/sales_v1.png"),
        "sales_v2.png" => include_bytes!("../../../assets/sprites/sales_v2.png"),
        "hr_legal_v1.png" => include_bytes!("../../../assets/sprites/hr_legal_v1.png"),
        "hr_legal_v2.png" => include_bytes!("../../../assets/sprites/hr_legal_v2.png"),
        "corporate_v1.png" => include_bytes!("../../../assets/sprites/corporate_v1.png"),
        "corporate_v2.png" => include_bytes!("../../../assets/sprites/corporate_v2.png"),
        "marketing_v1.png" => include_bytes!("../../../assets/sprites/marketing_v1.png"),
        "marketing_v2.png" => include_bytes!("../../../assets/sprites/marketing_v2.png"),
        _ => return None,
    })
}

#[derive(Deserialize)]
struct Manifest {
    facing: String,
    grid: Grid,
    pose_animations: HashMap<String, PoseAnimation>,
    characters: HashMap<String, Character>,
}

#[derive(Deserialize)]
struct Grid {
    cell_width_px: f32,
    cell_height_px: f32,
    anchor_x_px: f32,
    anchor_y_px: f32,
    reference_standing_height_px: f32,
}

#[derive(Deserialize, Clone)]
struct PoseAnimation {
    frames: Vec<String>,
    ticks_per_frame: u32,
    #[serde(rename = "loop")]
    looping: bool,
}

#[derive(Deserialize)]
struct Character {
    department: String,
    /// 1-based art version, as shown to players ("Version 1", "Version 2").
    #[serde(default = "default_variant")]
    variant: u8,
    file: String,
    atlas_size_px: [f32; 2],
    frames: Vec<Frame>,
}

fn default_variant() -> u8 {
    1
}

#[derive(Deserialize)]
struct Frame {
    name: String,
    cell_rect_px: [f32; 4],
}

/// One resolved animation: the UV rect of each of its frames.
struct Animation {
    uvs: Vec<Rect>,
    ticks_per_frame: u32,
    looping: bool,
}

struct DepartmentSprites {
    texture: TextureHandle,
    animations: HashMap<Pose, Animation>,
}

pub struct FighterSprites {
    cell_size: Vec2,
    anchor: Vec2,
    reference_height: f32,
    art_faces_right: bool,
    /// Keyed by department and 0-based variant (`FighterState::variant`).
    departments: HashMap<(Department, u8), DepartmentSprites>,
}

fn pose_key(pose: Pose) -> &'static str {
    match pose {
        Pose::Idle => "idle",
        Pose::Move => "move",
        Pose::Jump => "jump",
        Pose::Block => "block",
        Pose::LightAttack => "light_attack",
        Pose::HeavySpecial => "heavy_special",
        Pose::Hit => "hit",
        Pose::Ko => "ko",
    }
}

const ALL_POSES: [Pose; 8] = [
    Pose::Idle,
    Pose::Move,
    Pose::Jump,
    Pose::Block,
    Pose::LightAttack,
    Pose::HeavySpecial,
    Pose::Hit,
    Pose::Ko,
];

impl FighterSprites {
    /// Decodes and uploads the embedded atlases. Departments whose art is missing or broken are
    /// skipped (they fall back to the procedural fighter); only a broken manifest is an error.
    pub fn load(ctx: &EguiContext) -> Result<Self> {
        let manifest: Manifest =
            serde_json::from_str(MANIFEST_JSON).context("invalid assets/sprites/manifest.json")?;
        let grid = &manifest.grid;
        if grid.reference_standing_height_px <= 0.0 {
            return Err(anyhow!(
                "sprite manifest reference_standing_height_px must be > 0"
            ));
        }

        let options = TextureOptions {
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..TextureOptions::LINEAR
        };

        let mut departments = HashMap::new();
        for (key, ch) in &manifest.characters {
            match Self::load_department(ctx, &manifest, ch, options) {
                Ok((key, sprites)) => {
                    departments.insert(key, sprites);
                }
                Err(e) => eprintln!("fighter sprites: skipping '{key}': {e:#}"),
            }
        }

        Ok(Self {
            cell_size: Vec2::new(grid.cell_width_px, grid.cell_height_px),
            anchor: Vec2::new(grid.anchor_x_px, grid.anchor_y_px),
            reference_height: grid.reference_standing_height_px,
            art_faces_right: manifest.facing != "left",
            departments,
        })
    }

    fn load_department(
        ctx: &EguiContext,
        manifest: &Manifest,
        ch: &Character,
        options: TextureOptions,
    ) -> Result<((Department, u8), DepartmentSprites)> {
        let dept = Department::from_slug(&ch.department)
            .ok_or_else(|| anyhow!("unknown department '{}'", ch.department))?;
        if ch.variant == 0 || ch.variant > VARIANT_COUNT {
            return Err(anyhow!("variant {} is out of range 1..={VARIANT_COUNT}", ch.variant));
        }
        let variant = ch.variant - 1;
        let bytes = embedded_atlas(&ch.file)
            .ok_or_else(|| anyhow!("atlas '{}' is not embedded", ch.file))?;
        let rgba = image::load_from_memory(bytes)
            .with_context(|| format!("decoding {}", ch.file))?
            .into_rgba8();
        let (w, h) = (rgba.width() as f32, rgba.height() as f32);
        if w <= 0.0 || h <= 0.0 {
            return Err(anyhow!("atlas '{}' is empty", ch.file));
        }
        if (w, h) != (ch.atlas_size_px[0], ch.atlas_size_px[1]) {
            eprintln!(
                "fighter sprites: {} is {w}x{h}, manifest says {:?}; using the real size",
                ch.file, ch.atlas_size_px
            );
        }

        let frame_uv: HashMap<&str, Rect> = ch
            .frames
            .iter()
            .map(|fr| {
                let [x, y, cw, chh] = fr.cell_rect_px;
                let uv = Rect::from_min_max(
                    Pos2::new(x / w, y / h),
                    Pos2::new((x + cw) / w, (y + chh) / h),
                );
                (fr.name.as_str(), uv)
            })
            .collect();

        let mut animations = HashMap::new();
        for pose in ALL_POSES {
            let Some(anim) = manifest.pose_animations.get(pose_key(pose)) else {
                continue;
            };
            let uvs: Vec<Rect> = anim
                .frames
                .iter()
                .filter_map(|name| frame_uv.get(name.as_str()).copied())
                .collect();
            if uvs.is_empty() {
                continue;
            }
            animations.insert(
                pose,
                Animation {
                    uvs,
                    ticks_per_frame: anim.ticks_per_frame.max(1),
                    looping: anim.looping,
                },
            );
        }
        if !animations.contains_key(&Pose::Idle) {
            return Err(anyhow!("no idle frames"));
        }

        let size = [rgba.width() as usize, rgba.height() as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
        let texture = ctx.load_texture(format!("fighter_{}_v{}", ch.department, ch.variant), image, options);
        Ok((
            (dept, variant),
            DepartmentSprites {
                texture,
                animations,
            },
        ))
    }

    /// Draws `f` in `pose`. Returns `false` (drawing nothing) when this department has no art,
    /// so the caller can fall back to the procedural fighter.
    pub fn draw(
        &self,
        painter: &Painter,
        tf: &StageTransform,
        f: &FighterState,
        pose: Pose,
        flash: bool,
    ) -> bool {
        let Some(dept) = self.sprites_for(f) else {
            return false;
        };
        let Some(anim) = dept
            .animations
            .get(&pose)
            .or_else(|| dept.animations.get(&Pose::Idle))
        else {
            return false;
        };

        let step = f.anim_tick / anim.ticks_per_frame;
        let len = anim.uvs.len() as u32;
        let idx = if anim.looping {
            step % len
        } else {
            step.min(len - 1)
        };
        let mut uv = anim.uvs[idx as usize];

        // Sprite pixels → stage units, so the standing art matches the department's body height.
        let k = f.department.stats().height / self.reference_height;
        // Crouching shrinks the hurtbox; squash the art (from the feet) so it reads as a crouch.
        let squash = if matches!(f.status, FighterStatus::Crouch) {
            0.8
        } else {
            1.0
        };

        let facing_right = f.facing == Facing::Right;
        let mirrored = facing_right != self.art_faces_right;
        let anchor_x = if mirrored {
            self.cell_size.x - self.anchor.x
        } else {
            self.anchor.x
        };
        if mirrored {
            uv = Rect::from_min_max(Pos2::new(uv.max.x, uv.min.y), Pos2::new(uv.min.x, uv.max.y));
        }

        let feet = tf.pt(f.pos);
        let px = k * tf.scale;
        let min = Pos2::new(feet.x - anchor_x * px, feet.y - self.anchor.y * px * squash);
        let rect = Rect::from_min_size(
            min,
            Vec2::new(self.cell_size.x * px, self.cell_size.y * px * squash),
        );

        let tint = if flash {
            Color32::from_rgb(255, 140, 140)
        } else {
            Color32::WHITE
        };
        let mut mesh = Mesh::with_texture(dept.texture.id());
        mesh.add_rect_with_uv(rect, uv, tint);
        painter.add(mesh);
        true
    }

    /// Top of the drawn figure in screen space, for placing the P1/P2 tag above the head.
    pub fn head_top_y(&self, tf: &StageTransform, f: &FighterState) -> f32 {
        let k = f.department.stats().height / self.reference_height;
        tf.pt(f.pos).y - self.reference_height * k * tf.scale
    }

    /// The art for `f`'s department and version, falling back to version 1 if that one is missing.
    fn sprites_for(&self, f: &FighterState) -> Option<&DepartmentSprites> {
        self.departments
            .get(&(f.department, f.variant))
            .or_else(|| self.departments.get(&(f.department, 0)))
    }

    pub fn has(&self, f: &FighterState) -> bool {
        self.sprites_for(f).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_sprites_cover_every_department_and_pose() {
        let ctx = EguiContext::default();
        let sprites = FighterSprites::load(&ctx).expect("sprite manifest loads");
        let manifest: Manifest = serde_json::from_str(MANIFEST_JSON).expect("manifest parses");
        for dept in Department::ALL {
            for variant in 0..VARIANT_COUNT {
                // Art that hasn't been added yet (not in the manifest) falls back to version 1
                // or the procedural fighter; anything that is listed must load completely.
                let listed = manifest.characters.values().any(|ch| {
                    Department::from_slug(&ch.department) == Some(dept) && ch.variant == variant + 1
                });
                if !listed {
                    continue;
                }
                let d = sprites
                    .departments
                    .get(&(dept, variant))
                    .unwrap_or_else(|| panic!("{dept:?} v{} has no sprite atlas", variant + 1));
                for pose in ALL_POSES {
                    let anim = d.animations.get(&pose).unwrap_or_else(|| {
                        panic!("{dept:?} v{} is missing {pose:?} frames", variant + 1)
                    });
                    for uv in &anim.uvs {
                        assert!(
                            uv.min.x >= 0.0
                                && uv.max.x <= 1.0
                                && uv.min.y >= 0.0
                                && uv.max.y <= 1.0
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_department_has_every_version() {
        let manifest: Manifest = serde_json::from_str(MANIFEST_JSON).expect("manifest parses");
        for dept in Department::ALL {
            for v in 1..=VARIANT_COUNT {
                let ch = manifest
                    .characters
                    .values()
                    .find(|ch| Department::from_slug(&ch.department) == Some(dept) && ch.variant == v)
                    .unwrap_or_else(|| panic!("{dept:?} has no version {v}"));
                assert!(embedded_atlas(&ch.file).is_some(), "{} is not embedded", ch.file);
            }
        }
    }
}
