use serde::{Deserialize, Serialize};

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
}

impl RawInput {
    pub fn axis_x(self) -> f32 {
        match (self.left, self.right) {
            (true, false) => -1.0,
            (false, true) => 1.0,
            _ => 0.0,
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
