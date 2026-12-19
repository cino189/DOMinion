pub mod ai;
pub mod config;
pub mod fighter;
pub mod input;
pub mod manifest;
pub mod math;
pub mod sim;

pub use config::{ElementMapping, MappingConfig, ObjectRole};
pub use fighter::{Department, Facing, FighterState, FighterStatus, MoveKind, Pose};
pub use input::{BufferedAction, InputBuffer, RawInput, INPUT_BUFFER_FRAMES};
pub use manifest::{ArenaObject, StageManifest, StageSource};
pub use math::{Hitbox, Hurtbox, Rect, Vec2};
pub use sim::{MatchState, RoundPhase, FIXED_DT, FIXED_HZ};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ObjectInteractions, ObjectPhysics};

    fn sample_manifest() -> StageManifest {
        let cfg = MappingConfig::default_heuristic();
        let card_mapping = &cfg.mappings[1];
        let bar_mapping = &cfg.mappings[2];
        let table_mapping = &cfg.mappings[4];

        StageManifest {
            title: "Test Dashboard".to_string(),
            source_url: "https://vortex.example/dashboard".to_string(),
            viewport_width: 1280.0,
            viewport_height: 720.0,
            device_pixel_ratio: 1.0,
            floor_y: 660.0,
            background_path: "background.png".to_string(),
            objects: vec![
                ArenaObject::from_mapping(
                    1,
                    card_mapping,
                    Rect::new(260.0, 480.0, 240.0, 90.0),
                    Some("sprites/kpi_01.png".to_string()),
                    None,
                    Some("ARR $12.4M".to_string()),
                ),
                ArenaObject::from_mapping(
                    2,
                    bar_mapping,
                    Rect::new(310.0, 580.0, 28.0, 75.0),
                    Some("sprites/bar_01.png".to_string()),
                    None,
                    Some("Q4 Bar".to_string()),
                ),
                ArenaObject {
                    id: 3,
                    mapping_id: "data-tables".to_string(),
                    role: ObjectRole::HazardProp,
                    rect: Rect::new(620.0, 540.0, 260.0, 110.0),
                    sprite_path: Some("sprites/table_01.png".to_string()),
                    dom_selector_ref: None,
                    label: Some("Invoices".to_string()),
                    physics: ObjectPhysics::from(&table_mapping.physics),
                    interactions: ObjectInteractions::from(&table_mapping.interactions),
                },
            ],
        }
    }

    #[test]
    fn parses_spec_declarative_mapping_json() {
        let spec_json = r#"{
          "match": {
            "hostGlob": "*.example-app.com",
            "pathPrefix": "/dashboards"
          },
          "arena": {
            "floorSelector": "main, [role='main'], body",
            "lockScroll": true,
            "overlayZIndex": 2147483000
          },
          "mappings": [
            {
              "id": "kpi-cards",
              "selector": ".kpi-card, [data-testid='metric-tile']",
              "role": "platform",
              "physics": { "solid": true, "oneWayTop": true, "destructible": false },
              "interactions": {
                "onLand": { "dust": true },
                "onHeavyHit": { "screenShake": 6, "hpDamage": 15 }
              }
            },
            {
              "id": "histogram-bars",
              "selector": "svg .bar, .chart rect",
              "role": "projectile_ammo",
              "physics": { "solid": false, "detachOnGrab": true, "mass": 1.2 },
              "interactions": {
                "onGrab": { "action": "pull_bar", "characterAffinity": ["finance", "analytics"] },
                "onThrow": { "damage": 22, "knockback": 420, "spin": true }
              }
            },
            {
              "id": "data-tables",
              "selector": "table",
              "role": "hazard_prop",
              "physics": { "solid": true, "hp": 120, "shatterOnBreak": true },
              "interactions": {
                "onSmash": { "spawnFragments": 8, "stunMs": 250 }
              }
            }
          ]
        }"#;

        let parsed = MappingConfig::from_json_str(spec_json).expect("valid spec config");
        assert_eq!(parsed.mappings.len(), 3);
        assert_eq!(parsed.mappings[0].role, ObjectRole::Platform);
        assert!(parsed.mappings[0].physics.one_way_top);
        assert_eq!(parsed.mappings[1].role, ObjectRole::ProjectileAmmo);
        assert!(parsed.mappings[1].physics.detach_on_grab);
        assert_eq!(parsed.mappings[2].role, ObjectRole::HazardProp);
        assert_eq!(parsed.mappings[2].physics.hp, Some(120.0));
    }

    #[test]
    fn six_frame_input_buffer_expires_old_inputs() {
        let mut buf = InputBuffer::default();
        buf.push_frame(RawInput {
            light: true,
            ..Default::default()
        });
        // Hold nothing for 5 more frames -> still inside 6-frame window
        for _ in 0..5 {
            buf.push_frame(RawInput::default());
        }
        assert!(buf.consume(BufferedAction::Light));

        // Now push again and wait 6 empty frames -> expired!
        buf.push_frame(RawInput {
            heavy: true,
            ..Default::default()
        });
        for _ in 0..6 {
            buf.push_frame(RawInput::default());
        }
        assert!(!buf.consume(BufferedAction::Heavy));
    }

    #[test]
    fn fighter_lands_on_one_way_kpi_card_and_can_drop_through() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Engineering,
            Department::Finance,
            false,
        );
        state.phase = RoundPhase::Fighting;

        // Place P1 above the KPI card at (260..500, top=480)
        state.fighters[0].pos = Vec2::new(360.0, 420.0);
        state.fighters[0].grounded = false;

        for _ in 0..45 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[0].grounded);
        assert_eq!(state.fighters[0].standing_on_object, Some(1));
        assert!((state.fighters[0].pos.y - 480.0).abs() < 0.5);

        // Press Down + Up to drop through the one-way platform
        state.tick(
            RawInput {
                down: true,
                up: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..50 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[0].grounded);
        assert_eq!(state.fighters[0].standing_on_object, None);
        assert!((state.fighters[0].pos.y - 660.0).abs() < 0.5);
    }

    #[test]
    fn melee_attack_connects_and_policy_freeze_counters() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Engineering,
            Department::HrLegal,
            false,
        );
        state.phase = RoundPhase::Fighting;
        state.fighters[0].pos = Vec2::new(500.0, 660.0);
        state.fighters[1].pos = Vec2::new(555.0, 660.0);

        // P2 activates HR/Legal Policy Freeze parry stance!
        state.tick(
            RawInput::default(),
            RawInput {
                special: true,
                ..Default::default()
            },
        );
        assert!(matches!(
            state.fighters[1].status,
            FighterStatus::ParryStance { .. }
        ));

        // P1 throws a light attack right into Policy Freeze
        let p1_hp_before = state.fighters[0].hp;
        let p2_hp_before = state.fighters[1].hp;
        state.tick(
            RawInput {
                light: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..20 {
            state.tick(RawInput::default(), RawInput::default());
        }

        // HR/Legal took zero damage and Engineering got counter-stunned & damaged!
        assert_eq!(state.fighters[1].hp, p2_hp_before);
        assert!(state.fighters[0].hp < p1_hp_before);
    }

    #[test]
    fn grab_and_throw_histogram_bar_spawns_ui_prop_projectile() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Finance,
            Department::Sales,
            false,
        );
        state.phase = RoundPhase::Fighting;
        // Position Finance right next to histogram bar #2 at x=310..338
        state.fighters[0].pos = Vec2::new(320.0, 660.0);

        // Press Grab once to rip the histogram bar out of the DOM
        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        assert_eq!(state.fighters[0].held_prop_id, Some(2));
        assert!(!state.objects[1].intact);

        // Release and press Grab again to hurl it as a projectile!
        state.tick(RawInput::default(), RawInput::default());
        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        assert_eq!(state.fighters[0].held_prop_id, None);
        assert_eq!(state.projectiles.len(), 1);
    }

    #[test]
    fn simulates_captured_demo_stage_bundle_end_to_end() {
        let manifest_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../stages/demo_stage/manifest.json");
        let json = std::fs::read_to_string(&manifest_path).expect("demo_stage manifest exists");
        let manifest = StageManifest::from_json_str(&json).expect("valid StageManifest");
        assert_eq!(manifest.objects.len(), 19);

        let mut state = MatchState::new(manifest, Department::Sales, Department::Finance, true);
        let mut ai_p1 = crate::ai::AiController::default();
        for _ in 0..360 {
            let p1_in = ai_p1.next_input(
                &state.fighters[0],
                &state.fighters[1],
                &state.objects,
                &mut state.rng,
            );
            state.tick(p1_in, RawInput::default());
        }
        assert_eq!(state.tick_count, 360);
    }

    #[test]
    fn normalizes_4k_viewport_stage_manifest_into_arcade_gameplay_scale() {
        let mut big = sample_manifest();
        big.viewport_width = 3072.0;
        big.viewport_height = 1610.0;
        big.floor_y = 1588.0;
        big.objects[0].rect = Rect::new(262.0, 684.5, 207.0, 231.0);

        let state = MatchState::new(big, Department::Engineering, Department::Finance, true);
        assert!(state.manifest.viewport_width <= StageManifest::MAX_GAMEPLAY_WIDTH + 0.5);
        assert!(state.manifest.viewport_height <= StageManifest::MAX_GAMEPLAY_HEIGHT + 0.5);
        assert!(state.effective_floor_y() < state.manifest.viewport_height);
        assert!(state.objects[0].data.rect.y < 320.0);
    }
}
