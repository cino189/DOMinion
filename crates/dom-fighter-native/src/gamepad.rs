//! Gamepad support (Xbox, PlayStation, Switch Pro and other SDL-mapped controllers) via `gilrs`.
//!
//! Controllers are assigned to player slots in connection order: the first pad drives P1, the
//! second drives P2. When a pad disconnects its slot is freed and the next pad to connect takes
//! it. Gamepad input is OR-ed with the keyboard, so both always work at the same time.
//!
//! Default layout (Xbox naming):
//! - Left stick / D-pad: move, crouch, jump (up)
//! - A: jump · X: light · Y: heavy · B: special · LB/RB/RT: rip & throw DOM element
//! - Start: rematch · Back/View: toggle 1P vs CPU / local 2P
//!
//! Menus: stick / D-pad to move, A or Start to confirm, B or Back to go back.

use crate::menu::MenuInput;
use dom_fighter_core::RawInput;
use gilrs::{Axis, Button, EventType, GamepadId, Gilrs};

const STICK_THRESHOLD: f32 = 0.5;
const PLAYER_SLOTS: usize = 2;

/// One-shot menu actions triggered from a controller this frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct PadHotkeys {
    pub rematch: bool,
    pub toggle_ai: bool,
    /// Per-player menu presses (edges only), indexed by player slot.
    pub menu: [MenuInput; PLAYER_SLOTS],
}

pub struct Gamepads {
    gilrs: Option<Gilrs>,
    slots: [Option<GamepadId>; PLAYER_SLOTS],
    /// Stick direction held last frame per slot (left, right, up, down), for menu edge detection.
    prev_stick: [[bool; 4]; PLAYER_SLOTS],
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
            slots: [None; PLAYER_SLOTS],
            prev_stick: [[false; 4]; PLAYER_SLOTS],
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

    fn assign(&mut self, id: GamepadId) {
        if self.slots.contains(&Some(id)) {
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
        if let Some(slot) = self.slots.iter().position(Option::is_none) {
            self.slots[slot] = Some(id);
            eprintln!("gamepad: '{}' assigned to P{}", pad.name(), slot + 1);
        }
    }

    fn release(&mut self, id: GamepadId) {
        for (slot, s) in self.slots.iter_mut().enumerate() {
            if *s == Some(id) {
                *s = None;
                eprintln!("gamepad: P{} controller disconnected", slot + 1);
            }
        }
    }

    /// Drain pending controller events and return the held state for each player slot,
    /// plus any menu hotkeys pressed this frame.
    pub fn poll(&mut self) -> ([RawInput; PLAYER_SLOTS], PadHotkeys) {
        let mut hotkeys = PadHotkeys::default();
        let mut inputs = [RawInput::default(); PLAYER_SLOTS];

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
                    if let Some(slot) = self.slots.iter().position(|s| *s == Some(ev.id)) {
                        let m = &mut hotkeys.menu[slot];
                        match button {
                            Button::DPadLeft => m.left = true,
                            Button::DPadRight => m.right = true,
                            Button::DPadUp => m.up = true,
                            Button::DPadDown => m.down = true,
                            Button::South | Button::Start => m.confirm = true,
                            Button::East | Button::Select => m.back = true,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }

        let mut stick_now = [[false; 4]; PLAYER_SLOTS];
        let Some(g) = self.gilrs.as_ref() else {
            return (inputs, hotkeys);
        };
        for (slot, id) in self.slots.iter().enumerate() {
            let Some(pad) = id.and_then(|id| g.connected_gamepad(id)) else {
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
            let prev = self.prev_stick[slot];
            let m = &mut hotkeys.menu[slot];
            m.left |= stick[0] && !prev[0];
            m.right |= stick[1] && !prev[1];
            m.up |= stick[2] && !prev[2];
            m.down |= stick[3] && !prev[3];
            stick_now[slot] = stick;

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
        self.prev_stick = stick_now;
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
