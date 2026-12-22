use crate::config::ObjectRole;
use crate::fighter::{
    CARRY_MIN_FRAMES, Department, FighterState, FighterStatus, HeldPropKind,
    MAX_THROW_CHARGE_FRAMES, throw_power_for_frames,
};
use crate::input::RawInput;
use crate::math::XorShift32;
use crate::sim::{AdPopup, RuntimeArenaObject};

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
        popups: &[AdPopup],
        rng: &mut XorShift32,
    ) -> RawInput {
        let dx = opp.pos.x - me.pos.x;
        let dy = opp.pos.y - me.pos.y;
        let dist_x = dx.abs();
        let toward_right = dx > 0.0;

        // Corporate carrying the opponent: throw near the top of the power meter, pulsing Special
        // so the input buffer sees a fresh press.
        if let FighterStatus::CarryingFighter { frames, .. } = me.status {
            let ready = frames >= CARRY_MIN_FRAMES && throw_power_for_frames(frames) >= 0.82;
            return RawInput {
                special: ready && frames % 2 == 0,
                ..Default::default()
            };
        }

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

        // Defensive reaction: block when opponent is attacking up close!
        let opp_attacking = matches!(opp.status, FighterStatus::Attack { .. });
        if opp_attacking && dist_x < 145.0 && rng.next_f32() < 0.68 {
            // Hold away to block
            if toward_right {
                input.left = true;
            } else {
                input.right = true;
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
                HeldPropKind::ThrowableCard | HeldPropKind::Container => {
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
            Department::Corporate => 70.0,
            Department::Marketing => 72.0,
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

        // Offensive move selection
        let roll = rng.next_f32();

        // Covered in Marketing pop-ups: punch the one stuck over us out of the way.
        let swing_reach = me.body_rect().expand(40.0);
        let covered = popups
            .iter()
            .any(|p| p.owner != me.slot && p.target == me.slot && p.rect().intersects(swing_reach));
        if covered && dist_x > 110.0 && me.can_act() && roll < 0.35 {
            input.left = false;
            input.right = false;
            if roll < 0.12 {
                input.heavy = true;
            } else {
                input.light = true;
            }
            self.cached_input = input;
            return input;
        }

        let opp_open = !matches!(
            opp.status,
            FighterStatus::Knockdown { .. } | FighterStatus::Ko | FighterStatus::Carried { .. }
        );
        match me.department {
            Department::Engineering => {
                // Parallel Deploy is worth it with a few props around.
                let center = me.body_rect().center();
                let props_near = objects
                    .iter()
                    .filter(|o| {
                        o.intact
                            && !o.locked_in_parent
                            && o.grabbed_by.is_none()
                            && (o.data.role == ObjectRole::ProjectileAmmo
                                || o.data.physics.detach_on_grab)
                            && (o.world_rect().center() - center).length() <= 250.0
                    })
                    .count();
                if special_ok && props_near >= 2 && dist_x < 420.0 && roll < 0.35 {
                    input.special = true;
                } else if dist_x < 88.0 {
                    if roll < 0.55 {
                        input.light = true;
                    } else {
                        input.heavy = true;
                    }
                }
            }
            Department::Finance => {
                // Hostile Takeover when standing by a table/image; otherwise the Audit smash.
                let reach = me.body_rect().expand(50.0);
                let container_near = me.held_prop.is_none()
                    && objects.iter().any(|o| {
                        o.intact
                            && !o.dislodged
                            && !o.locked_in_parent
                            && o.data.is_destructible_container()
                            && o.world_rect().intersects(reach)
                    });
                if special_ok && container_near && roll < 0.5 {
                    input.special = true;
                } else if dist_x < 122.0 {
                    if special_ok && roll < 0.25 {
                        input.special = true; // Forensic Audit golden ledger smash
                    } else if roll < 0.68 {
                        input.heavy = true; // Q4 Audit Slam ground tremor
                    } else {
                        input.light = true;
                    }
                }
            }
            Department::Sales => {
                // Quick Question from mid range, then fight a confused opponent.
                if special_ok
                    && opp.confused_frames == 0
                    && opp_open
                    && dist_x < 360.0
                    && roll < 0.3
                {
                    input.special = true;
                } else if dist_x < 94.0 {
                    if roll < 0.6 {
                        input.light = true;
                    } else {
                        input.heavy = true;
                    }
                }
            }
            Department::HrLegal => {
                // Mandatory Training when close enough to punish the frozen opponent.
                let watching = matches!(opp.status, FighterStatus::ComplianceTraining { .. });
                if special_ok && opp_open && !watching && dist_x < 240.0 && roll < 0.3 {
                    input.special = true;
                } else if dist_x < 98.0 {
                    if watching || roll >= 0.45 {
                        input.heavy = true;
                    } else {
                        input.light = true;
                    }
                }
            }
            Department::Marketing => {
                // Limited Time Offer from range, then pressure while they can't see.
                let already_up = popups.iter().any(|p| p.owner == me.slot);
                if special_ok
                    && opp_open
                    && !already_up
                    && dist_x > 140.0
                    && dist_x < 520.0
                    && roll < 0.3
                {
                    input.special = true;
                } else if dist_x < 96.0 {
                    if roll < 0.62 {
                        input.light = true;
                    } else {
                        input.heavy = true;
                    }
                }
            }
            Department::Corporate => {
                if dist_x < 92.0 {
                    if special_ok && opp_open && roll < 0.45 {
                        input.special = true; // Restructuring command grab
                    } else if roll < 0.75 {
                        input.light = true;
                    } else {
                        input.heavy = true;
                    }
                }
            }
        }

        self.cached_input = input;
        input
    }
}
