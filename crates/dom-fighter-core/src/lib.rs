pub mod ai;
pub mod config;
pub mod fighter;
pub mod input;
pub mod manifest;
pub mod math;
pub mod physics;
pub mod sim;

pub use config::{ElementMapping, MappingConfig, ObjectEffect, ObjectEffectKind, ObjectRole};
pub use fighter::{
    Department, Facing, FighterState, FighterStatus, HeldProp, HeldPropKind, MoveKind, Pose,
};
pub use input::{BufferedAction, INPUT_BUFFER_FRAMES, InputBuffer, RawInput};
pub use manifest::{ArenaObject, StageManifest, StageSource};
pub use math::{Hitbox, Hurtbox, Rect, Vec2};
pub use sim::{DomFragment, FIXED_DT, FIXED_HZ, MAX_PLAYERS, MatchState, RoundPhase};

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> StageManifest {
        let cfg = MappingConfig::default_heuristic();
        let card_mapping = &cfg.mappings[1];
        let bar_mapping = &cfg.mappings[2];
        let table_mapping = &cfg.mappings[4];

        StageManifest {
            title: "Test Dashboard".to_string(),
            source_url: "https://acme.example/dashboard".to_string(),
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
                ArenaObject::from_mapping(
                    3,
                    table_mapping,
                    Rect::new(620.0, 540.0, 260.0, 110.0),
                    Some("sprites/table_01.png".to_string()),
                    None,
                    Some("Invoices".to_string()),
                ),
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

    /// P1 Marketing far from P2, with "Limited Time Offer" fired and its pop-ups up.
    fn marketing_popups_up() -> MatchState {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Marketing,
            Department::Sales,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(300.0, floor_y);
        state.fighters[1].pos = Vec2::new(720.0, floor_y);
        state.tick(
            RawInput {
                special: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..16 {
            state.tick(RawInput::default(), RawInput::default());
        }
        state
    }

    fn ad_debris(state: &MatchState) -> Vec<&sim::RuntimeArenaObject> {
        state
            .objects
            .iter()
            .filter(|o| sim::is_ad_debris_id(o.data.id))
            .collect()
    }

    #[test]
    fn marketing_limited_time_offer_covers_the_opponent_then_expires() {
        let mut state = marketing_popups_up();
        assert_eq!(state.ad_popups.len(), 3);
        assert!(
            state
                .ad_popups
                .iter()
                .all(|p| p.owner == 0 && p.target == 1)
        );
        // One is stuck over P2 and follows them around; the others sit on P2's side.
        let stuck = state.ad_popups.iter().find(|p| p.follow.is_some()).unwrap();
        assert!(stuck.rect().intersects(state.fighters[1].body_rect()));
        assert!(
            state
                .ad_popups
                .iter()
                .all(|p| p.pos.x > state.fighters[0].pos.x + 100.0)
        );
        let walk_right = RawInput {
            right: true,
            ..Default::default()
        };
        for _ in 0..20 {
            state.tick(RawInput::default(), walk_right);
        }
        let stuck = state.ad_popups.iter().find(|p| p.follow.is_some()).unwrap();
        assert!((stuck.pos.x - state.fighters[1].pos.x).abs() < 1.0);
        assert!(
            state.fighters[0].special_cooldown_frames > 0,
            "the special goes on cooldown"
        );

        // Left alone, they close by themselves after about 3 s without leaving debris.
        for _ in 0..(fighter::AD_POPUP_FRAMES as usize + 20) {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.ad_popups.is_empty());
        assert!(ad_debris(&state).is_empty());
    }

    #[test]
    fn punching_a_popup_shatters_it_into_throwable_debris() {
        let mut state = marketing_popups_up();
        let light = RawInput {
            light: true,
            ..Default::default()
        };
        // One light punch only cracks the stuck pop-up; the second one breaks it.
        state.tick(RawInput::default(), light);
        for _ in 0..30 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(
            state
                .ad_popups
                .iter()
                .any(|p| p.follow.is_some() && p.hp == 1)
        );
        state.tick(RawInput::default(), light);
        for _ in 0..30 {
            if state.ad_popups.iter().all(|p| p.follow.is_none()) {
                break;
            }
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.ad_popups.iter().all(|p| p.follow.is_none()));
        // The pieces fly off as P2's debris: the ones still flying fast can hit Marketing.
        let debris = ad_debris(&state);
        assert_eq!(debris.len(), 3);
        assert!(
            debris
                .iter()
                .all(|o| o.dislodged && o.hazard_owner != Some(0))
        );
        assert!(debris.iter().any(|o| o.hazard_owner == Some(1)));

        // Once it settles, P2 can pick a piece up like any other prop.
        for _ in 0..90 {
            state.tick(RawInput::default(), RawInput::default());
        }
        let piece = ad_debris(&state)[0].dynamic_pos;
        let floor_y = state.effective_floor_y();
        state.fighters[1].pos = Vec2::new(piece.x, floor_y);
        state.tick(
            RawInput::default(),
            RawInput {
                grab: true,
                ..Default::default()
            },
        );
        state.tick(RawInput::default(), RawInput::default());
        let held = state.fighters[1]
            .held_prop
            .expect("P2 picked up pop-up debris");
        assert!(sim::is_ad_debris_id(held.object_id));

        // Debris doesn't survive into the next round.
        state.start_round();
        assert!(ad_debris(&state).is_empty());
        assert!(state.ad_popups.is_empty());
    }

    #[test]
    fn hitting_the_popup_close_button_clears_it_in_one_hit() {
        let mut state = marketing_popups_up();
        // Park the pop-ups out of the way, then line one's [X] up with P2's punch.
        for p in &mut state.ad_popups {
            p.follow = None;
            p.pos = Vec2::new(150.0, 90.0);
        }
        state.tick(
            RawInput::default(),
            RawInput {
                light: true,
                ..Default::default()
            },
        );
        let mut reach = None;
        for _ in 0..20 {
            reach = state.fighters[1].attack_reach();
            if reach.is_some() {
                break;
            }
            state.tick(RawInput::default(), RawInput::default());
        }
        let (rect, heavy) = reach.expect("the punch becomes active");
        assert!(!heavy);
        let close = state.ad_popups[0].close_rect();
        state.ad_popups[0].pos += rect.center() - close.center();
        state.tick(RawInput::default(), RawInput::default());
        assert_eq!(state.ad_popups.len(), 2);
        assert!(state.callouts.iter().any(|c| c.text == "[X] CLOSED!"));
    }

    #[test]
    fn marketings_own_attacks_pass_through_its_popups() {
        let mut state = marketing_popups_up();
        let floor_y = state.effective_floor_y();
        // Marketing walks up behind the stuck pop-up and swings at it: nothing breaks.
        state.fighters[0].pos = Vec2::new(state.fighters[1].pos.x - 70.0, floor_y);
        state.tick(
            RawInput {
                heavy: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..30 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.ad_popups.iter().all(|p| p.hp == 2));
        assert!(ad_debris(&state).is_empty());
    }

    #[test]
    fn hr_mandatory_training_freezes_opponent_until_hit() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Engineering,
            Department::HrLegal,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(500.0, floor_y);
        state.fighters[1].pos = Vec2::new(620.0, floor_y);

        // P2 (HR) uses Mandatory Training; it lands after the wind-up.
        let special = RawInput {
            special: true,
            ..Default::default()
        };
        state.tick(RawInput::default(), special);
        for _ in 0..20 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(matches!(
            state.fighters[0].status,
            FighterStatus::ComplianceTraining { .. }
        ));

        // While watching, P1 can't walk away.
        let x_before = state.fighters[0].pos.x;
        let walk_left = RawInput {
            left: true,
            ..Default::default()
        };
        for _ in 0..30 {
            state.tick(walk_left, RawInput::default());
        }
        assert!((state.fighters[0].pos.x - x_before).abs() < 1.0);

        // HR walks in and hits: the hit lands (can't be blocked) and ends the training.
        state.fighters[1].pos = Vec2::new(state.fighters[0].pos.x + 55.0, floor_y);
        let hp_before = state.fighters[0].hp;
        state.tick(
            walk_left,
            RawInput {
                light: true,
                ..Default::default()
            },
        );
        for _ in 0..10 {
            state.tick(walk_left, RawInput::default());
        }
        assert!(state.fighters[0].hp < hp_before);
        assert!(!matches!(
            state.fighters[0].status,
            FighterStatus::ComplianceTraining { .. }
        ));
    }

    #[test]
    fn hr_mandatory_training_wears_off() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Engineering,
            Department::HrLegal,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(300.0, floor_y);
        state.fighters[1].pos = Vec2::new(900.0, floor_y);
        state.tick(
            RawInput::default(),
            RawInput {
                special: true,
                ..Default::default()
            },
        );
        for _ in 0..(20 + crate::fighter::COMPLIANCE_TRAINING_FRAMES) {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[0].can_act());
    }

    #[test]
    fn sales_quick_question_inverts_opponent_controls() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Sales,
            Department::Engineering,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(200.0, floor_y);
        state.fighters[1].pos = Vec2::new(950.0, floor_y);
        state.tick(
            RawInput {
                special: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..16 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[1].confused_frames > 0);

        // Holding right walks P2 left while confused...
        let right = RawInput {
            right: true,
            ..Default::default()
        };
        let x0 = state.fighters[1].pos.x;
        for _ in 0..20 {
            state.tick(RawInput::default(), right);
        }
        assert!(state.fighters[1].pos.x < x0 - 20.0);

        // ...and right again once it wears off.
        while state.fighters[1].confused_frames > 0 {
            state.tick(RawInput::default(), RawInput::default());
        }
        state.tick(RawInput::default(), RawInput::default());
        let x1 = state.fighters[1].pos.x;
        for _ in 0..20 {
            state.tick(RawInput::default(), right);
        }
        assert!(state.fighters[1].pos.x > x1 + 20.0);
    }

    #[test]
    fn engineering_parallel_deploy_fires_nearby_props_in_all_directions() {
        let cfg = MappingConfig::default_heuristic();
        let button = &cfg.mappings[3];
        let mut objects = Vec::new();
        for (i, x) in [380.0f32, 450.0, 560.0, 630.0].into_iter().enumerate() {
            objects.push(ArenaObject::from_mapping(
                20 + i as u32,
                button,
                Rect::new(x, 520.0, 70.0, 28.0),
                None,
                None,
                Some(format!("Button {i}")),
            ));
        }
        // One far away that must stay put.
        objects.push(ArenaObject::from_mapping(
            30,
            button,
            Rect::new(1150.0, 300.0, 70.0, 28.0),
            None,
            None,
            Some("Far".to_string()),
        ));
        let manifest = StageManifest {
            title: "Deploy".to_string(),
            source_url: "https://acme.example/".to_string(),
            viewport_width: 1280.0,
            viewport_height: 720.0,
            device_pixel_ratio: 1.0,
            floor_y: 660.0,
            background_path: "background.png".to_string(),
            objects,
        };
        let mut state =
            MatchState::new(manifest, Department::Engineering, Department::Sales, false);
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(510.0, floor_y);
        state.fighters[1].pos = Vec2::new(1000.0, floor_y);

        state.tick(
            RawInput {
                special: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..13 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert_eq!(state.projectiles.len(), 4);
        assert!(state.projectiles.iter().any(|p| p.vel.x < -300.0));
        assert!(state.projectiles.iter().any(|p| p.vel.x > 300.0));
        assert!(state.projectiles.iter().all(|p| p.vel.length() > 700.0));
        let far = state.objects.iter().find(|o| o.data.id == 30).unwrap();
        assert!(far.intact);
    }

    #[test]
    fn engineering_parallel_deploy_with_nothing_nearby_refunds_cooldown() {
        let manifest = StageManifest {
            objects: Vec::new(),
            ..sample_manifest()
        };
        let mut state =
            MatchState::new(manifest, Department::Engineering, Department::Sales, false);
        state.phase = RoundPhase::Fighting;
        state.tick(
            RawInput {
                special: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..13 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.projectiles.is_empty());
        assert!(state.fighters[0].special_cooldown_frames <= 60);
    }

    fn table_with_cells_manifest() -> StageManifest {
        let cfg = MappingConfig::default_heuristic();
        let table_mapping = &cfg.mappings[4];
        let table_rect = Rect::new(300.0, 520.0, 300.0, 130.0);
        let mut objects = vec![ArenaObject::from_mapping(
            10,
            table_mapping,
            table_rect,
            None,
            None,
            Some("Allocation Grid".to_string()),
        )];
        for i in 0..6u32 {
            let col = (i % 3) as f32;
            let row = (i / 3) as f32;
            objects.push(ArenaObject::contained_cell(
                100 + i,
                10,
                Rect::new(320.0 + col * 92.0, 560.0 + row * 34.0, 78.0, 24.0),
                10,
                Rect::new(0.1 * col, 0.3 + 0.25 * row, 0.25, 0.2),
                None,
                Some(format!("Cell #{i}")),
            ));
        }
        StageManifest {
            title: "Takeover".to_string(),
            source_url: "https://acme.example/".to_string(),
            viewport_width: 1280.0,
            viewport_height: 720.0,
            device_pixel_ratio: 1.0,
            floor_y: 660.0,
            background_path: "background.png".to_string(),
            objects,
        }
    }

    #[test]
    fn finance_lifts_a_whole_table_and_its_contents_burst_out_on_impact() {
        let mut state = MatchState::new(
            table_with_cells_manifest(),
            Department::Finance,
            Department::Sales,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(640.0, floor_y);
        state.fighters[1].pos = Vec2::new(940.0, floor_y);

        state.tick(
            RawInput {
                special: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        let held = state.fighters[0]
            .held_prop
            .expect("Finance lifts the table");
        assert_eq!(held.kind, HeldPropKind::Container);
        assert_eq!(held.object_id, 10);
        assert!(held.size.x <= 200.0 && held.size.y <= 140.0);
        // The table is gone from the page but its cells ride along, still sealed inside.
        assert!(!state.objects[0].intact);
        assert!(
            state.objects[1..]
                .iter()
                .all(|o| o.locked_in_parent && o.intact)
        );

        // Throw it at P2.
        state.tick(RawInput::default(), RawInput::default());
        let aim = RawInput {
            grab: true,
            stick_x: 127,
            stick_y: 20,
            ..Default::default()
        };
        for _ in 0..40 {
            state.tick(aim, RawInput::default());
        }
        state.tick(RawInput::default(), RawInput::default());
        assert_eq!(state.projectiles.len(), 1);
        assert!(matches!(
            state.projectiles[0].visual,
            crate::sim::ProjectileVisual::UiProp {
                container: true,
                ..
            }
        ));

        let hp_before = state.fighters[1].hp;
        for _ in 0..90 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.projectiles.is_empty());
        assert!(
            state.fighters[1].hp < hp_before,
            "the thrown table should hit P2"
        );
        // Its contents burst out as loose, grabbable props.
        assert!(
            state.objects[1..]
                .iter()
                .all(|o| o.intact && o.dislodged && !o.locked_in_parent)
        );
    }

    #[test]
    fn finance_special_without_a_container_is_the_audit_smash() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Finance,
            Department::Sales,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(150.0, floor_y);
        state.fighters[1].pos = Vec2::new(1100.0, floor_y);
        state.tick(
            RawInput {
                special: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        assert!(state.fighters[0].held_prop.is_none());
        assert!(matches!(
            state.fighters[0].status,
            FighterStatus::Attack { spec, .. } if spec.kind == MoveKind::Special
        ));
    }

    #[test]
    fn corporate_grabs_and_throws_the_opponent() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Corporate,
            Department::Engineering,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(150.0, floor_y);
        state.fighters[1].pos = Vec2::new(215.0, floor_y);

        let special = RawInput {
            special: true,
            ..Default::default()
        };
        state.tick(special, RawInput::default());
        for _ in 0..20 {
            state.tick(RawInput::default(), RawInput::default());
            if matches!(state.fighters[1].status, FighterStatus::Carried { .. }) {
                break;
            }
        }
        assert!(matches!(
            state.fighters[1].status,
            FighterStatus::Carried { by: 0 }
        ));
        assert!(matches!(
            state.fighters[0].status,
            FighterStatus::CarryingFighter { .. }
        ));
        // Held overhead, above the carrier.
        assert!(state.fighters[1].pos.y < state.fighters[0].pos.y - 90.0);

        // Aim right and press Special again to throw.
        let aim_right = RawInput {
            stick_x: 127,
            stick_y: 30,
            ..Default::default()
        };
        for _ in 0..30 {
            state.tick(aim_right, RawInput::default());
        }
        let hp_before = state.fighters[1].hp;
        state.tick(
            RawInput {
                special: true,
                ..aim_right
            },
            RawInput::default(),
        );
        assert!(state.fighters[1].thrown_by == Some(0));
        assert!(state.fighters[1].vel.x > 400.0);

        let mut crashed = false;
        for _ in 0..240 {
            state.tick(RawInput::default(), RawInput::default());
            assert!(state.fighters[1].pos.y <= floor_y + 0.5);
            if state.fighters[1].thrown_by.is_none() {
                crashed = true;
            }
        }
        assert!(crashed, "the thrown fighter crashes into something");
        assert!(state.fighters[1].hp < hp_before - 30.0);
        assert!(state.fighters[1].grounded);
        assert!(state.fighters[1].pos.x > 400.0, "thrown to the right");
    }

    #[test]
    fn corporate_auto_throws_after_holding_too_long() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Corporate,
            Department::Engineering,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(500.0, floor_y);
        state.fighters[1].pos = Vec2::new(565.0, floor_y);
        state.tick(
            RawInput {
                special: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..(20 + crate::fighter::MAX_CARRY_FRAMES) {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(!matches!(
            state.fighters[1].status,
            FighterStatus::Carried { .. }
        ));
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
        assert_eq!(state.fighters[0].held_prop_id(), Some(2));
        assert_eq!(
            state.fighters[0].held_prop.map(|p| p.kind),
            Some(HeldPropKind::MeleeBar)
        );
        assert!(!state.objects[1].intact);

        // Release, then press Grab again to start charging a throw...
        state.tick(RawInput::default(), RawInput::default());
        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        assert!(state.fighters[0].throw_charge_ratio().is_some());
        assert!(state.projectiles.is_empty());

        // ...and release it to hurl the bar as a spear projectile!
        state.tick(RawInput::default(), RawInput::default());
        assert_eq!(state.fighters[0].held_prop_id(), None);
        assert_eq!(state.projectiles.len(), 1);
        assert!(matches!(
            state.projectiles[0].visual,
            crate::sim::ProjectileVisual::UiProp {
                object_id: 2,
                is_spear: true,
                ..
            }
        ));
    }

    #[test]
    fn special_move_goes_on_cooldown_after_use() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Sales,
            Department::Finance,
            false,
        );
        state.phase = RoundPhase::Fighting;
        state.fighters[0].pos = Vec2::new(200.0, 660.0);
        state.fighters[1].pos = Vec2::new(900.0, 660.0);
        let special = RawInput {
            special: true,
            ..Default::default()
        };

        state.tick(special, RawInput::default());
        assert!(matches!(
            state.fighters[0].status,
            FighterStatus::Attack { spec, .. } if spec.kind == MoveKind::Special
        ));
        assert!(!state.fighters[0].special_ready());

        // Let the move finish, then try again: still cooling down, so nothing starts.
        for _ in 0..60 {
            state.tick(RawInput::default(), RawInput::default());
        }
        state.tick(special, RawInput::default());
        assert!(!matches!(
            state.fighters[0].status,
            FighterStatus::Attack { spec, .. } if spec.kind == MoveKind::Special
        ));

        // After the full cooldown the special is available again.
        for _ in 0..Department::Sales.special_cooldown_frames() {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[0].special_ready());
    }

    #[test]
    fn bigger_dom_props_hit_harder() {
        use crate::fighter::prop_size_damage_factor;
        let icon = prop_size_damage_factor(Vec2::new(20.0, 16.0));
        let button = prop_size_damage_factor(Vec2::new(70.0, 35.0));
        let card = prop_size_damage_factor(Vec2::new(240.0, 135.0));
        assert!(icon < button && button < card, "{icon} {button} {card}");
        assert!(prop_size_damage_factor(Vec2::new(f32::NAN, 10.0)).is_finite());
    }

    #[test]
    fn longer_grab_hold_throws_faster() {
        let launch_speed = |hold_ticks: u16| {
            let mut state = MatchState::new(
                sample_manifest(),
                Department::Finance,
                Department::Sales,
                false,
            );
            state.phase = RoundPhase::Fighting;
            state.fighters[0].pos = Vec2::new(320.0, 660.0);
            state.fighters[1].pos = Vec2::new(1100.0, 660.0);
            let grab = RawInput {
                grab: true,
                ..Default::default()
            };
            state.tick(grab, RawInput::default());
            assert!(state.fighters[0].held_prop.is_some());
            state.tick(RawInput::default(), RawInput::default());
            for _ in 0..hold_ticks {
                state.tick(grab, RawInput::default());
            }
            state.tick(RawInput::default(), RawInput::default());
            assert_eq!(state.projectiles.len(), 1);
            state.projectiles[0].vel.x.abs()
        };
        let tap = launch_speed(1);
        let charged = launch_speed(30);
        assert!(charged > tap + 200.0, "tap={tap} charged={charged}");
    }

    #[test]
    fn throw_meter_bounces_and_perfect_zone_throws_harder() {
        use crate::fighter::{
            MAX_THROW_CHARGE_FRAMES, is_perfect_throw_power, throw_power_for_frames,
        };
        assert_eq!(throw_power_for_frames(0), 0.0);
        assert_eq!(throw_power_for_frames(MAX_THROW_CHARGE_FRAMES), 1.0);
        assert!(throw_power_for_frames(MAX_THROW_CHARGE_FRAMES + 10) < 0.8);
        assert_eq!(throw_power_for_frames(MAX_THROW_CHARGE_FRAMES * 2), 0.0);

        let new_state = || {
            let mut state = MatchState::new(
                sample_manifest(),
                Department::Finance,
                Department::Sales,
                false,
            );
            state.phase = RoundPhase::Fighting;
            state.fighters[0].pos = Vec2::new(320.0, 660.0);
            state.fighters[1].pos = Vec2::new(1100.0, 660.0);
            let grab = RawInput {
                grab: true,
                ..Default::default()
            };
            state.tick(grab, RawInput::default());
            assert!(state.fighters[0].held_prop.is_some());
            state.tick(RawInput::default(), RawInput::default());
            state
        };
        let grab = RawInput {
            grab: true,
            ..Default::default()
        };

        // Holding through the top does not auto-throw: the meter comes back down.
        let mut state = new_state();
        let mut peak = 0.0f32;
        for _ in 0..(MAX_THROW_CHARGE_FRAMES + 15) {
            state.tick(grab, RawInput::default());
            peak = peak.max(state.fighters[0].throw_charge_ratio().unwrap_or(0.0));
        }
        assert!(state.projectiles.is_empty(), "auto-threw at the top");
        assert_eq!(peak, 1.0);
        let now = state.fighters[0]
            .throw_charge_ratio()
            .expect("still charging");
        assert!(now < 0.8, "meter did not come back down: {now}");

        // Release when the meter first satisfies `stop`, return (speed, nominal damage).
        let throw_when = |stop: &dyn Fn(f32) -> bool| {
            let mut state = new_state();
            for _ in 0..(MAX_THROW_CHARGE_FRAMES * 2) {
                let p = state.fighters[0].throw_charge_ratio().unwrap_or(0.0);
                let release = state.fighters[0].throw_charge_ratio().is_some() && stop(p);
                state.tick(
                    RawInput {
                        grab: !release,
                        ..Default::default()
                    },
                    RawInput::default(),
                );
                if !state.projectiles.is_empty() {
                    break;
                }
            }
            assert_eq!(state.projectiles.len(), 1);
            (
                state.projectiles[0].vel.length(),
                state.projectiles[0].damage,
            )
        };
        let (strong_speed, strong_dmg) = throw_when(&|p| (0.86..0.92).contains(&p));
        let (perfect_speed, perfect_dmg) = throw_when(&is_perfect_throw_power);
        assert!(
            perfect_speed > strong_speed * 1.15,
            "strong={strong_speed} perfect={perfect_speed}"
        );
        assert!(
            perfect_dmg > strong_dmg * 1.25,
            "strong={strong_dmg} perfect={perfect_dmg}"
        );
    }

    #[test]
    fn stick_aims_charged_throw_and_roots_the_fighter() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Finance,
            Department::Sales,
            false,
        );
        state.phase = RoundPhase::Fighting;
        state.fighters[0].pos = Vec2::new(320.0, 660.0);
        state.fighters[1].pos = Vec2::new(1100.0, 660.0);
        let grab = RawInput {
            grab: true,
            ..Default::default()
        };
        state.tick(grab, RawInput::default());
        assert!(state.fighters[0].held_prop.is_some());
        state.tick(RawInput::default(), RawInput::default());
        assert_eq!(state.fighters[0].facing, Facing::Right);

        // Hold grab with the stick pushed up-and-back: the fighter turns but does not walk.
        let aim_up_back = RawInput {
            grab: true,
            left: true,
            up: true,
            stick_x: -90,
            stick_y: 90,
            ..Default::default()
        };
        state.tick(aim_up_back, RawInput::default());
        let x_before = state.fighters[0].pos.x;
        for _ in 0..20 {
            state.tick(aim_up_back, RawInput::default());
        }
        let f = &state.fighters[0];
        assert!(
            (f.pos.x - x_before).abs() < 2.0,
            "moved while aiming: {}",
            f.pos.x - x_before
        );
        assert_eq!(f.facing, Facing::Left);
        let aim = f.throw_aim().expect("still charging");
        assert!(aim.x < -0.6 && aim.y < -0.6, "aim={aim:?}");

        // Releasing the stick keeps the last aim; releasing grab throws along it.
        state.tick(grab, RawInput::default());
        assert_eq!(state.fighters[0].throw_aim(), Some(aim));
        state.tick(RawInput::default(), RawInput::default());
        assert_eq!(state.projectiles.len(), 1);
        let vel = state.projectiles[0].vel;
        assert!(vel.x < 0.0 && vel.y < 0.0, "vel={vel:?}");
    }

    #[test]
    fn aim_direction_prefers_stick_then_digital() {
        let none = RawInput::default();
        assert_eq!(none.aim_direction(), None);

        // Stick inside the deadzone falls back to digital directions (8-way)
        let digital = RawInput {
            right: true,
            down: true,
            stick_x: 20,
            ..Default::default()
        };
        let d = digital.aim_direction().unwrap();
        assert!((d.x - d.y).abs() < 1e-4 && d.x > 0.0);

        // Analog stick wins (y up on the stick = negative screen y)
        let analog = RawInput {
            left: true,
            stick_x: 127,
            stick_y: 0,
            ..Default::default()
        };
        let a = analog.aim_direction().unwrap();
        assert!((a.x - 1.0).abs() < 1e-4 && a.y.abs() < 1e-4);
        assert_eq!(RawInput::stick_axis(f32::NAN), 0);
        assert_eq!(RawInput::stick_axis(-2.0), -127);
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
                &state.ad_popups,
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

    #[test]
    fn grounded_hits_never_cause_zero_gravity_floating() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Engineering,
            Department::HrLegal,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(500.0, floor_y);
        state.fighters[1].pos = Vec2::new(548.0, floor_y);

        // 1. Grounded Light jab (knockback.y = -40) must NEVER float defender upward without gravity
        state.tick(
            RawInput {
                light: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..90 {
            state.tick(RawInput::default(), RawInput::default());
            assert!(state.fighters[1].pos.y >= 40.0 && state.fighters[1].pos.y <= floor_y + 0.5);
        }
        assert!(state.fighters[1].grounded);
        assert!((state.fighters[1].pos.y - floor_y).abs() < 0.5);
        assert_eq!(state.fighters[1].vel.y, 0.0);

        // 3. Even a synthetic corrupted state (`grounded = true` with `vel.y = -200`) self-heals
        state.fighters[1].grounded = true;
        state.fighters[1].vel.y = -200.0;
        for _ in 0..90 {
            state.tick(RawInput::default(), RawInput::default());
            assert!(state.fighters[1].pos.y >= 40.0);
        }
        assert!(state.fighters[1].grounded);
        assert!((state.fighters[1].pos.y - floor_y).abs() < 0.5);
    }

    #[test]
    fn fighter_jumps_and_double_jumps_onto_4k_dashboard_table_and_cards() {
        let cfg = MappingConfig::default_heuristic();
        let button_mapping = &cfg.mappings[3]; // ProjectileAmmo (`solid: false` initially)
        let table_mapping = &cfg.mappings[4];

        let dashboard_like = StageManifest {
            title: "Acme 4K Arena".to_string(),
            source_url: "https://acme.example/pages/mine-home".to_string(),
            viewport_width: 3072.0,
            viewport_height: 1610.0,
            device_pixel_ratio: 1.25,
            floor_y: 1588.0,
            background_path: "background.png".to_string(),
            objects: vec![
                // Card-sized button at y=684.5 (like a button-group button in a real dashboard)
                ArenaObject::from_mapping(
                    18,
                    button_mapping,
                    Rect::new(476.95, 684.5, 206.9, 231.1),
                    None,
                    None,
                    Some("Mine plan".to_string()),
                ),
                // Main data table at y=997.6
                ArenaObject::from_mapping(
                    41,
                    table_mapping,
                    Rect::new(900.0, 997.6, 1200.0, 612.4),
                    None,
                    None,
                    Some("What is published".to_string()),
                ),
            ],
        };

        let mut state = MatchState::new(
            dashboard_like,
            Department::Engineering,
            Department::Finance,
            false,
        );
        state.phase = RoundPhase::Fighting;

        // Card-sized button (id 18) was auto-promoted to a solid one-way platform
        assert!(state.objects[0].data.physics.solid);
        assert!(state.objects[0].data.physics.one_way_top);

        let floor_y = state.effective_floor_y();

        // 1. Single jump from the floor lands on the data table (id 41)!
        let table_center_x = state.objects[1].data.rect.center().x;
        state.fighters[0].pos = Vec2::new(table_center_x, floor_y);
        state.tick(
            RawInput {
                up: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..75 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[0].grounded);
        assert_eq!(state.fighters[0].standing_on_object, Some(41));

        // 2. Double-tap Down (`S`, release, `S`) drops back down to the floor!
        state.tick(
            RawInput {
                down: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        state.tick(RawInput::default(), RawInput::default());
        state.tick(
            RawInput {
                down: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..70 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[0].grounded);
        assert_eq!(state.fighters[0].standing_on_object, None);

        // 3. Double jump from the floor lands right on top of the upper module card (id 18)!
        let card_center_x = state.objects[0].data.rect.center().x;
        state.fighters[0].pos = Vec2::new(card_center_x, floor_y);
        state.tick(
            RawInput {
                up: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..24 {
            state.tick(RawInput::default(), RawInput::default());
        }
        // Trigger second jump near apex
        state.tick(
            RawInput {
                up: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..75 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[0].grounded);
        assert_eq!(state.fighters[0].standing_on_object, Some(18));
    }

    #[test]
    fn chart_bar_swings_as_melee_bat_and_shatters_into_uv_fragments_on_third_hit() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Finance,
            Department::Sales,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();

        // Place Finance next to histogram bar #2 (x=310..338)
        state.fighters[0].pos = Vec2::new(320.0, floor_y);
        state.fighters[1].pos = Vec2::new(405.0, floor_y); // 85px away: outside bare Light jab, inside BatLight!

        // Uproot the histogram bar as a 3-durability melee bat
        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        let prop = state.fighters[0].held_prop.expect("equipped melee bar");
        assert_eq!(prop.kind, HeldPropKind::MeleeBar);
        assert_eq!(prop.durability, 3);

        // Swing BatLight 3 times against P2 (keeping P2 within extended bat reach)
        for expected_remaining in [2u8, 1u8, 0u8] {
            state.fighters[0].pos = Vec2::new(320.0, floor_y);
            state.fighters[1].pos = Vec2::new(405.0, floor_y);
            state.fighters[1].hp = 1000.0;
            state.fighters[1].status = FighterStatus::Idle;

            let hp_before = state.fighters[1].hp;
            state.tick(
                RawInput {
                    light: true,
                    ..Default::default()
                },
                RawInput::default(),
            );
            for _ in 0..28 {
                state.tick(RawInput::default(), RawInput::default());
            }
            assert!(
                state.fighters[1].hp < hp_before,
                "extended-reach bat swing should connect at 85px"
            );
            if expected_remaining > 0 {
                assert_eq!(
                    state.fighters[0].held_prop.map(|p| p.durability),
                    Some(expected_remaining)
                );
            } else {
                // 3rd hit shatters the bar into UV-sliced fragments!
                assert!(state.fighters[0].held_prop.is_none());
                assert!(
                    state.fragments.len() >= 3,
                    "shattered bar should spawn UV-sliced DomFragments"
                );
                let uv_area: f32 = state
                    .fragments
                    .iter()
                    .filter(|f| f.object_id == 2)
                    .map(|f| f.uv_rect.w * f.uv_rect.h)
                    .sum();
                assert!(
                    (uv_area - 1.0).abs() < 1e-3,
                    "UV sub-quads must partition [0,1]x[0,1] cleanly, got {uv_area}"
                );
            }
        }
    }

    #[test]
    fn thrown_prop_and_broken_table_shatter_into_bouncing_uv_fragments() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Finance,
            Department::Engineering,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();

        // Place Finance right next to destructible data table #3 (x=620..880, hp=120)
        state.fighters[0].pos = Vec2::new(720.0, floor_y);
        state.fighters[1].pos = Vec2::new(1120.0, floor_y);

        // Two Finance Q4 Audit Slams (Heavy) crack and shatter the 120 HP table!
        for _ in 0..2 {
            state.tick(
                RawInput {
                    heavy: true,
                    ..Default::default()
                },
                RawInput::default(),
            );
            for _ in 0..42 {
                state.tick(RawInput::default(), RawInput::default());
            }
        }
        assert!(!state.objects[2].intact, "table #3 should be smashed");
        let table_frags: Vec<_> = state
            .fragments
            .iter()
            .filter(|f| f.object_id == 3)
            .collect();
        assert!(
            table_frags.len() >= 6,
            "broken table should spawn UV-sliced DomFragments"
        );

        // Step another 45 frames so falling fragments bounce on the arena floor
        for _ in 0..45 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(
            state.fragments.iter().any(|f| f.bounces >= 1),
            "UV fragments should physically bounce on the floor/platforms"
        );
    }

    #[test]
    fn oversized_chart_container_cannot_be_grabbed_whole_and_individual_bar_is_picked() {
        let cfg = MappingConfig::default_heuristic();
        let mut chart_wrapper = ArenaObject::from_mapping(
            33,
            &cfg.mappings[1],
            Rect::new(1887.0, 548.0, 1172.5, 555.8),
            None,
            None,
            Some("Trucks needed and installed".to_string()),
        );
        chart_wrapper.physics.detach_on_grab = true;

        let single_bar = ArenaObject::from_mapping(
            73,
            &cfg.mappings[2],
            Rect::new(1978.0, 728.0, 61.0, 327.0),
            None,
            None,
            Some("2027M01 Trucks Bar".to_string()),
        );

        let manifest = StageManifest {
            title: "Acme Fleet Chart".to_string(),
            source_url: "https://acme.example/pages/mine-fleet".to_string(),
            viewport_width: 3072.0,
            viewport_height: 1610.0,
            device_pixel_ratio: 1.25,
            floor_y: 1588.0,
            background_path: "background.png".to_string(),
            objects: vec![chart_wrapper, single_bar],
        };

        let mut state = MatchState::new(
            manifest,
            Department::Engineering,
            Department::Finance,
            false,
        );
        state.phase = RoundPhase::Fighting;

        // Normalization must disable detach_on_grab on the huge 1172x555 chart container!
        assert!(!state.objects[0].data.physics.detach_on_grab);
        assert!(state.objects[1].data.physics.detach_on_grab);
        assert!(state.objects[1].data.is_melee_bar());

        // Position P1 right at the bottom of the chart bar and press Grab
        let bar_rect = state.objects[1].data.rect;
        state.fighters[0].pos = Vec2::new(bar_rect.center().x, bar_rect.bottom() + 20.0);
        state.fighters[0].grounded = false;

        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );

        // Chart container (id 33) stays 100% intact; individual bar (id 73) is equipped as MeleeBar!
        assert!(state.objects[0].intact);
        assert!(!state.objects[1].intact);
        assert_eq!(state.fighters[0].held_prop_id(), Some(73));
        assert_eq!(
            state.fighters[0].held_prop.map(|p| p.kind),
            Some(HeldPropKind::MeleeBar)
        );
    }

    #[test]
    fn q4_audit_slam_dislodges_dom_prop_into_box2d_and_swat_launches_it_into_opponent() {
        let mut manifest = sample_manifest();
        // Keep only histogram bar #2 on an open floor so no table blocks the swat lane
        manifest.objects.retain(|o| o.id == 2);

        let mut state = MatchState::new(manifest, Department::Finance, Department::Sales, false);
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();

        // Position Finance near histogram bar #2 (x=310..338) and P2 further right
        state.fighters[0].pos = Vec2::new(255.0, floor_y);
        state.fighters[1].pos = Vec2::new(560.0, floor_y);

        // Trigger Finance Heavy (Q4 Audit Slam) -> shockwave dislodges bar #2 into Box2D!
        state.tick(
            RawInput {
                heavy: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..55 {
            state.tick(RawInput::default(), RawInput::default());
        }

        let bar = state
            .objects
            .iter()
            .find(|o| o.data.id == 2)
            .expect("bar #2 exists");
        assert!(bar.intact, "dislodged bar remains intact and interactive");
        assert!(
            bar.dislodged,
            "Q4 Audit Slam should dislodge nearby bar into Box2D"
        );
        assert!(
            (bar.dynamic_pos - bar.original_rect().center()).length() > 12.0,
            "Box2D rigid body should tumble away from its original DOM slot"
        );
        assert!(
            bar.dynamic_pos.y <= floor_y + 1.0,
            "Box2D floor collider must support the loose DOM prop"
        );

        // Position P1 just behind the loose Box2D bar and P2 directly ahead, then swat it!
        let bar_pos = bar.dynamic_pos;
        state.fighters[0].pos = Vec2::new(bar_pos.x - 52.0, floor_y);
        state.fighters[0].status = FighterStatus::Idle;
        state.fighters[1].pos = Vec2::new(bar_pos.x + 150.0, floor_y);
        state.fighters[1].status = FighterStatus::Idle;
        let p2_hp_before = state.fighters[1].hp;

        state.tick(
            RawInput {
                light: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        for _ in 0..35 {
            state.tick(RawInput::default(), RawInput::default());
        }

        assert!(
            state.fighters[1].hp < p2_hp_before,
            "swatted Box2D loose DOM prop should slam into P2 and deal impact damage"
        );
    }

    #[test]
    fn thrown_box2d_prop_ricochets_off_viewport_wall_and_clone_is_deterministic() {
        let cfg = MappingConfig::default_heuristic();
        let button_mapping = &cfg.mappings[3];
        let mut manifest = sample_manifest();
        manifest.objects.push(ArenaObject::from_mapping(
            9,
            button_mapping,
            Rect::new(1120.0, 595.0, 64.0, 34.0),
            None,
            None,
            Some("Export CSV".to_string()),
        ));

        let mut state = MatchState::new(
            manifest,
            Department::Engineering,
            Department::HrLegal,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();

        // P1 stands near the right wall next to "Export CSV" button #9, facing right
        state.fighters[0].pos = Vec2::new(1130.0, floor_y);
        state.fighters[1].pos = Vec2::new(1240.0, floor_y);

        // Grab button #9
        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        assert_eq!(state.fighters[0].held_prop_id(), Some(9));

        // Release Grab for 1 frame, keep P2 airborne to the right so P1 stays facing the right wall, then yeet!
        state.tick(RawInput::default(), RawInput::default());
        state.fighters[1].pos = Vec2::new(1230.0, 260.0);
        state.fighters[1].grounded = false;
        state.fighters[0].facing = Facing::Right;
        // Hold Grab until the meter is near the top, then release for a strong Worms-style throw
        for _ in 0..=crate::fighter::MAX_THROW_CHARGE_FRAMES + 2 {
            if !state.projectiles.is_empty() {
                break;
            }
            let charged = state.fighters[0]
                .throw_charge_ratio()
                .is_some_and(|p| p >= 0.9);
            // Keep P2 parked high above so it neither intercepts the throw nor flips P1's facing
            state.fighters[1].pos = Vec2::new(1230.0, 260.0);
            state.fighters[1].vel = Vec2::new(0.0, 0.0);
            state.tick(
                RawInput {
                    grab: !charged,
                    ..Default::default()
                },
                RawInput::default(),
            );
        }
        assert_eq!(state.projectiles.len(), 1);
        assert!(state.projectiles[0].vel.x > 0.0);

        // Clone mid-flight to verify Box2D world snapshot cloning is bit-identical!
        let mut cloned = state.clone();

        let mut saw_ricochet = false;
        for _ in 0..30 {
            state.tick(RawInput::default(), RawInput::default());
            cloned.tick(RawInput::default(), RawInput::default());
            if let Some(p) = state.projectiles.first()
                && p.bounces >= 1
                && p.vel.x < -50.0
            {
                saw_ricochet = true;
            }
        }
        assert!(
            saw_ricochet,
            "thrown Box2D UI card should physically ricochet off the viewport wall"
        );
        assert_eq!(state.projectiles.len(), cloned.projectiles.len());
        if let (Some(a), Some(b)) = (state.projectiles.first(), cloned.projectiles.first()) {
            assert_eq!(
                a.pos, b.pos,
                "cloned Box2D simulation must stay bit-identical"
            );
            assert_eq!(a.rotation, b.rotation);
        }
    }

    #[test]
    fn kinematic_fighter_dash_physically_kicks_resting_box2d_debris() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Engineering,
            Department::Sales,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(380.0, floor_y);
        state.fighters[1].pos = Vec2::new(980.0, floor_y);

        // Spawn a cluster of Box2D UV-sliced shards ahead of P1 and let them settle on the floor
        state.spawn_uv_shatter(
            1,
            Vec2::new(520.0, floor_y - 30.0),
            Vec2::new(90.0, 48.0),
            0.0,
            Vec2::ZERO,
            8,
        );
        for _ in 0..95 {
            state.tick(RawInput::default(), RawInput::default());
        }
        let speed_before_dash: f32 = state
            .fragments
            .iter()
            .map(|f| f.vel.length())
            .fold(0.0, f32::max);
        assert!(
            speed_before_dash < 35.0,
            "Box2D debris pile should settle onto the floor, max speed was {speed_before_dash}"
        );

        // Double-tap Right so Engineering dashes right through the debris pile!
        state.fighters[0].pos = Vec2::new(470.0, floor_y);
        state.tick(
            RawInput {
                right: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        state.tick(RawInput::default(), RawInput::default());
        state.tick(
            RawInput {
                right: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        let mut kicked_max_speed = 0.0f32;
        for _ in 0..14 {
            state.tick(RawInput::default(), RawInput::default());
            for f in &state.fragments {
                kicked_max_speed = kicked_max_speed.max(f.vel.length());
            }
        }
        assert!(
            kicked_max_speed > 120.0,
            "kinematic fighter capsule dash should physically kick Box2D shards (got {kicked_max_speed})"
        );
    }

    #[test]
    fn destructible_table_ignores_thrown_projectiles_and_only_breaks_from_melee() {
        let cfg = MappingConfig::default_heuristic();
        let button_mapping = &cfg.mappings[3];
        let table_mapping = &cfg.mappings[4];

        let manifest = StageManifest {
            title: "Melee-Only Table Test".to_string(),
            source_url: "https://acme.example/table".to_string(),
            viewport_width: 1280.0,
            viewport_height: 720.0,
            device_pixel_ratio: 1.0,
            floor_y: 660.0,
            background_path: "background.png".to_string(),
            objects: vec![
                ArenaObject::from_mapping(
                    1,
                    button_mapping,
                    Rect::new(280.0, 600.0, 80.0, 32.0),
                    None,
                    None,
                    Some("Submit".to_string()),
                ),
                // Tall destructible table directly between P1 (x=290) and P2 (x=940)
                ArenaObject::from_mapping(
                    2,
                    table_mapping,
                    Rect::new(490.0, 480.0, 300.0, 175.0),
                    None,
                    None,
                    Some("Reconciliation Table".to_string()),
                ),
            ],
        };

        let mut state =
            MatchState::new(manifest, Department::Engineering, Department::Sales, false);
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(290.0, floor_y);
        state.fighters[1].pos = Vec2::new(920.0, floor_y);

        let table_max_hp = state.objects[1].hp;
        let p2_hp_before = state.fighters[1].hp;

        // P1 grabs button #1 and fires a flat full-charge throw straight through table #2 at P2!
        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        assert_eq!(state.fighters[0].held_prop_id(), Some(1));
        state.tick(RawInput::default(), RawInput::default());

        let flat_aim = RawInput {
            grab: true,
            stick_x: 124,
            stick_y: 26,
            ..Default::default()
        };
        for _ in 0..=crate::fighter::MAX_THROW_CHARGE_FRAMES + 1 {
            let charged = state.fighters[0]
                .throw_charge_ratio()
                .is_some_and(|p| p >= 0.9);
            let input = RawInput {
                grab: !charged,
                ..flat_aim
            };
            state.tick(input, RawInput::default());
            if !state.projectiles.is_empty() {
                break;
            }
        }
        assert_eq!(state.projectiles.len(), 1);

        for _ in 0..60 {
            state.tick(RawInput::default(), RawInput::default());
        }

        // Table #2 was NOT damaged or hit by the projectile, and P2 behind the table took the hit!
        assert!(state.objects[1].intact);
        assert_eq!(
            state.objects[1].hp, table_max_hp,
            "thrown projectiles must pass through destructible tables without damaging them"
        );
        assert!(
            state.fighters[1].hp < p2_hp_before,
            "thrown projectile must not be intercepted by the destructible table"
        );

        // Standing on top of table #2 and using Light melee punches damages and breaks it!
        state.fighters[0].pos = Vec2::new(620.0, 480.0);
        state.fighters[0].grounded = true;
        state.fighters[0].standing_on_object = Some(2);
        for _ in 0..6 {
            if !state.objects[1].intact {
                break;
            }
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
        }
        assert!(
            !state.objects[1].intact,
            "melee Light attacks should destroy the destructible table"
        );
    }

    #[test]
    fn broken_table_drops_contained_cells_into_persistent_floor_pile_for_players_to_use() {
        let cfg = MappingConfig::default_heuristic();
        let button_mapping = &cfg.mappings[3];
        let table_mapping = &cfg.mappings[4];

        let table_rect = Rect::new(480.0, 430.0, 300.0, 130.0);
        let mut objects = vec![
            ArenaObject::from_mapping(
                10,
                table_mapping,
                table_rect,
                Some("sprites/table_10.png".to_string()),
                None,
                Some("Allocation Grid".to_string()),
            ),
            // An existing mapped button physically inside the table (auto-parented!)
            ArenaObject::from_mapping(
                11,
                button_mapping,
                Rect::new(500.0, 442.0, 84.0, 24.0),
                None,
                None,
                Some("Department".to_string()),
            ),
        ];
        // Plus 5 contained text-box / table cells inside table #10
        for i in 0..5u32 {
            let col = (i % 3) as f32;
            let row = (i / 3) as f32;
            let cx = 500.0 + col * 92.0;
            let cy = 478.0 + row * 34.0;
            objects.push(ArenaObject::contained_cell(
                100 + i,
                10,
                Rect::new(cx, cy, 78.0, 24.0),
                10,
                Rect::new(0.1 * col, 0.3 + 0.25 * row, 0.25, 0.2),
                None,
                Some(format!("Cell #{i}")),
            ));
        }

        let manifest = StageManifest {
            title: "Table Drop Pile Test".to_string(),
            source_url: "https://acme.example/grid".to_string(),
            viewport_width: 1280.0,
            viewport_height: 720.0,
            device_pixel_ratio: 1.0,
            floor_y: 660.0,
            background_path: "background.png".to_string(),
            objects,
        };

        let mut state =
            MatchState::new(manifest, Department::Engineering, Department::Sales, false);
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();

        // All 6 contained items (auto-parented button #11 + cells 100..=104) start locked inside table #10
        let child_ids: Vec<u32> = state
            .objects
            .iter()
            .filter(|o| o.data.parent_id == Some(10))
            .map(|o| o.data.id)
            .collect();
        assert_eq!(child_ids.len(), 6);
        assert!(
            state
                .objects
                .iter()
                .filter(|o| o.data.parent_id == Some(10))
                .all(|o| o.locked_in_parent && !o.dislodged)
        );

        // Pressing Grab next to the intact table cannot rip locked cells out prematurely
        state.fighters[0].pos = Vec2::new(515.0, 500.0);
        state.fighters[0].grounded = false;
        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        assert!(state.fighters[0].held_prop.is_none());

        // Stand on the table ledge and smash it with two Heavy melee attacks!
        state.fighters[0].pos = Vec2::new(580.0, table_rect.top());
        state.fighters[0].grounded = true;
        state.fighters[0].standing_on_object = Some(10);
        state.fighters[1].pos = Vec2::new(1060.0, floor_y);

        for _ in 0..2 {
            state.tick(
                RawInput {
                    heavy: true,
                    ..Default::default()
                },
                RawInput::default(),
            );
            for _ in 0..32 {
                state.tick(RawInput::default(), RawInput::default());
            }
        }
        assert!(!state.objects[0].intact, "table #10 must be destroyed");

        // Run 250 more ticks (>4s, longer than any fragment TTL!) to verify the dropped objects
        // do NOT disappear and settle into a physical pile on the floor.
        for _ in 0..250 {
            state.tick(RawInput::default(), RawInput::default());
        }

        let dropped_children: Vec<_> = state
            .objects
            .iter()
            .filter(|o| o.data.parent_id == Some(10))
            .collect();
        assert_eq!(dropped_children.len(), 6);
        for child in &dropped_children {
            assert!(
                child.intact && child.dislodged && !child.locked_in_parent,
                "dropped cell {} disappeared or failed to dislodge",
                child.data.id
            );
            assert!(
                child.dynamic_pos.y > 580.0 && child.dynamic_pos.y <= floor_y + 2.0,
                "dropped cell {} should settle near floor_y={floor_y}, got y={}",
                child.data.id,
                child.dynamic_pos.y
            );
            assert!(
                child.dynamic_vel.length() < 35.0,
                "pile should come to rest on the floor"
            );
        }

        // Walk P1 up to the floor pile, pick up a dropped cell, and throw it into P2!
        let pile_x = dropped_children[0].dynamic_pos.x;
        state.fighters[0].pos = Vec2::new(pile_x, floor_y);
        state.fighters[0].status = FighterStatus::Idle;
        state.fighters[1].pos = Vec2::new((pile_x + 300.0).min(1180.0), floor_y);
        let p2_hp_before = state.fighters[1].hp;

        state.tick(
            RawInput {
                grab: true,
                ..Default::default()
            },
            RawInput::default(),
        );
        let picked_id = state.fighters[0]
            .held_prop_id()
            .expect("player should pick up a dropped cell from the floor pile");
        assert!(child_ids.contains(&picked_id));

        state.tick(RawInput::default(), RawInput::default());
        let throw_aim = RawInput {
            grab: true,
            stick_x: 127,
            stick_y: 16,
            ..Default::default()
        };
        for _ in 0..24 {
            state.tick(throw_aim, RawInput::default());
        }
        state.tick(RawInput::default(), RawInput::default());
        assert_eq!(state.projectiles.len(), 1);

        for _ in 0..45 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(
            state.fighters[1].hp < p2_hp_before,
            "thrown table cell from the floor pile should hit and damage P2"
        );
    }

    /// A free-for-all past the round intro, everyone standing on an empty floor.
    fn free_for_all(depts: &[Department]) -> MatchState {
        let mut manifest = sample_manifest();
        manifest.objects.clear();
        let mut state = MatchState::with_players(manifest, depts, false);
        state.phase = RoundPhase::Fighting;
        state
    }

    fn press(f: impl Fn(&mut RawInput)) -> RawInput {
        let mut i = RawInput::default();
        f(&mut i);
        i
    }

    #[test]
    fn four_players_spawn_apart_and_move_independently() {
        let mut state = free_for_all(&[Department::Sales; 4]);
        let start: Vec<f32> = state.fighters.iter().map(|f| f.pos.x).collect();
        assert!(start.windows(2).all(|w| w[1] - w[0] > 150.0), "{start:?}");
        let right = press(|i| i.right = true);
        let left = press(|i| i.left = true);
        for _ in 0..10 {
            state.tick_players(&[right, RawInput::default(), left, right]);
        }
        let moved: Vec<f32> = state
            .fighters
            .iter()
            .zip(&start)
            .map(|(f, x)| f.pos.x - x)
            .collect();
        assert!(moved[0] > 5.0 && moved[1] == 0.0 && moved[2] < -5.0 && moved[3] > 5.0);
    }

    #[test]
    fn free_for_all_round_ends_only_with_one_fighter_left() {
        let mut state = free_for_all(&[Department::Sales; 4]);
        for out in [0usize, 2] {
            state.fighters[out].hp = 0.0;
            state.tick_players(&[]);
            assert_eq!(state.phase, RoundPhase::Fighting);
            assert_eq!(state.fighters[out].status, FighterStatus::Ko);
        }
        // Fighters who are out stay out, whatever they press.
        for _ in 0..90 {
            state.tick_players(&[press(|i| i.right = true); 3]);
        }
        assert_eq!(state.fighters[0].status, FighterStatus::Ko);
        state.fighters[3].hp = 0.0;
        state.tick_players(&[]);
        assert!(matches!(
            state.phase,
            RoundPhase::RoundOver {
                winner_slot: Some(1),
                ..
            }
        ));
        assert_eq!(state.fighters[1].rounds_won, 1);
    }

    #[test]
    fn rounds_have_no_time_limit() {
        let mut state = free_for_all(&[Department::Sales; 3]);
        state.fighters[0].hp *= 0.5;
        for _ in 0..120 * 60 {
            state.tick_players(&[]);
        }
        assert_eq!(state.phase, RoundPhase::Fighting);
    }

    #[test]
    fn last_fighters_going_down_together_is_a_draw() {
        let mut state = free_for_all(&[Department::Sales; 3]);
        for f in &mut state.fighters {
            f.hp = 0.0;
        }
        state.tick_players(&[]);
        assert!(matches!(
            state.phase,
            RoundPhase::RoundOver {
                winner_slot: None,
                ..
            }
        ));
        assert!(state.fighters.iter().all(|f| f.rounds_won == 0));
    }

    #[test]
    fn stick_picks_who_to_face_when_surrounded() {
        let mut state = free_for_all(&[Department::Sales; 3]);
        for (slot, x) in [(0, 600.0), (1, 450.0), (2, 700.0)] {
            state.fighters[slot].pos.x = x;
        }
        state.tick_players(&[]);
        assert_eq!(state.fighters[0].facing, Facing::Right, "nearest is P3");
        state.tick_players(&[press(|i| i.left = true)]);
        assert_eq!(state.fighters[0].facing, Facing::Left);
        assert_eq!(state.target_of(0), 1);
        // Backing away from everyone keeps facing them, so blocking still works.
        state.tick_players(&[RawInput::default(), press(|i| i.left = true)]);
        assert_eq!(state.fighters[1].facing, Facing::Right);
    }

    #[test]
    fn one_swing_hits_every_opponent_in_reach_but_a_grab_takes_one() {
        let mut state =
            free_for_all(&[Department::Corporate, Department::Sales, Department::Sales]);
        let line_up = |state: &mut MatchState| {
            for (slot, x) in [(0, 500.0), (1, 548.0), (2, 550.0)] {
                state.fighters[slot].pos.x = x;
            }
        };
        // Overlapping fighters get pushed apart, so hold them in place until the swing lands.
        for t in 0..12 {
            line_up(&mut state);
            state.tick_players(&[press(|i| i.light = t == 0)]);
        }
        for slot in [1, 2] {
            assert!(
                state.fighters[slot].hp < state.fighters[slot].max_hp,
                "P{}",
                slot + 1
            );
        }

        state.start_round();
        state.phase = RoundPhase::Fighting;
        for t in 0..20 {
            if !matches!(
                state.fighters[0].status,
                FighterStatus::CarryingFighter { .. }
            ) {
                line_up(&mut state);
            }
            state.tick_players(&[press(|i| i.special = t == 0)]);
        }
        let carried = state
            .fighters
            .iter()
            .filter(|f| matches!(f.status, FighterStatus::Carried { by: 0 }))
            .count();
        assert_eq!(carried, 1);
    }

    #[test]
    fn restart_can_change_the_number_of_players() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Sales,
            Department::Finance,
            true,
        );
        assert!(state.is_cpu(1));
        state.restart_with_players(&[Department::Sales; 4]);
        assert_eq!((state.fighters.len(), state.buffers.len()), (4, 4));
        assert!(!state.is_cpu(1), "the CPU only plays two-fighter matches");
        for _ in 0..120 {
            state.tick_players(&[RawInput::default(); 4]);
        }
        state.restart_match(Department::Sales, Department::Finance);
        assert_eq!(state.fighters.len(), 2);
        state.tick(RawInput::default(), RawInput::default());
    }

    #[test]
    fn parses_object_effects_from_json() {
        let json = r#"{
          "mappings": [
            {
              "id": "bomb",
              "selector": ".bomb",
              "role": "hazard_prop",
              "physics": { "solid": true, "destructible": true, "hp": 60 },
              "interactions": {
                "effect": { "kind": "explode", "radius": 150, "damage": 45 }
              }
            },
            {
              "id": "ice",
              "selector": ".ice",
              "role": "projectile_ammo",
              "interactions": {
                "effect": { "kind": "freeze", "durationSecs": 2.0 }
              }
            },
            {
              "id": "mug",
              "selector": ".mug",
              "role": "projectile_ammo",
              "interactions": {
                "effect": { "kind": "fire", "durationSecs": 3.0, "damage": 20 }
              }
            },
            {
              "id": "globe",
              "selector": ".globe",
              "role": "projectile_ammo",
              "interactions": {
                "effect": { "kind": "invert_gravity", "durationSecs": 2.5 }
              }
            },
            {
              "id": "files",
              "selector": ".files",
              "role": "hazard_prop",
              "interactions": {
                "effect": { "kind": "slow", "durationSecs": 3.5 }
              }
            },
            {
              "id": "plunger",
              "selector": ".plunger",
              "role": "projectile_ammo",
              "interactions": {
                "effect": { "kind": "poison", "durationSecs": 4.0, "damage": 12 }
              }
            }
          ]
        }"#;
        let cfg = MappingConfig::from_json_str(json).expect("valid effects config");
        assert_eq!(cfg.mappings.len(), 6);
        assert_eq!(
            cfg.mappings[0].interactions.effect.as_ref().unwrap().kind,
            ObjectEffectKind::Explode
        );
        assert_eq!(
            cfg.mappings[1].interactions.effect.as_ref().unwrap().kind,
            ObjectEffectKind::Freeze
        );
        assert_eq!(
            cfg.mappings[2].interactions.effect.as_ref().unwrap().kind,
            ObjectEffectKind::Fire
        );
        assert_eq!(
            cfg.mappings[3].interactions.effect.as_ref().unwrap().kind,
            ObjectEffectKind::InvertGravity
        );
        assert_eq!(
            cfg.mappings[4].interactions.effect.as_ref().unwrap().kind,
            ObjectEffectKind::Slow
        );
        assert_eq!(
            cfg.mappings[5].interactions.effect.as_ref().unwrap().kind,
            ObjectEffectKind::Poison
        );
    }

    #[test]
    fn object_effects_apply_dot_slow_freeze_and_antigrav() {
        let mut state = MatchState::new(
            sample_manifest(),
            Department::Engineering,
            Department::Finance,
            false,
        );
        state.phase = RoundPhase::Fighting;
        let floor_y = state.effective_floor_y();
        state.fighters[0].pos = Vec2::new(400.0, floor_y);
        state.fighters[1].pos = Vec2::new(900.0, floor_y);

        // Burn & poison deal damage over time
        let hp0 = state.fighters[0].hp;
        state.fighters[0].burn_frames = 60;
        state.fighters[0].burn_dps = 30.0;
        state.fighters[0].poison_frames = 60;
        state.fighters[0].poison_dps = 20.0;
        for _ in 0..60 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[0].hp < hp0 - 40.0);

        // Invert gravity lifts fighter upward
        state.fighters[1].invert_gravity_frames = 40;
        let y0 = state.fighters[1].pos.y;
        for _ in 0..25 {
            state.tick(RawInput::default(), RawInput::default());
        }
        assert!(state.fighters[1].pos.y < y0 - 25.0);

        // Frozen stops horizontal movement
        state.fighters[0].status = FighterStatus::Frozen { frames_left: 60 };
        let x0 = state.fighters[0].pos.x;
        for _ in 0..20 {
            state.tick(
                RawInput {
                    right: true,
                    ..Default::default()
                },
                RawInput::default(),
            );
        }
        assert!((state.fighters[0].pos.x - x0).abs() < 1.0);
    }
}
