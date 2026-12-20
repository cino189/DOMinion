//! Box2D v3 (`box2d_rust`) rigid-body physics layer for DOM Fighter (Option A Hybrid Mode).
//!
//! Fighters retain deterministic 60 Hz arcade controls, jumps, dashes, and hitbox frame-data,
//! while syncing as kinematic capsules into Box2D so they physically kick debris and push loose
//! DOM props. Meanwhile, dislodged UI elements, thrown cards/spears, destructible tables,
//! firewall barriers, and UV-sliced DOM fragments are simulated as full rigid bodies with
//! oriented-box collisions, friction, restitution, torque, stacking, and shockwave blasts.

use crate::config::ObjectRole;
use crate::fighter::{FighterState, FighterStatus};
use crate::manifest::StageManifest;
use crate::math::{Rect, Vec2};
use crate::sim::{FirewallShield, RuntimeArenaObject, GRAVITY};
use box2d_rust::body::{
    body_apply_angular_impulse, body_apply_linear_impulse_to_center, body_get_angular_velocity,
    body_get_linear_velocity, body_get_mass, body_get_position, body_get_rotation, body_is_valid,
    body_set_angular_velocity, body_set_awake, body_set_linear_velocity, body_set_target_transform,
    body_set_transform, create_body, destroy_body,
};
use box2d_rust::collision::Capsule;
use box2d_rust::geometry::{make_box, make_offset_box};
use box2d_rust::id::{BodyId, ShapeId};
use box2d_rust::math_functions::{
    make_rot, rot_get_angle, to_pos, to_vec2, Vec2 as B2Vec2, WorldTransform, ROT_IDENTITY,
};
use box2d_rust::recording::{create_world_from_snapshot, world_snapshot};
use box2d_rust::shape::{
    create_capsule_shape, create_polygon_shape, shape_get_user_data, shape_is_valid,
};
use box2d_rust::types::{
    default_body_def, default_explosion_def, default_shape_def, default_world_def, BodyType, Filter,
};
use box2d_rust::world::{world_explode, world_get_contact_events, world_step, World};
use std::collections::{BTreeMap, BTreeSet};

/// Logical arena pixels per Box2D meter (e.g. `1280x720 px` -> `20.0 x 11.25 m`).
pub const PIXELS_PER_METER: f32 = 64.0;
const INV_PPM: f32 = 1.0 / PIXELS_PER_METER;
const SUB_STEPS: i32 = 4;

// Collision category bits
const CAT_BOUNDARY: u64 = 1 << 0;
const CAT_PLATFORM_LEDGE: u64 = 1 << 1;
const CAT_HAZARD_TABLE: u64 = 1 << 2;
const CAT_FIREWALL: u64 = 1 << 3;
const CAT_FIGHTER: u64 = 1 << 4;
const CAT_LOOSE_PROP: u64 = 1 << 5;
const CAT_THROWN_PROP: u64 = 1 << 6;
const CAT_FRAGMENT: u64 = 1 << 7;

// Shape user_data tag kinds (top 8 bits)
const TAG_SHIFT: u32 = 56;
const TAG_PAYLOAD_MASK: u64 = 0x00FF_FFFF_FFFF_FFFF;

const KIND_FLOOR: u8 = 1;
const KIND_WALL: u8 = 2;
const KIND_PLATFORM_LEDGE: u8 = 3;
const KIND_HAZARD_TABLE: u8 = 4;
const KIND_FIREWALL: u8 = 5;
const KIND_FIGHTER: u8 = 6;
const KIND_LOOSE_PROP: u8 = 7;
const KIND_THROWN_PROP: u8 = 8;
const KIND_FRAGMENT: u8 = 9;

#[inline]
fn encode_tag(kind: u8, payload: u64) -> u64 {
    ((kind as u64) << TAG_SHIFT) | (payload & TAG_PAYLOAD_MASK)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShapeTag {
    Floor,
    Wall,
    PlatformLedge(u32),
    HazardTable(u32),
    Firewall(u8),
    Fighter(u8),
    LooseProp(u32),
    ThrownProp(u64),
    Fragment(u64),
    Unknown,
}

#[inline]
fn decode_tag(raw: u64) -> ShapeTag {
    let kind = (raw >> TAG_SHIFT) as u8;
    let payload = raw & TAG_PAYLOAD_MASK;
    match kind {
        KIND_FLOOR => ShapeTag::Floor,
        KIND_WALL => ShapeTag::Wall,
        KIND_PLATFORM_LEDGE => ShapeTag::PlatformLedge(payload as u32),
        KIND_HAZARD_TABLE => ShapeTag::HazardTable(payload as u32),
        KIND_FIREWALL => ShapeTag::Firewall(payload as u8),
        KIND_FIGHTER => ShapeTag::Fighter(payload as u8),
        KIND_LOOSE_PROP => ShapeTag::LooseProp(payload as u32),
        KIND_THROWN_PROP => ShapeTag::ThrownProp(payload),
        KIND_FRAGMENT => ShapeTag::Fragment(payload),
        _ => ShapeTag::Unknown,
    }
}

#[inline]
fn px_to_b2(p: Vec2) -> B2Vec2 {
    B2Vec2 {
        x: p.x * INV_PPM,
        y: p.y * INV_PPM,
    }
}

#[inline]
fn b2_to_px(v: B2Vec2) -> Vec2 {
    Vec2::new(v.x * PIXELS_PER_METER, v.y * PIXELS_PER_METER)
}

#[derive(Debug, Clone, Copy)]
pub enum ThrownImpactTarget {
    Floor,
    Wall,
    HazardTable(u32),
    Firewall(u8),
    LooseProp(u32),
    ThrownProp(u64),
}

#[derive(Debug, Clone, Copy)]
pub struct ThrownPropImpact {
    pub proj_uid: u64,
    pub target: ThrownImpactTarget,
    pub point_px: Vec2,
    pub approach_speed_px: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct RigidPose {
    pub pos_px: Vec2,
    pub vel_px: Vec2,
    pub rotation: f32,
    pub angular_vel: f32,
}

#[derive(Debug, Default)]
pub struct PhysicsStepEvents {
    pub bounced_fragments: BTreeSet<u64>,
    pub thrown_impacts: Vec<ThrownPropImpact>,
    pub table_impacts: Vec<(u32, f32)>,
    pub loose_fighter_impacts: Vec<(u32, u8, Vec2, f32)>,
}

#[derive(Debug)]
pub struct DomPhysicsWorld {
    world: World,
    fighter_bodies: [BodyId; 2],
    static_object_bodies: BTreeMap<u32, BodyId>,
    loose_prop_bodies: BTreeMap<u32, (BodyId, ShapeId, Vec2)>,
    thrown_prop_bodies: BTreeMap<u64, (BodyId, ShapeId)>,
    fragment_bodies: BTreeMap<u64, (BodyId, ShapeId)>,
    firewall_bodies: Vec<BodyId>,
}

impl Clone for DomPhysicsWorld {
    fn clone(&self) -> Self {
        let snap = world_snapshot(&self.world);
        let world =
            create_world_from_snapshot(&snap).expect("deterministic Box2D world snapshot restore");
        Self {
            world,
            fighter_bodies: self.fighter_bodies,
            static_object_bodies: self.static_object_bodies.clone(),
            loose_prop_bodies: self.loose_prop_bodies.clone(),
            thrown_prop_bodies: self.thrown_prop_bodies.clone(),
            fragment_bodies: self.fragment_bodies.clone(),
            firewall_bodies: self.firewall_bodies.clone(),
        }
    }
}

impl DomPhysicsWorld {
    pub fn new(
        manifest: &StageManifest,
        floor_y: f32,
        objects: &[RuntimeArenaObject],
        fighters: &[FighterState; 2],
    ) -> Self {
        let mut world_def = default_world_def();
        world_def.gravity = B2Vec2 {
            x: 0.0,
            y: GRAVITY * INV_PPM,
        };
        world_def.hit_event_threshold = 0.85;
        world_def.restitution_threshold = 0.75;
        world_def.enable_continuous = true;
        world_def.enable_sleep = true;

        let mut world = World::new(&world_def);

        // 1. Static arena enclosure (floor, side walls, top ceiling)
        Self::build_arena_boundaries(&mut world, manifest.viewport_width, manifest.viewport_height, floor_y);

        // 2. Static DOM platforms & destructible HazardProp tables
        let mut static_object_bodies = BTreeMap::new();
        for obj in objects {
            if obj.intact && !obj.dislodged && !obj.locked_in_parent && obj.data.physics.solid {
                if let Some(bid) = Self::create_static_dom_body(
                    &mut world,
                    obj,
                    manifest.viewport_width,
                ) {
                    static_object_bodies.insert(obj.data.id, bid);
                }
            }
        }

        // 3. Kinematic fighter bodies so fighters physically kick shards & push loose DOM props!
        let fighter_bodies = [
            Self::create_fighter_body(&mut world, &fighters[0]),
            Self::create_fighter_body(&mut world, &fighters[1]),
        ];

        Self {
            world,
            fighter_bodies,
            static_object_bodies,
            loose_prop_bodies: BTreeMap::new(),
            thrown_prop_bodies: BTreeMap::new(),
            fragment_bodies: BTreeMap::new(),
            firewall_bodies: Vec::new(),
        }
    }

    fn build_arena_boundaries(world: &mut World, vw: f32, vh: f32, floor_y: f32) {
        let bd = default_body_def();
        let boundary_id = create_body(world, &bd);

        let filter = Filter {
            category_bits: CAT_BOUNDARY,
            mask_bits: CAT_LOOSE_PROP | CAT_THROWN_PROP | CAT_FRAGMENT,
            group_index: 0,
        };

        // Main arena floor slab (top face exactly at `floor_y`)
        let floor_half_h = 32.0;
        let floor_poly = make_offset_box(
            ((vw * 0.5) + 160.0) * INV_PPM,
            floor_half_h * INV_PPM,
            px_to_b2(Vec2::new(vw * 0.5, floor_y + floor_half_h)),
            ROT_IDENTITY,
        );
        let mut floor_sd = default_shape_def();
        floor_sd.filter = filter;
        floor_sd.material.friction = 0.62;
        floor_sd.material.restitution = 0.24;
        floor_sd.user_data = encode_tag(KIND_FLOOR, 0);
        create_polygon_shape(world, boundary_id, &floor_sd, &floor_poly);

        // Left & right viewport walls + ceiling
        let wall_half_w = 24.0;
        let wall_half_h = (vh * 0.5 + 180.0).max(200.0);
        for wall_center_x in [4.0 - wall_half_w, (vw - 4.0) + wall_half_w] {
            let wall_poly = make_offset_box(
                wall_half_w * INV_PPM,
                wall_half_h * INV_PPM,
                px_to_b2(Vec2::new(wall_center_x, vh * 0.5)),
                ROT_IDENTITY,
            );
            let mut wall_sd = default_shape_def();
            wall_sd.filter = filter;
            wall_sd.material.friction = 0.30;
            wall_sd.material.restitution = 0.52;
            wall_sd.user_data = encode_tag(KIND_WALL, 0);
            create_polygon_shape(world, boundary_id, &wall_sd, &wall_poly);
        }

        let ceil_half_h = 24.0;
        let ceil_poly = make_offset_box(
            ((vw * 0.5) + 120.0) * INV_PPM,
            ceil_half_h * INV_PPM,
            px_to_b2(Vec2::new(vw * 0.5, 2.0 - ceil_half_h)),
            ROT_IDENTITY,
        );
        let mut ceil_sd = default_shape_def();
        ceil_sd.filter = filter;
        ceil_sd.material.friction = 0.25;
        ceil_sd.material.restitution = 0.45;
        ceil_sd.user_data = encode_tag(KIND_WALL, 1);
        create_polygon_shape(world, boundary_id, &ceil_sd, &ceil_poly);
    }

    fn create_static_dom_body(
        world: &mut World,
        obj: &RuntimeArenaObject,
        viewport_width: f32,
    ) -> Option<BodyId> {
        let r = obj.data.rect;
        if r.w < 12.0 || r.h < 8.0 {
            return None;
        }

        let is_full_blocking_table = obj.data.role == ObjectRole::HazardProp
            && !obj.data.physics.melee_only
            && r.w < viewport_width * 0.65;

        let collider_rect = if is_full_blocking_table {
            r
        } else {
            // Top-rail shelf collider so fragments and dislodged UI props stack along the
            // glowing platform ledge without blocking thrown projectiles or trapping floor props!
            Rect::new(r.x, r.y, r.w, r.h.clamp(6.0, 11.0))
        };

        let mut bd = default_body_def();
        bd.type_ = BodyType::Static;
        bd.position = to_pos(px_to_b2(collider_rect.center()));
        let bid = create_body(world, &bd);

        let hw = (collider_rect.w * 0.5 * INV_PPM).max(0.05);
        let hh = (collider_rect.h * 0.5 * INV_PPM).max(0.05);
        let poly = make_box(hw, hh);

        let mut sd = default_shape_def();
        sd.material.friction = 0.58;
        sd.material.restitution = 0.22;
        if obj.data.role == ObjectRole::HazardProp && !obj.data.physics.melee_only {
            sd.filter = Filter {
                category_bits: CAT_HAZARD_TABLE,
                mask_bits: CAT_LOOSE_PROP | CAT_THROWN_PROP | CAT_FRAGMENT,
                group_index: 0,
            };
            sd.user_data = encode_tag(KIND_HAZARD_TABLE, obj.data.id as u64);
        } else {
            sd.filter = Filter {
                category_bits: CAT_PLATFORM_LEDGE,
                mask_bits: CAT_LOOSE_PROP | CAT_FRAGMENT,
                group_index: 0,
            };
            sd.user_data = encode_tag(KIND_PLATFORM_LEDGE, obj.data.id as u64);
        }
        create_polygon_shape(world, bid, &sd, &poly);
        Some(bid)
    }

    fn fighter_center_px(f: &FighterState) -> Vec2 {
        let stats = f.department.stats();
        let h = match f.status {
            FighterStatus::Crouch => stats.height * 0.65,
            FighterStatus::Knockdown { .. } | FighterStatus::Ko => stats.height * 0.35,
            _ => stats.height,
        };
        Vec2::new(f.pos.x, f.pos.y - h * 0.5)
    }

    fn create_fighter_body(world: &mut World, f: &FighterState) -> BodyId {
        let stats = f.department.stats();
        let mut bd = default_body_def();
        bd.type_ = BodyType::Kinematic;
        bd.position = to_pos(px_to_b2(Self::fighter_center_px(f)));
        bd.enable_sleep = false;
        let bid = create_body(world, &bd);

        let radius = (stats.width * 0.42 * INV_PPM).max(0.12);
        let half_seg = ((stats.height * 0.5 * INV_PPM) - radius).max(0.10);
        let capsule = Capsule {
            center1: B2Vec2 {
                x: 0.0,
                y: -half_seg,
            },
            center2: B2Vec2 {
                x: 0.0,
                y: half_seg,
            },
            radius,
        };
        let mut sd = default_shape_def();
        sd.filter = Filter {
            category_bits: CAT_FIGHTER,
            mask_bits: CAT_LOOSE_PROP | CAT_FRAGMENT,
            group_index: 0,
        };
        sd.material.friction = 0.28;
        sd.material.restitution = 0.32;
        sd.enable_contact_events = true;
        sd.enable_hit_events = true;
        sd.user_data = encode_tag(KIND_FIGHTER, f.slot as u64);
        create_capsule_shape(world, bid, &sd, &capsule);
        bid
    }

    pub fn remove_static_object(&mut self, object_id: u32) {
        if let Some(bid) = self.static_object_bodies.remove(&object_id) {
            if body_is_valid(&self.world, bid) {
                destroy_body(&mut self.world, bid);
            }
        }
    }

    /// Dislodges a DOM element from its static slot into a tumbling Box2D rigid body.
    pub fn spawn_loose_prop(
        &mut self,
        object_id: u32,
        center_px: Vec2,
        size_px: Vec2,
        mass_mult: f32,
        initial_vel_px: Vec2,
        angular_vel: f32,
    ) {
        self.remove_static_object(object_id);
        self.remove_loose_prop(object_id);

        let clamped_size = Vec2::new(size_px.x.clamp(12.0, 220.0), size_px.y.clamp(10.0, 220.0));
        let mut bd = default_body_def();
        bd.type_ = BodyType::Dynamic;
        bd.position = to_pos(px_to_b2(center_px));
        bd.linear_velocity = px_to_b2(initial_vel_px);
        bd.angular_velocity = angular_vel;
        bd.linear_damping = 0.42;
        bd.angular_damping = 0.68;
        bd.gravity_scale = 0.94;
        bd.allow_fast_rotation = true;
        let bid = create_body(&mut self.world, &bd);

        let hw = (clamped_size.x * 0.5 * INV_PPM).max(0.06);
        let hh = (clamped_size.y * 0.5 * INV_PPM).max(0.06);
        let poly = make_box(hw, hh);

        let mut sd = default_shape_def();
        sd.density = (0.95 * mass_mult).clamp(0.45, 3.2);
        sd.material.friction = 0.52;
        sd.material.restitution = 0.36;
        sd.filter = Filter {
            category_bits: CAT_LOOSE_PROP,
            mask_bits: CAT_BOUNDARY
                | CAT_PLATFORM_LEDGE
                | CAT_HAZARD_TABLE
                | CAT_FIREWALL
                | CAT_FIGHTER
                | CAT_LOOSE_PROP
                | CAT_THROWN_PROP
                | CAT_FRAGMENT,
            group_index: 0,
        };
        sd.enable_contact_events = true;
        sd.enable_hit_events = true;
        sd.user_data = encode_tag(KIND_LOOSE_PROP, object_id as u64);
        let sid = create_polygon_shape(&mut self.world, bid, &sd, &poly);
        self.loose_prop_bodies
            .insert(object_id, (bid, sid, clamped_size));
    }

    pub fn remove_loose_prop(&mut self, object_id: u32) {
        if let Some((bid, _, _)) = self.loose_prop_bodies.remove(&object_id) {
            if body_is_valid(&self.world, bid) {
                destroy_body(&mut self.world, bid);
            }
        }
    }

    pub fn loose_prop_pose(&self, object_id: u32) -> Option<RigidPose> {
        let &(bid, _, _) = self.loose_prop_bodies.get(&object_id)?;
        self.read_pose(bid)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_thrown_prop(
        &mut self,
        proj_uid: u64,
        pos_px: Vec2,
        vel_px: Vec2,
        size_px: Vec2,
        rotation: f32,
        angular_vel: f32,
        gravity_scale: f32,
        mass_mult: f32,
        is_spear: bool,
    ) {
        self.remove_thrown_prop(proj_uid);

        let mut bd = default_body_def();
        bd.type_ = BodyType::Dynamic;
        bd.position = to_pos(px_to_b2(pos_px));
        bd.rotation = make_rot(rotation);
        bd.linear_velocity = px_to_b2(vel_px);
        bd.angular_velocity = angular_vel;
        bd.gravity_scale = gravity_scale;
        bd.linear_damping = 0.04;
        bd.angular_damping = if is_spear { 0.35 } else { 0.08 };
        bd.is_bullet = true;
        bd.allow_fast_rotation = true;
        bd.enable_sleep = false;
        let bid = create_body(&mut self.world, &bd);

        let hw = (size_px.x.clamp(12.0, 180.0) * 0.5 * INV_PPM).max(0.06);
        let hh = (size_px.y.clamp(10.0, 180.0) * 0.5 * INV_PPM).max(0.06);
        let poly = make_box(hw, hh);

        let mut sd = default_shape_def();
        sd.density = (1.15 * mass_mult).clamp(0.6, 3.5);
        sd.material.friction = 0.26;
        sd.material.restitution = if is_spear { 0.35 } else { 0.58 };
        sd.filter = Filter {
            category_bits: CAT_THROWN_PROP,
            mask_bits: CAT_BOUNDARY
                | CAT_HAZARD_TABLE
                | CAT_FIREWALL
                | CAT_LOOSE_PROP
                | CAT_THROWN_PROP
                | CAT_FRAGMENT,
            group_index: 0,
        };
        sd.enable_contact_events = true;
        sd.enable_hit_events = true;
        sd.user_data = encode_tag(KIND_THROWN_PROP, proj_uid);
        let sid = create_polygon_shape(&mut self.world, bid, &sd, &poly);
        self.thrown_prop_bodies.insert(proj_uid, (bid, sid));
    }

    pub fn remove_thrown_prop(&mut self, proj_uid: u64) {
        if let Some((bid, _)) = self.thrown_prop_bodies.remove(&proj_uid) {
            if body_is_valid(&self.world, bid) {
                destroy_body(&mut self.world, bid);
            }
        }
    }

    pub fn thrown_prop_pose(&self, proj_uid: u64) -> Option<RigidPose> {
        let &(bid, _) = self.thrown_prop_bodies.get(&proj_uid)?;
        self.read_pose(bid)
    }

    pub fn spawn_fragment(
        &mut self,
        frag_uid: u64,
        pos_px: Vec2,
        vel_px: Vec2,
        size_px: Vec2,
        rotation: f32,
        angular_vel: f32,
    ) {
        self.remove_fragment(frag_uid);

        let mut bd = default_body_def();
        bd.type_ = BodyType::Dynamic;
        bd.position = to_pos(px_to_b2(pos_px));
        bd.rotation = make_rot(rotation);
        bd.linear_velocity = px_to_b2(vel_px);
        bd.angular_velocity = angular_vel;
        bd.gravity_scale = 0.88;
        bd.linear_damping = 0.32;
        bd.angular_damping = 0.58;
        bd.allow_fast_rotation = true;
        let bid = create_body(&mut self.world, &bd);

        let hw = (size_px.x.clamp(6.0, 140.0) * 0.5 * INV_PPM).max(0.045);
        let hh = (size_px.y.clamp(6.0, 140.0) * 0.5 * INV_PPM).max(0.045);
        let poly = make_box(hw, hh);

        let mut sd = default_shape_def();
        sd.density = 0.85;
        sd.material.friction = 0.54;
        sd.material.restitution = 0.34;
        sd.filter = Filter {
            category_bits: CAT_FRAGMENT,
            mask_bits: CAT_BOUNDARY
                | CAT_PLATFORM_LEDGE
                | CAT_HAZARD_TABLE
                | CAT_FIREWALL
                | CAT_FIGHTER
                | CAT_LOOSE_PROP
                | CAT_THROWN_PROP
                | CAT_FRAGMENT,
            group_index: 0,
        };
        sd.enable_contact_events = true;
        sd.enable_hit_events = true;
        sd.user_data = encode_tag(KIND_FRAGMENT, frag_uid);
        let sid = create_polygon_shape(&mut self.world, bid, &sd, &poly);
        self.fragment_bodies.insert(frag_uid, (bid, sid));
    }

    pub fn remove_fragment(&mut self, frag_uid: u64) {
        if let Some((bid, _)) = self.fragment_bodies.remove(&frag_uid) {
            if body_is_valid(&self.world, bid) {
                destroy_body(&mut self.world, bid);
            }
        }
    }

    pub fn fragment_pose(&self, frag_uid: u64) -> Option<RigidPose> {
        let &(bid, _) = self.fragment_bodies.get(&frag_uid)?;
        self.read_pose(bid)
    }

    fn read_pose(&self, bid: BodyId) -> Option<RigidPose> {
        if !body_is_valid(&self.world, bid) {
            return None;
        }
        let pos_b2 = to_vec2(body_get_position(&self.world, bid));
        let vel_b2 = body_get_linear_velocity(&self.world, bid);
        let rot = rot_get_angle(body_get_rotation(&self.world, bid));
        let ang_vel = body_get_angular_velocity(&self.world, bid);
        Some(RigidPose {
            pos_px: b2_to_px(pos_b2),
            vel_px: b2_to_px(vel_b2),
            rotation: rot,
            angular_vel: ang_vel,
        })
    }

    /// Syncs active Engineering Hotfix Firewalls as rigid Box2D barriers.
    pub fn sync_firewalls(&mut self, firewalls: &[FirewallShield]) {
        for bid in self.firewall_bodies.drain(..) {
            if body_is_valid(&self.world, bid) {
                destroy_body(&mut self.world, bid);
            }
        }
        for fw in firewalls {
            let mut bd = default_body_def();
            bd.type_ = BodyType::Static;
            bd.position = to_pos(px_to_b2(fw.rect.center()));
            let bid = create_body(&mut self.world, &bd);

            let hw = (fw.rect.w * 0.5 * INV_PPM).max(0.08);
            let hh = (fw.rect.h * 0.5 * INV_PPM).max(0.15);
            let poly = make_box(hw, hh);

            let mut sd = default_shape_def();
            sd.material.friction = 0.25;
            sd.material.restitution = 0.65;
            sd.filter = Filter {
                category_bits: CAT_FIREWALL,
                mask_bits: CAT_LOOSE_PROP | CAT_THROWN_PROP | CAT_FRAGMENT,
                group_index: 0,
            };
            sd.user_data = encode_tag(KIND_FIREWALL, fw.owner_slot as u64);
            create_polygon_shape(&mut self.world, bid, &sd, &poly);
            self.firewall_bodies.push(bid);
        }
    }

    /// Syncs kinematic fighter capsules so dashes, walks, and jumps physically kick debris & props.
    pub fn sync_fighters(&mut self, fighters: &[FighterState; 2], dt: f32) {
        for (slot, f) in fighters.iter().enumerate() {
            let bid = self.fighter_bodies[slot];
            if !body_is_valid(&self.world, bid) {
                continue;
            }
            let target_px = Self::fighter_center_px(f);
            let current_px = b2_to_px(to_vec2(body_get_position(&self.world, bid)));
            let delta_sq = (target_px - current_px).length_sq();

            // Any single-tick jump > 42px (>2520 px/s) is a teleport/snap rather than normal motion
            if delta_sq > 42.0 * 42.0 {
                body_set_transform(
                    &mut self.world,
                    bid,
                    to_pos(px_to_b2(target_px)),
                    ROT_IDENTITY,
                );
                body_set_linear_velocity(&mut self.world, bid, B2Vec2 { x: 0.0, y: 0.0 });
            } else {
                let xf = WorldTransform {
                    p: to_pos(px_to_b2(target_px)),
                    q: ROT_IDENTITY,
                };
                body_set_target_transform(&mut self.world, bid, xf, dt, true);
            }
        }
    }

    /// Triggers a geometric Box2D radial explosion (`world_explode`) + upward shockwave lift
    /// on all dynamic fragments and dislodged DOM props in range.
    pub fn apply_radial_blast(
        &mut self,
        center_px: Vec2,
        radius_px: f32,
        impulse_per_meter: f32,
    ) {
        let mut exp = default_explosion_def();
        exp.mask_bits = CAT_LOOSE_PROP | CAT_FRAGMENT;
        exp.position = to_pos(px_to_b2(center_px));
        exp.radius = (radius_px * 0.65 * INV_PPM).max(0.25);
        exp.falloff = (radius_px * 0.45 * INV_PPM).max(0.20);
        exp.impulse_per_length = impulse_per_meter;
        world_explode(&mut self.world, &exp);

        // Add scaled upward pop so grounded props/shards hop off the floor without rocketing to the ceiling
        let lift_scale = (impulse_per_meter * 0.35).clamp(0.25, 1.6);
        let r_sq = radius_px * radius_px;
        let mut to_lift: Vec<(BodyId, f32)> = Vec::new();
        for &(bid, _, _) in self.loose_prop_bodies.values() {
            if let Some(pose) = self.read_pose(bid) {
                let d_sq = (pose.pos_px - center_px).length_sq();
                if d_sq <= r_sq {
                    let falloff = 1.0 - (d_sq.sqrt() / radius_px.max(1.0));
                    to_lift.push((bid, falloff * lift_scale));
                }
            }
        }
        for &(bid, _) in self.fragment_bodies.values() {
            if let Some(pose) = self.read_pose(bid) {
                let d_sq = (pose.pos_px - center_px).length_sq();
                if d_sq <= r_sq {
                    let falloff = 1.0 - (d_sq.sqrt() / radius_px.max(1.0));
                    to_lift.push((bid, falloff * lift_scale * 0.75));
                }
            }
        }
        for (bid, strength) in to_lift {
            let mass = body_get_mass(&self.world, bid).max(0.05);
            let lift_impulse = B2Vec2 {
                x: 0.0,
                y: -mass * (0.9 + 1.9 * strength),
            };
            body_apply_linear_impulse_to_center(&mut self.world, bid, lift_impulse, true);
        }
    }

    /// Applies a directional melee/bat strike impulse to any loose DOM props or fragments inside
    /// `hitbox_px`. Returns the IDs of dislodged `RuntimeArenaObject`s swatted by the attack!
    pub fn swat_bodies_in_rect(
        &mut self,
        hitbox_px: Rect,
        launch_vel_px: Vec2,
        spin_dir: f32,
    ) -> Vec<u32> {
        let mut swatted_props = Vec::new();
        let expanded = hitbox_px.expand(8.0);
        let hit_center = hitbox_px.center();

        let mut matching_loose: Vec<(u32, BodyId, f32)> = self
            .loose_prop_bodies
            .iter()
            .filter_map(|(&oid, &(bid, _, sz))| {
                let pose = self.read_pose(bid)?;
                let (sin_a, cos_a) = pose.rotation.sin_cos();
                let aabb_w = sz.x * cos_a.abs() + sz.y * sin_a.abs();
                let aabb_h = sz.x * sin_a.abs() + sz.y * cos_a.abs();
                let prop_rect = Rect::new(
                    pose.pos_px.x - aabb_w * 0.5,
                    pose.pos_px.y - aabb_h * 0.5,
                    aabb_w,
                    aabb_h,
                );
                if prop_rect.intersects(expanded) {
                    Some((oid, bid, (pose.pos_px - hit_center).length_sq()))
                } else {
                    None
                }
            })
            .collect();

        // Cap high-speed damaging launches per swing to 2 props so swatting a large pile of
        // dropped table cells fires 1-2 crisp projectiles while jostling the rest of the heap.
        matching_loose.sort_by(|a, b| a.2.total_cmp(&b.2));
        for (idx, (oid, bid, _)) in matching_loose.into_iter().enumerate() {
            body_set_awake(&mut self.world, bid, true);
            if idx < 2 {
                body_set_linear_velocity(&mut self.world, bid, px_to_b2(launch_vel_px));
                body_set_angular_velocity(&mut self.world, bid, spin_dir * 9.5);
                swatted_props.push(oid);
            } else {
                let jostle = Vec2::new(launch_vel_px.x * 0.18, -95.0);
                let mass = body_get_mass(&self.world, bid).max(0.05);
                body_apply_linear_impulse_to_center(
                    &mut self.world,
                    bid,
                    px_to_b2(jostle * (mass * 0.45)),
                    true,
                );
            }
        }

        let frag_bids: Vec<BodyId> = self.fragment_bodies.values().map(|&(bid, _)| bid).collect();
        for bid in frag_bids {
            let Some(pose) = self.read_pose(bid) else {
                continue;
            };
            if expanded.contains(pose.pos_px) {
                let mass = body_get_mass(&self.world, bid).max(0.02);
                let imp = px_to_b2(launch_vel_px * (mass * 0.75));
                body_apply_linear_impulse_to_center(&mut self.world, bid, imp, true);
                body_apply_angular_impulse(&mut self.world, bid, spin_dir * mass * 0.35, true);
            }
        }

        swatted_props
    }

    /// Steps the Box2D simulation by `dt` seconds and collects decoded contact/impact events.
    pub fn step(&mut self, dt: f32) -> PhysicsStepEvents {
        world_step(&mut self.world, dt, SUB_STEPS);

        let mut out = PhysicsStepEvents::default();
        let events = world_get_contact_events(&self.world);

        for begin in events.begin_events {
            if !shape_is_valid(&self.world, begin.shape_id_a)
                || !shape_is_valid(&self.world, begin.shape_id_b)
            {
                continue;
            }
            let tag_a = decode_tag(shape_get_user_data(&self.world, begin.shape_id_a));
            let tag_b = decode_tag(shape_get_user_data(&self.world, begin.shape_id_b));

            if let ShapeTag::Fragment(uid) = tag_a {
                out.bounced_fragments.insert(uid);
            }
            if let ShapeTag::Fragment(uid) = tag_b {
                out.bounced_fragments.insert(uid);
            }

            // Guarantee thrown props register touch against floor/firewall/tables even at low grazing angles
            Self::record_thrown_pair(
                &mut out,
                tag_a,
                tag_b,
                None,
                95.0,
            );

            match (tag_a, tag_b) {
                (ShapeTag::LooseProp(oid), ShapeTag::Fighter(slot))
                | (ShapeTag::Fighter(slot), ShapeTag::LooseProp(oid)) => {
                    out.loose_fighter_impacts
                        .push((oid, slot, Vec2::ZERO, 220.0));
                }
                _ => {}
            }
        }

        for hit in events.hit_events {
            if !shape_is_valid(&self.world, hit.shape_id_a)
                || !shape_is_valid(&self.world, hit.shape_id_b)
            {
                continue;
            }
            let tag_a = decode_tag(shape_get_user_data(&self.world, hit.shape_id_a));
            let tag_b = decode_tag(shape_get_user_data(&self.world, hit.shape_id_b));
            let pt_px = b2_to_px(to_vec2(hit.point));
            let speed_px = hit.approach_speed * PIXELS_PER_METER;

            if let ShapeTag::Fragment(uid) = tag_a {
                out.bounced_fragments.insert(uid);
            }
            if let ShapeTag::Fragment(uid) = tag_b {
                out.bounced_fragments.insert(uid);
            }

            Self::record_thrown_pair(&mut out, tag_a, tag_b, Some(pt_px), speed_px);

            match (tag_a, tag_b) {
                (ShapeTag::LooseProp(_), ShapeTag::HazardTable(tid))
                | (ShapeTag::HazardTable(tid), ShapeTag::LooseProp(_))
                    if speed_px > 240.0 =>
                {
                    out.table_impacts
                        .push((tid, (speed_px * 0.06).clamp(8.0, 42.0)));
                }
                (ShapeTag::LooseProp(oid), ShapeTag::Fighter(slot))
                | (ShapeTag::Fighter(slot), ShapeTag::LooseProp(oid)) => {
                    out.loose_fighter_impacts
                        .push((oid, slot, pt_px, speed_px));
                }
                _ => {}
            }
        }

        out
    }

    fn record_thrown_pair(
        out: &mut PhysicsStepEvents,
        tag_a: ShapeTag,
        tag_b: ShapeTag,
        maybe_pt: Option<Vec2>,
        speed_px: f32,
    ) {
        let map_other = |other: ShapeTag| -> Option<ThrownImpactTarget> {
            match other {
                ShapeTag::Floor => Some(ThrownImpactTarget::Floor),
                ShapeTag::Wall => Some(ThrownImpactTarget::Wall),
                ShapeTag::HazardTable(id) => Some(ThrownImpactTarget::HazardTable(id)),
                ShapeTag::Firewall(owner) => Some(ThrownImpactTarget::Firewall(owner)),
                ShapeTag::LooseProp(id) => Some(ThrownImpactTarget::LooseProp(id)),
                ShapeTag::ThrownProp(uid) => Some(ThrownImpactTarget::ThrownProp(uid)),
                _ => None,
            }
        };

        for (primary, secondary) in [(tag_a, tag_b), (tag_b, tag_a)] {
            if let ShapeTag::ThrownProp(proj_uid) = primary {
                if let Some(target) = map_other(secondary) {
                    out.thrown_impacts.push(ThrownPropImpact {
                        proj_uid,
                        target,
                        point_px: maybe_pt.unwrap_or(Vec2::ZERO),
                        approach_speed_px: speed_px,
                    });
                }
            }
        }
    }
}
