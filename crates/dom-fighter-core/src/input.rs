use serde::{Deserialize, Serialize};

use crate::math::Vec2;

pub const INPUT_BUFFER_FRAMES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RawInput {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
    pub light: bool,
    pub heavy: bool,
    pub special: bool,
    pub grab: bool,
    /// Analog stick deflection (-127..=127, `stick_y` positive = up). Zero for keyboard input.
    /// Only used for analog aiming (charged throws); movement uses the digital directions.
    #[serde(default)]
    pub stick_x: i8,
    #[serde(default)]
    pub stick_y: i8,
}

/// Minimum analog stick deflection (fraction of full tilt) that counts as aiming.
pub const AIM_STICK_DEADZONE: f32 = 0.35;

impl RawInput {
    pub fn axis_x(self) -> f32 {
        match (self.left, self.right) {
            (true, false) => -1.0,
            (false, true) => 1.0,
            _ => 0.0,
        }
    }

    /// Unit aim direction in screen space (y down): the analog stick when it is deflected,
    /// otherwise the 8-way digital directions. `None` when nothing is held.
    pub fn aim_direction(self) -> Option<Vec2> {
        let sx = self.stick_x as f32 / 127.0;
        let sy = self.stick_y as f32 / 127.0;
        if sx * sx + sy * sy >= AIM_STICK_DEADZONE * AIM_STICK_DEADZONE {
            return Some(Vec2::new(sx, -sy).normalized_or_zero());
        }
        let y = match (self.up, self.down) {
            (true, false) => -1.0,
            (false, true) => 1.0,
            _ => 0.0,
        };
        let x = self.axis_x();
        if x == 0.0 && y == 0.0 {
            None
        } else {
            Some(Vec2::new(x, y).normalized_or_zero())
        }
    }

    /// The same input with every direction flipped: left/right and up/down swap and the analog
    /// stick is mirrored. Used while a fighter is confused by Sales' "Quick Question".
    pub fn inverted(self) -> Self {
        Self {
            left: self.right,
            right: self.left,
            up: self.down,
            down: self.up,
            stick_x: self.stick_x.saturating_neg(),
            stick_y: self.stick_y.saturating_neg(),
            ..self
        }
    }

    /// Analog stick value for a -1.0..=1.0 axis reading.
    pub fn stick_axis(v: f32) -> i8 {
        if v.is_finite() {
            (v.clamp(-1.0, 1.0) * 127.0).round() as i8
        } else {
            0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BufferedAction {
    Jump,
    DropPlatform,
    DashLeft,
    DashRight,
    Light,
    Heavy,
    Special,
    Grab,
}

#[derive(Debug, Clone, Copy)]
struct BufferedEntry {
    action: BufferedAction,
    ttl: u8,
}

/// 6-frame arcade input buffer storing rising edges & double-tap dash gestures.
#[derive(Debug, Clone)]
pub struct InputBuffer {
    prev: RawInput,
    entries: Vec<BufferedEntry>,
    last_left_tap_timer: u8,
    last_right_tap_timer: u8,
    last_down_tap_timer: u8,
}

impl Default for InputBuffer {
    fn default() -> Self {
        Self {
            prev: RawInput::default(),
            entries: Vec::with_capacity(8),
            last_left_tap_timer: 0,
            last_right_tap_timer: 0,
            last_down_tap_timer: 0,
        }
    }
}

impl InputBuffer {
    pub fn clear(&mut self) {
        self.entries.clear();
        self.last_left_tap_timer = 0;
        self.last_right_tap_timer = 0;
        self.last_down_tap_timer = 0;
    }

    pub fn push_frame(&mut self, current: RawInput) {
        // Age out buffered inputs older than 6 frames.
        for entry in &mut self.entries {
            entry.ttl = entry.ttl.saturating_sub(1);
        }
        self.entries.retain(|e| e.ttl > 0);

        self.last_left_tap_timer = self.last_left_tap_timer.saturating_sub(1);
        self.last_right_tap_timer = self.last_right_tap_timer.saturating_sub(1);
        self.last_down_tap_timer = self.last_down_tap_timer.saturating_sub(1);

        // Double-tap dash detection (within 14 frames).
        if current.left && !self.prev.left {
            if self.last_left_tap_timer > 0 {
                self.enqueue(BufferedAction::DashLeft);
                self.last_left_tap_timer = 0;
            } else {
                self.last_left_tap_timer = 14;
            }
        }

        if current.right && !self.prev.right {
            if self.last_right_tap_timer > 0 {
                self.enqueue(BufferedAction::DashRight);
                self.last_right_tap_timer = 0;
            } else {
                self.last_right_tap_timer = 14;
            }
        }

        // Double-tap Down (S+S / Down+Down within 16 frames) drops through one-way platforms.
        if current.down && !self.prev.down {
            if self.last_down_tap_timer > 0 {
                self.enqueue(BufferedAction::DropPlatform);
                self.last_down_tap_timer = 0;
            } else {
                self.last_down_tap_timer = 16;
            }
        }

        if current.up && !self.prev.up {
            if current.down {
                self.enqueue(BufferedAction::DropPlatform);
            } else {
                self.enqueue(BufferedAction::Jump);
            }
        }

        if current.grab && !self.prev.grab {
            self.enqueue(BufferedAction::Grab);
        }
        if current.special && !self.prev.special {
            self.enqueue(BufferedAction::Special);
        }
        if current.heavy && !self.prev.heavy {
            self.enqueue(BufferedAction::Heavy);
        }
        if current.light && !self.prev.light {
            self.enqueue(BufferedAction::Light);
        }

        self.prev = current;
    }

    fn enqueue(&mut self, action: BufferedAction) {
        self.entries.retain(|e| e.action != action);
        self.entries.push(BufferedEntry {
            action,
            ttl: INPUT_BUFFER_FRAMES as u8,
        });
    }

    pub fn consume(&mut self, target: BufferedAction) -> bool {
        if let Some(idx) = self.entries.iter().position(|e| e.action == target) {
            self.entries.remove(idx);
            true
        } else {
            false
        }
    }

    pub fn current(&self) -> RawInput {
        self.prev
    }
}
