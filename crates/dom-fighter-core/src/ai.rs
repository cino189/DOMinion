use crate::config::ObjectRole;
use crate::fighter::{
    Department, FighterState, FighterStatus, HeldPropKind, MAX_THROW_CHARGE_FRAMES,
};
use crate::input::RawInput;
use crate::math::XorShift32;
use crate::sim::RuntimeArenaObject;

/// Rule-based arcade AI tailored to each corporate department archetype.
#[derive(Debug, Clone, Default)]
pub struct AiController {
    decision_cooldown: u8,
    grab_hold_frames: u8,
    cached_input: RawInput,
    pulse_buttons: RawInput,
}

impl AiController {
    pub fn next_input(
        &mut self,
        me: &FighterState,
        opp: &FighterState,
        objects: &[RuntimeArenaObject],
        rng: &mut XorShift32,
    ) -> RawInput {
        let dx = opp.pos.x - me.pos.x;
        let dy = opp.pos.y - me.pos.y;
        let dist_x = dx.abs();
        let toward_right = dx > 0.0;

        // Worms-style hold-to-charge: keep holding Grab until the desired throw power is reached!
        if self.grab_hold_frames > 0 {
            if me.held_prop.is_none()
                || matches!(
                    me.status,
                    FighterStatus::Hitstun { .. }
                        | FighterStatus::Knockdown { .. }
                        | FighterStatus::Ko
                )
            {
                self.grab_hold_frames = 0;
            } else {
                self.grab_hold_frames -= 1;
                // Aim the charged throw with the analog stick: a shallow lob toward the target,
                // steeper when they are above, flatter when they are below.
                let lift = if dy < -95.0 {
                    0.80
                } else if dy > 70.0 {
                    0.05
                } else {
                    0.34
                };
                let reach = if toward_right { 0.94 } else { -0.94 };
                return RawInput {
                    grab: self.grab_hold_frames > 0,
                    stick_x: RawInput::stick_axis(reach),
                    stick_y: RawInput::stick_axis(lift),
                    ..Default::default()
                };
            }
        }

        if self.decision_cooldown > 0 {
            self.decision_cooldown -= 1;
            // Button presses only pulse on the decision tick so the 6-frame input buffer
            // sees crisp rising edges instead of held buttons.
            let mut out = self.cached_input;
            out.light = false;
            out.heavy = false;
            out.special = false;
            out.grab = false;
            out.up = false;
            return out;
        }

        self.decision_cooldown = 5 + (rng.next_u32() % 6) as u8;
        let mut input = RawInput::default();
        let special_ok = me.special_ready();

        // Defensive reaction: block or parry when opponent is attacking up close!
        let opp_attacking = matches!(opp.status, FighterStatus::Attack { .. });
        if opp_attacking && dist_x < 145.0 && rng.next_f32() < 0.68 {
            if me.department == Department::HrLegal && special_ok && rng.next_f32() < 0.55 {
                input.special = true; // Policy Freeze parry!
            } else {
                // Hold away to block
                if toward_right {
                    input.left = true;
                } else {
                    input.right = true;
                }
            }
            self.cached_input = input;
            self.pulse_buttons = input;
            return input;
        }

        // If holding a ripped UI prop: swing chart bars as melee bats up close, or charge a Worms throw from range!
        if let Some(prop) = me.held_prop {
            // The meter bounces off the top, so stop a little short of it; only now and then go
            // for the perfect zone (the CPU's timing is exact, so it would otherwise always hit it).
            let max_hold = if dist_x > 420.0 && rng.next_f32() < 0.2 {
                MAX_THROW_CHARGE_FRAMES as f32
            } else {
                MAX_THROW_CHARGE_FRAMES as f32 - 4.0
            };
            let target_hold = ((dist_x - 80.0) / 560.0 * MAX_THROW_CHARGE_FRAMES as f32)
                .round()
                .clamp(4.0, max_hold) as u8;
            match prop.kind {
                HeldPropKind::MeleeBar => {
                    if dist_x < 112.0 && dy.abs() < 85.0 {
                        if rng.next_f32() < 0.55 {
                            input.light = true;
                        } else {
                            input.heavy = true;
                        }
                        self.cached_input = input;
                        return input;
                    } else if dist_x > 210.0 || (prop.durability == 1 && dist_x > 135.0) {
                        if toward_right {
                            input.right = true;
                        } else {
                            input.left = true;
                        }
                        input.grab = true;
                        self.grab_hold_frames = target_hold;
                        self.cached_input = input;
                        return input;
                    }
                }
                HeldPropKind::ThrowableCard => {
                    if dist_x > 85.0 {
                        if toward_right {
                            input.right = true;
                        } else {
                            input.left = true;
                        }
                        input.grab = true;
                        self.grab_hold_frames = target_hold;
                        self.cached_input = input;
                        return input;
                    }
                }
            }
        }

        // Opportunistically grab nearby UI projectile ammo (histogram bars / buttons / cards)!
        if me.held_prop.is_none() && dist_x > 110.0 && rng.next_f32() < 0.45 {
            let body = me.body_rect().expand(40.0);
            let near_ammo = objects.iter().any(|o| {
                o.intact
                    && !o.locked_in_parent
                    && (o.data.role == ObjectRole::ProjectileAmmo || o.data.physics.detach_on_grab)
                    && o.world_rect().intersects(body)
            });
            if near_ammo {
                input.grab = true;
                self.cached_input = input;
                return input;
            }
        }

        // Preferred melee spacing by archetype (all specials are close-quarters!)
        let preferred_range = match me.department {
            Department::Engineering => 68.0,
            Department::Sales => 64.0,
            Department::Finance => 82.0,
            Department::HrLegal => 76.0,
        };

        if dist_x > preferred_range + 26.0 {
            if toward_right {
                input.right = true;
            } else {
                input.left = true;
            }
            // Jump or double-jump onto dashboard platforms / toward elevated opponent
            let should_ground_jump = me.grounded && (dy < -55.0 || rng.next_f32() < 0.14);
            let should_air_jump =
                !me.grounded && me.air_jumps_left > 0 && me.vel.y > -60.0 && dy < -75.0;
            if should_ground_jump || should_air_jump {
                input.up = true;
            }
        } else if me.grounded
            && me.standing_on_object.is_some()
            && dy > 75.0
            && rng.next_f32() < 0.65
        {
            // Drop down through one-way platform when opponent is fighting below
            input.down = true;
            input.up = true;
        } else if !me.grounded && me.air_jumps_left > 0 && me.vel.y > -60.0 && dy < -95.0 {
            input.up = true;
        }

        // Offensive close-quarters move selection
        let roll = rng.next_f32();
        match me.department {
            Department::Engineering => {
                if dist_x < 88.0 {
                    if roll < 0.50 {
                        input.light = true;
                    } else if roll < 0.80 || !special_ok {
                        input.heavy = true;
                    } else {
                        input.special = true; // Hotfix Firewall
                    }
                } else if dist_x < 155.0 && special_ok && roll < 0.18 {
                    input.special = true;
                }
            }
            Department::Finance => {
                if dist_x < 122.0 {
                    if special_ok && roll < 0.30 {
                        input.special = true; // Forensic Audit golden ledger smash
                    } else if roll < 0.68 {
                        input.heavy = true; // Q4 Audit Slam ground tremor
                    } else {
                        input.light = true;
                    }
                }
            }
            Department::Sales => {
                if dist_x < 94.0 {
                    if special_ok && roll < 0.42 {
                        input.special = true; // Close the Deal command grab!
                    } else if roll < 0.74 {
                        input.light = true;
                    } else {
                        input.heavy = true;
                    }
                }
            }
            Department::HrLegal => {
                if dist_x < 98.0 {
                    if roll < 0.38 {
                        input.light = true;
                    } else if roll < 0.68 || !special_ok {
                        input.heavy = true;
                    } else if roll < 0.86 {
                        input.down = true;
                        input.special = true; // Cease & Desist gavel slam
                    } else {
                        input.special = true; // Policy Freeze counter stance
                    }
                }
            }
        }

        self.cached_input = input;
        input
    }
}
