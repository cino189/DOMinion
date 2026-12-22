# DOMinion — DOM Fighter

**DOM Fighter** is a 2D arcade fighting game (inspired by *Street Fighter II*) where any web page—dashboards, KPI cards, SVG histogram bars, buttons, and data tables—becomes an interactive physical fighting arena.

## Architecture

- **`crates/dom-fighter-core`**: Pure Rust, deterministic `60 Hz` combat & prop physics engine (`wasm32-unknown-unknown` and native compatible). Includes declarative JSON mapping config parser, 6-frame input buffer, one-way platform physics, all 6 department archetypes (**Engineering, Finance, Sales, HR/Legal, Corporate, Marketing**), and rule-based AI.
- **`crates/dom-fighter-capture`**: Thin CDP snapshot CLI supporting **headless capture**, **interactive browser login** (with persistent profile for authenticated SPAs), and **live tab attachment** (`--cdp-url`), including Chrome/Chromium/Brave/Edge discovery on Linux (native & Flatpak) and Windows.
- **`crates/dom-fighter-native`**: Native 2D arcade runner (`dom-fighter` binary) with sprite-cropped UI platforms/projectiles, rotating thrown DOM elements, debug hitbox viewer, local 2-4 player (split keyboard + controllers) and 1P vs CPU modes, and SF2-style HUD.

---

## Quick Start

### 1. Capture & Play the Included Demo Dashboard
```bash
cargo run -- capture assets/demo_dashboard.html --config configs/default.json -o stages/demo_stage --play
```
Or play an existing stage bundle directly:
```bash
cargo run -- play stages/demo_stage --p1 engineering --p2 finance
```
The game opens on a **title screen** (choose **1P vs CPU** or **2, 3 or 4 Players**), then a **character select** screen. It shows each department's stats (health, walk, dash, jump, meter gain) and its special move with its cooldown. Each player moves their cursor left/right to choose a department, presses up/down to switch between its two art versions (Version 1 / Version 2, cosmetic only) and confirms. In 1P vs CPU, P1 picks their own department and then the CPU's. `--players 2..4` or `--cpu`, `--p1` … `--p4` and `--p1-version` … `--p4-version` set what is preselected; add `--quick` to skip the menu and start the match right away.

| Menu | Player 1 | Player 2 | Controller |
| :--- | :--- | :--- | :--- |
| **Move cursor** | `A` / `D` (or `W` / `S`) | `←` / `→` | Left stick or D-pad |
| **Confirm** | `J`, `Enter` or `Space` | `,` or `1` | `A` or `Start` |
| **Back / un-pick** | `K`, `Esc` or `Backspace` | `.` or `2` | `B` or `Back` |

### 2. Capturing an Authenticated App

You don't need to configure tokens or cookies manually—let Chrome handle SSO/MFA/OIDC directly using either **Interactive Mode** or **Attached Tab Mode**:

#### Option A: Interactive Login Window (Recommended — Saves Session Profile)
Opens a visible Chrome window with a dedicated persistent profile. Log into the app once, navigate to the dashboard you want to turn into an arena, and press `ENTER` in your terminal:
```bash
cargo run -- capture https://your-app.example/dashboard \
  --interactive \
  --config configs/default.json \
  -o stages/my_arena \
  --play
```
*(Subsequent runs reuse your saved browser profile so you stay logged in.)*

#### Option B: Attach to an Already-Open Browser Tab (`--cdp-url`)
If you already run Chrome with `--remote-debugging-port=9222 --remote-allow-origins=*`:
```bash
cargo run -- capture \
  --cdp-url http://127.0.0.1:9222 \
  --tab-match dashboard \
  --config configs/default.json \
  -o stages/my_arena \
  --play
```
*(Matched DOM elements are temporarily hidden for `<100ms` to snapshot the clean background and are immediately restored so your live tab is untouched.)*

---

## Controls

| Action | Player 1 | Player 2 (Local 2P) |
| :--- | :--- | :--- |
| **Move / Crouch** | `A` / `D` / `S` (double-tap `A`/`D` to Dash) | `←` / `→` / `↓` |
| **Jump / Drop Platform** | `W` or `Space` (`S + W` drops through card) | `↑` (`↓ + ↑` drops through) |
| **Block** | Hold away from opponent | Hold away from opponent |
| **Light Attack** | `J` | `,` or `1` |
| **Heavy Attack** | `K` | `.` or `2` |
| **Department Special** | `L` (Corporate: press again while carrying to throw) | `/` or `3` |
| **Rip & Throw DOM Element** | `U` or `E` (press near bar/button to rip it, then **hold** to charge the throw, aim with the movement keys, and release to let go) | `;` or `4` |

### Department Specials
Each special goes on cooldown after use; the gauge under each health bar shows when it is ready again.

| Department | Special | Cooldown |
| :--- | :--- | :--- |
| **Engineering** | **Parallel Deploy:** pulls up to 6 grabbable props within reach off the page and fires them outward in a fan (left, over the top, right) at full power. Each does about two thirds of a normal full-power throw. With nothing in range, most of the cooldown comes back. | 6 s |
| **Sales** | **Quick Question:** the opponent's directions are swapped (left ↔ right, up ↔ down, stick mirrored) for 4 s. Question marks circle their head while it lasts. | 9 s |
| **HR / Legal** | **Mandatory Training:** the opponent stops to watch a compliance video for 2.5 s. They can't move, attack or block, but the first hit they take ends it. | 10 s |
| **Finance** | **Hostile Takeover:** next to a data table or image, lifts the whole thing, contents included. Throw it like any other prop (hold grab, aim, release). It hits harder for every item inside, and on impact it bursts and sprays them out as live debris. With no container in reach, it is the **Forensic Audit** ledger smash instead. | 5 s |
| **Corporate** | **Restructuring:** a lunging command grab that can't be blocked. The opponent is lifted overhead while the power meter bounces; aim with the stick and press Special again to throw them (it throws on its own after 2.5 s). They take damage when they crash into the floor, a platform or a wall (a wall splat hits harder), and whatever they land on gets smashed. | 5.5 s |
| **Marketing** | **Limited Time Offer:** three big see-through pop-up ads cover the opponent's side of the arena for 3 s, one of them stuck over the opponent and following them around. The opponent can clear them early: a light hit cracks a pop-up and a second one breaks it, a heavy hit breaks it at once, and a hit on its **[X]** corner closes it in one go. Broken pop-ups shatter into debris the opponent can pick up and throw. Marketing's own attacks pass through its ads. | 8 s |

### 3 and 4 Players
With more than two players the match is a free-for-all. Everyone can hit everyone, and the last one standing wins the round (at time over, the healthiest does). First to 2 rounds wins the match.

- **Facing:** you face the nearest opponent. With opponents on both sides, hold a direction to turn to that side.
- **Attacks:** a swing hits everyone it reaches. Corporate's grab takes only the nearest.
- **Specials** that affect "the opponent" pick one: the nearest opponent in front of you, or the nearest behind if nobody is in front.
- **Knocked out:** you sit out until the next round, and whatever you were holding breaks.
- Starting positions move along one place each round.

### Combat Rules
- **Charged throws.** The longer you hold the grab button, the harder you throw, as in Worms. The power meter above the fighter fills over 0.75 s, then bounces back down and up again for as long as you hold, so you have to time the release. While charging, the fighter stands still and the movement keys, d-pad or left stick aim the throw instead (keyboard and d-pad aim in 8 directions; the stick aims at any angle). The arrow from the fighter's chest shows the aim, and it keeps its last direction when you let go of the stick. With no direction held, the throw goes forward on a slight upward arc. A quick tap is a short lob.
- **Perfect throws.** The thin magenta slot at the top of the meter is the perfect zone, about 1/12 s each time the meter peaks. The meter flashes while it is inside it. Releasing there throws about 18% faster, adds 30% damage and always knocks the opponent down.
- **How a thrown prop hits.** Damage and knockback are settled at impact, not at release:
  - **Speed:** the faster the prop is moving when it connects, the harder it hits. A fast flat throw beats a lob at the top of its arc, and a lob dropping from high up picks speed back up.
  - **Shape:** a chart bar flying point-first pierces for extra damage, but loses that once it has bounced. Thin cards cut a little deeper; chunky, square props do a little less damage but push further.
  - **Where it lands:** a head hit (top quarter of the body) does 40% more damage and stuns longer; a leg hit does less, but a full-speed one trips the opponent. Hitting someone in the back adds 15%.
  - The damage dealt floats up from the hit, tagged with `HEADSHOT!`, `TRIPPED!`, `PIERCE` or `BACKSTAB` when they apply.
- **Size matters.** Bigger DOM elements hit harder and knock opponents further: a small icon does about half the damage of a button, and a large card about twice as much. This applies to thrown props, bars swung as bats, and loose debris.

### Fighter Sprites
Fighter art lives in `assets/sprites/`: one 5×2 atlas per department plus `manifest.json`, which lists the frames and pose animations. The atlases are embedded in the `dom-fighter` binary, so edit them and rebuild. If a department's art is missing, that fighter falls back to the built-in vector drawing.

### Gamepads (Xbox, PlayStation, Switch Pro, …)
Up to four controllers work at once. They can be hot-plugged, and the keyboard keeps working alongside them for P1 and P2.

- **A controller for everyone:** they are assigned in connection order (first is P1, second is P2, and so on).
- **3 or 4 players with fewer controllers:** the controllers take the last player slots, leaving P1 (then P2) to the keyboard. For example, with 4 players and 2 controllers, the controllers are P3 and P4. P3 and P4 always need a controller.
- The character select screen shows what each player is using.

| Action | Xbox controller |
| :--- | :--- |
| **Move / Crouch / Jump** | Left stick or D-pad (flick twice to dash; down + up drops through) |
| **Jump** | `A` |
| **Light / Heavy / Special** | `X` / `Y` / `B` |
| **Rip & Throw DOM Element** | `LB`, `RB` or `RT` (hold to charge the throw, aim with the left stick) |
| **Rematch** | `Start` (Menu) |
| **Back to character select** (after the match) | `B` or `Back` |
| **Toggle 1P vs CPU / Local 2P** (two-fighter matches) | `Back` (View) |

> **Linux build requirement:** gamepad support uses `libudev`. Install its headers first: `sudo dnf install systemd-devel` (Fedora) or `sudo apt install libudev-dev` (Debian/Ubuntu).

### Hotkeys During Match
- **`F2`**: Toggle **Local 2-Player** (default) / **1P vs CPU** (or start with `--cpu`); not available with 3 or 4 players
- **`F3`**: Toggle live **Debug Hitboxes / Hurtboxes / Colliders**
- **`F4` / `F5` / `F6` / `F7`**: Cycle P1 / P2 / P3 / P4 Department Archetype (`Engineering`, `Finance`, `Sales`, `HR/Legal`, `Corporate`, `Marketing`)
- **`R`**: Instant Rematch / Reset Arena Props
- **`Esc`**: Back to the character select screen
