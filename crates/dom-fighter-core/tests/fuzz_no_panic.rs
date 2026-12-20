//! Randomised soak test: mash inputs (biased toward grab/throw) on the demo stage and make sure
//! the simulation never panics.

use dom_fighter_core::{Department, MatchState, RawInput, RoundPhase, StageManifest};

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    fn chance(&mut self, pct: u32) -> bool {
        self.next() % 100 < pct
    }
    fn input(&mut self) -> RawInput {
        RawInput {
            left: self.chance(30),
            right: self.chance(30),
            up: self.chance(10),
            down: self.chance(12),
            light: self.chance(10),
            heavy: self.chance(8),
            special: self.chance(5),
            grab: self.chance(25),
            stick_x: (self.next() % 256) as u8 as i8,
            stick_y: (self.next() % 256) as u8 as i8,
        }
    }
}

fn demo_manifest() -> StageManifest {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../stages/demo_stage/manifest.json");
    let json = std::fs::read_to_string(path).expect("demo_stage manifest exists");
    StageManifest::from_json_str(&json).expect("valid manifest")
}

#[test]
fn random_input_soak_never_panics() {
    let depts = Department::ALL;
    let seeds: u64 = std::env::var("FUZZ_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6);
    let ticks: u32 = std::env::var("FUZZ_TICKS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3000);
    let (mut grabs, mut held) = (0u32, 0u32);
    for seed in 0..seeds {
        let mut rng = Lcg(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) + 1);
        let d0 = depts[seed as usize % depts.len()];
        let d1 = depts[(seed as usize / depts.len() + 1) % depts.len()];
        let mut state = MatchState::new(demo_manifest(), d0, d1, false);
        for t in 0..ticks {
            if matches!(state.phase, RoundPhase::MatchOver { .. }) {
                state.restart_match(d0, d1);
            }
            let (a, b) = (rng.input(), rng.input());
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| state.tick(a, b)));
            if res.is_err() {
                panic!("panic at seed {seed} tick {t} ({d0:?} vs {d1:?})");
            }
            grabs += (a.grab || b.grab) as u32;
            held += state
                .fighters
                .iter()
                .filter(|f| f.held_prop.is_some())
                .count() as u32;
        }
    }
    eprintln!("soak: {seeds} seeds x {ticks} ticks, {grabs} grab presses, {held} fighter-ticks holding a prop");
    assert!(
        held > 0,
        "soak never picked anything up; inputs are not exercising grabs"
    );
}
