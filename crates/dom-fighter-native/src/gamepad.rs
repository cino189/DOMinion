//! Gamepad support (Xbox, PlayStation, Switch Pro and other SDL-mapped controllers) via `gilrs`.
//!
//! Each controller gets a seat (player slot), in connection order. With enough controllers for
//! everyone they take P1, P2, … in order. In a 3-4 player match with fewer, they take the last
//! seats first, because the two keyboard layouts can only play P1 and P2. A seat is kept until the
//! controller disconnects or the number of players changes. Gamepad input is OR-ed with the
//! keyboard, so both always work at the same time.
//!
//! Default layout (Xbox naming):
//! - Left stick / D-pad: move, crouch, jump (up)
//! - A: jump · X: light · Y: heavy · B: special · LB/RB/RT: rip & throw DOM element
//! - Start: rematch · Back/View: toggle 1P vs CPU / local 2P
//!
//! Menus: stick / D-pad to move, A or Start to confirm, B or Back to go back.

use crate::menu::MenuInput;
use dom_fighter_core::{RawInput, MAX_PLAYERS};
use gilrs::{Axis, Button, EventType, GamepadId, Gilrs};

const STICK_THRESHOLD: f32 = 0.5;

/// One-shot menu actions triggered from a controller this frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct PadHotkeys {
    pub rematch: bool,
    pub toggle_ai: bool,
    /// Per-player menu presses (edges only), indexed by player slot.
    pub menu: [MenuInput; MAX_PLAYERS],
    /// Menu presses from every connected controller, including those without a seat.
    pub menu_any: MenuInput,
}

impl PadHotkeys {
    fn add_menu(&mut self, seat: Option<usize>, m: MenuInput) {
        self.menu_any = self.menu_any.merge(m);
        if let Some(slot) = seat {
            self.menu[slot] = self.menu[slot].merge(m);
        }
    }
}

struct Pad {
    id: GamepadId,
    /// Player slot this controller drives; `None` when every seat was taken.
    seat: Option<usize>,
    /// Stick direction held last frame (left, right, up, down), for menu edge detection.
    prev_stick: [bool; 4],
}

pub struct Gamepads {
    gilrs: Option<Gilrs>,
    /// Connected controllers, in connection order.
    pads: Vec<Pad>,
    /// Seats up for grabs in the current mode.
    players: usize,
}

/// Seats for `pads` controllers in a `players`-player match, in connection order.
fn initial_seats(players: usize, pads: usize) -> Vec<usize> {
    let pads = pads.min(players);
    let first = if players > 2 { players - pads } else { 0 };
    (first..first + pads).collect()
}

/// The seat a controller connecting later takes: one no keyboard can play if possible.
fn next_seat(players: usize, taken: &[usize]) -> Option<usize> {
    let mut free = (0..players).filter(|s| !taken.contains(s));
    if players > 2 {
        free.next_back()
    } else {
        free.next()
    }
}

impl Gamepads {
    pub fn new() -> Self {
        let gilrs = match Gilrs::new() {
            Ok(g) => Some(g),
            Err(gilrs::Error::NotImplemented(g)) => {
                eprintln!("gamepad: platform not supported, controllers disabled");
                Some(g)
            }
            Err(e) => {
                eprintln!("gamepad: failed to initialise ({e}), controllers disabled");
                None
            }
        };
        let mut pads = Self {
            gilrs,
            pads: Vec::new(),
            players: 2,
        };
        let connected: Vec<GamepadId> = pads
            .gilrs
            .as_ref()
            .map(|g| g.gamepads().map(|(id, _)| id).collect())
            .unwrap_or_default();
        for id in connected {
            pads.assign(id);
        }
        pads
    }

    /// Sets how many players there are, handing out the seats again if that changed.
    pub fn set_players(&mut self, players: usize) {
        if players == self.players {
            return;
        }
        self.players = players;
        let mut seats = initial_seats(players, self.pads.len()).into_iter();
        for pad in &mut self.pads {
            pad.seat = seats.next();
            if let (Some(slot), Some(g)) = (pad.seat, &self.gilrs) {
                let name = g.gamepad(pad.id).name().to_string();
                eprintln!("gamepad: '{name}' assigned to P{}", slot + 1);
            }
        }
    }

    /// Which player slots have a controller.
    pub fn seated(&self) -> [bool; MAX_PLAYERS] {
        std::array::from_fn(|slot| self.pads.iter().any(|p| p.seat == Some(slot)))
    }

    fn assign(&mut self, id: GamepadId) {
        if self.pads.iter().any(|p| p.id == id) {
            return;
        }
        let Some(g) = &self.gilrs else {
            return;
        };
        let pad = g.gamepad(id);
        // Keyboards and mice often expose extra evdev nodes (e.g. "… System Control") that gilrs
        // reports as gamepads. Real controllers have a stick or face buttons; skip anything with
        // neither so it can't take a player slot.
        let looks_like_pad = pad.axis_code(Axis::LeftStickX).is_some()
            || pad.button_code(Button::South).is_some()
            || pad.button_code(Button::DPadUp).is_some();
        if !looks_like_pad {
            eprintln!(
                "gamepad: ignoring '{}' (not a recognised controller)",
                pad.name()
            );
            return;
        }
        let taken: Vec<usize> = self.pads.iter().filter_map(|p| p.seat).collect();
        let seat = next_seat(self.players, &taken);
        match seat {
            Some(slot) => eprintln!("gamepad: '{}' assigned to P{}", pad.name(), slot + 1),
            None => eprintln!("gamepad: '{}' connected, no free player slot", pad.name()),
        }
        self.pads.push(Pad {
            id,
            seat,
            prev_stick: [false; 4],
        });
    }

    fn release(&mut self, id: GamepadId) {
        if let Some(i) = self.pads.iter().position(|p| p.id == id) {
            match self.pads.remove(i).seat {
                Some(slot) => eprintln!("gamepad: P{} controller disconnected", slot + 1),
                None => eprintln!("gamepad: spare controller disconnected"),
            }
        }
    }

    /// Drain pending controller events and return the held state for each player slot,
    /// plus any menu hotkeys pressed this frame.
    pub fn poll(&mut self) -> ([RawInput; MAX_PLAYERS], PadHotkeys) {
        let mut hotkeys = PadHotkeys::default();
        let mut inputs = [RawInput::default(); MAX_PLAYERS];

        let mut events = Vec::new();
        if let Some(g) = self.gilrs.as_mut() {
            while let Some(ev) = g.next_event() {
                events.push(ev);
            }
        }
        for ev in events {
            match ev.event {
                EventType::Connected => self.assign(ev.id),
                EventType::Disconnected => self.release(ev.id),
                EventType::ButtonPressed(button, _) => {
                    match button {
                        Button::Start => hotkeys.rematch = true,
                        Button::Select => hotkeys.toggle_ai = true,
                        _ => {}
                    }
                    if let Some(pad) = self.pads.iter().find(|p| p.id == ev.id) {
                        let mut m = MenuInput::default();
                        match button {
                            Button::DPadLeft => m.left = true,
                            Button::DPadRight => m.right = true,
                            Button::DPadUp => m.up = true,
                            Button::DPadDown => m.down = true,
                            Button::South | Button::Start => m.confirm = true,
                            Button::East | Button::Select => m.back = true,
                            _ => {}
                        }
                        hotkeys.add_menu(pad.seat, m);
                    }
                }
                _ => {}
            }
        }

        let Some(g) = self.gilrs.as_ref() else {
            return (inputs, hotkeys);
        };
        for entry in &mut self.pads {
            let Some(pad) = g.connected_gamepad(entry.id) else {
                continue;
            };
            let x = pad.value(Axis::LeftStickX);
            let y = pad.value(Axis::LeftStickY); // positive = up in gilrs
            let pressed = |b: Button| pad.is_pressed(b);

            let stick = [
                x <= -STICK_THRESHOLD,
                x >= STICK_THRESHOLD,
                y >= STICK_THRESHOLD,
                y <= -STICK_THRESHOLD,
            ];
            let prev = std::mem::replace(&mut entry.prev_stick, stick);
            let edge = |i: usize| stick[i] && !prev[i];
            hotkeys.add_menu(
                entry.seat,
                MenuInput {
                    left: edge(0),
                    right: edge(1),
                    up: edge(2),
                    down: edge(3),
                    ..Default::default()
                },
            );

            let Some(slot) = entry.seat else {
                continue;
            };
            inputs[slot] = RawInput {
                left: x <= -STICK_THRESHOLD || pressed(Button::DPadLeft),
                right: x >= STICK_THRESHOLD || pressed(Button::DPadRight),
                up: y >= STICK_THRESHOLD || pressed(Button::DPadUp) || pressed(Button::South),
                down: y <= -STICK_THRESHOLD || pressed(Button::DPadDown),
                light: pressed(Button::West),
                heavy: pressed(Button::North),
                special: pressed(Button::East),
                grab: pressed(Button::LeftTrigger)
                    || pressed(Button::RightTrigger)
                    || pressed(Button::RightTrigger2),
                stick_x: RawInput::stick_axis(x),
                stick_y: RawInput::stick_axis(y),
            };
        }
        (inputs, hotkeys)
    }
}

/// Combine keyboard and controller state for one player.
pub fn merge(a: RawInput, b: RawInput) -> RawInput {
    RawInput {
        left: a.left || b.left,
        right: a.right || b.right,
        up: a.up || b.up,
        down: a.down || b.down,
        light: a.light || b.light,
        heavy: a.heavy || b.heavy,
        special: a.special || b.special,
        grab: a.grab || b.grab,
        // Keyboard has no analog stick, so take whichever source is deflected more.
        stick_x: if b.stick_x.unsigned_abs() >= a.stick_x.unsigned_abs() {
            b.stick_x
        } else {
            a.stick_x
        },
        stick_y: if b.stick_y.unsigned_abs() >= a.stick_y.unsigned_abs() {
            b.stick_y
        } else {
            a.stick_y
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enough_controllers_seat_everyone_in_order() {
        assert_eq!(initial_seats(4, 4), [0, 1, 2, 3]);
        assert_eq!(initial_seats(3, 4), [0, 1, 2]);
        assert_eq!(initial_seats(2, 4), [0, 1]);
        assert_eq!(initial_seats(2, 1), [0]);
    }

    #[test]
    fn missing_controllers_leave_the_keyboard_seats_open() {
        assert_eq!(initial_seats(4, 2), [2, 3]);
        assert_eq!(initial_seats(4, 3), [1, 2, 3]);
        assert_eq!(initial_seats(3, 1), [2]);
    }

    #[test]
    fn late_controllers_fill_free_seats() {
        assert_eq!(next_seat(4, &[2, 3]), Some(1));
        assert_eq!(next_seat(4, &[0, 1, 3]), Some(2));
        assert_eq!(next_seat(2, &[]), Some(0));
        assert_eq!(next_seat(2, &[0, 1]), None);
    }
}
