# Project Specification: "DOM Fighter" — Page-as-Arena Fighting Game

## 1. Overview & Vision

**DOM Fighter** is a lightweight, 2D arcade fighting game (inspired by *Street Fighter II*) where any web page—dashboards, tables, histogram bars, KPI cards—becomes a physical, interactive fighting arena.

Players control stereotypical corporate department archetypes—**Engineering, Finance, Sales, and HR/Legal**—battling across the layout while jumping on UI cards and ripping actual UI elements out of the page to use as projectiles and weapons.

Originally conceived as a hidden Easter egg inside a web app, the architecture is designed to work across **any website** via a declarative element-mapping config and supports both a **live browser mode** and a **standalone snapshot-and-run executable**.

## 2. Delivery Modes & Architecture Strategy

To avoid tying the combat simulation to a single delivery mechanism, the system strictly decouples the **Rust Combat Core** from the **Stage Source** adapter:

* **`StageSource::SnapshotBundle` (Recommended Primary Mode):** A standalone CLI/executable captures a target page (via CDP/Playwright attached to an existing browser session or URL), crops matched elements into PNG sprites, writes a `manifest.json`, and runs the native Rust fighting game directly on the frozen snapshot.
  * *Why:* Zero Content-Security-Policy (CSP) issues, zero SPA layout thrashing, clean sprite-slicing destruction physics, and shareable deterministic stage files.
* **`StageSource::LiveDom` (Optional Browser / Easter Egg Mode):** A Rust-to-WASM (`wasm-bindgen`) module loaded either as an in-app lazy-loaded Easter egg (`import('./easter-egg/bootstrap')`) or a Manifest V3 browser extension. Uses a transparent overlay `<canvas>` and CSS `transform` clones for live page interaction.

### Core Tech Stack
* **Simulation Engine (`dom-fighter-core`):** Pure Rust crate with deterministic 60 Hz fixed-timestep state, input buffering, AABB hitbox/hurtbox collision, and rigid-body prop physics. No heavy game engines required.
* **Native Runner (`dom-fighter-native`):** Lightweight Rust windowing/2D renderer (e.g., `macroquad`, `wgpu`, or `sdl2`) for the standalone snapshot executable.
* **Capture Tool (`dom-fighter-capture`):** Thin CLI subcommand connecting to system Chromium/CDP to generate stage bundles without bundling a full browser binary.
* **Web/WASM Bridge (Optional):** TypeScript + HTML5 `<canvas>` + `wasm-bindgen` for live DOM mode.

## 3. Declarative Mapping Configuration

Instead of hardcoding CSS selectors, a per-site (or default fallback) JSON configuration maps arbitrary DOM elements to game objects and fighter interactions.

```json
{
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
}
```

## 4. Snapshot Bundle Format

When running in standalone executable mode (`dom-fighter capture <url> --config mapping.json`), the capture step produces a self-contained stage directory or archive:

```text
stage_bundle/
├── background.png       # Full-viewport page screenshot (matched elements hidden/inpainted)
├── manifest.json        # Arena dimensions + flattened list of ArenaObject entries
└── sprites/
    ├── kpi_card_01.png  # Cropped pixel-accurate snapshot of each matched element
    ├── bar_01.png
    └── table_01.png
```

Each entry in `manifest.json` feeds directly into the Rust core as an `ArenaObject`:
* `id` (`u32`), `role` (`Platform`, `ProjectileAmmo`, `HazardProp`)
* `rect` (`x, y, w, h` in viewport coordinates)
* `sprite_path` (for native mode) or `dom_selector_ref` (for live DOM mode)
* `physics` (`solid`, `one_way_top`, `hp`, `mass`, `detach_on_grab`, `shatter_on_break`)
* `interactions` (grab/throw damage, knockback, screen shake, stun, character affinity)

## 5. Roster & Moveset Design (MVP Scope)

Keep sprite and animation complexity minimal: **5–6 key poses per character** (`Idle`, `Move`, `Jump`, `Light Attack`, `Heavy/Special`, `Hit/KO`) using crisp pixel art or bold vector silhouettes.

| Character | Archetype | Signature Mechanics & UI Interactions |
| :--- | :--- | :--- |
| **Engineering** | Rushdown / Tech | Fast dash; deploys a temporary "Hotfix Firewall" shield; gains meter faster when taking damage. |
| **Finance** | Zoner | Throws floating spreadsheet cells (`<td>`) as projectiles; heavy "Q4 Audit Slam" creates a shockwave that dislodges nearby dashboard cards. |
| **Sales** | Grappler | High mobility; "Close the Deal" command grab that slams the opponent directly onto a KPI widget or table. |
| **HR / Legal** | Counter / Control | "Policy Freeze" parry stance that stuns attackers on contact; throws "Redacted" black-bar projectiles. |

## 6. Arena & Interaction Rules

* **Static Platforms:** Top edges of major dashboard cards, sticky headers, and modal containers act as one-way jump-through platforms.
* **Destructible / Throwable Props:**
  * **Histogram / Chart Bars:** Can be uprooted and swung as melee bats or thrown like spears.
  * **Table Rows / KPI Cards:** Can be grabbed when standing adjacent and hurled across the viewport; shatter/scatter into sprite fragments on impact.
* **Non-Destructive Cleanup (Live DOM Mode):** Clone original DOM elements (hiding originals with `visibility: hidden`) during the match so exiting cleanly restores the exact application state.

## 7. Implementation Milestones (For CLI Execution)

### Milestone 1: Rust Core (`dom-fighter-core`)
* Initialize a standalone Cargo crate supporting both native and `wasm32-unknown-unknown` targets.
* Implement fixed-timestep game loop (`60 Hz`), gravity/floor physics, AABB collision structs (`Rect`, `Hitbox`, `Hurtbox`), and the `ArenaObject` data model.
* Add config parser for the declarative JSON mapping schema.

### Milestone 2: Snapshot Capture CLI (`dom-fighter-capture`)
* Implement `capture` subcommand connecting to a local Chromium/CDP endpoint (or Playwright) to support authenticated corporate pages.
* Query elements matching the JSON mapping rules, record `DOMRect` coordinates, crop element PNG sprites, capture `background.png`, and emit `manifest.json`.

### Milestone 3: Native Runner & Combat Loop (`dom-fighter-native`)
* Implement `play <stage_bundle>` using a lightweight 2D Rust renderer (`macroquad` or `wgpu`).
* Render background, cropped UI props, placeholder fighter sprites, debug hitboxes, and arcade HUD (health bars, round counter, department names).
* Add 6-frame input buffer, combat state machine (startup/active/recovery, hitstun, blockstun, hitstop), screen shake, and rule-based AI opponent (plus local 2P keyboard split).

### Milestone 4: Prop Physics, Polish & Optional Live DOM Adapter
* Wire up `Grab Prop`, `Throw`, and `Shatter` events so UI sprites rotate in flight and split into fragments on impact.
* Add retro synthesized sound effects and final character sprite sheets.
* *(Optional)* Add a thin `wasm-bindgen` + MV3 extension / Easter egg adapter implementing `StageSource::LiveDom`.

## 8. Key Constraints & Guardrails

* **Decoupled Core:** Keep all rendering and DOM/CDP logic outside `dom-fighter-core` so the same simulation runs natively and in WASM.
* **Avoid Bundling Chromium:** Reuse system Chromium/CDP for snapshots to keep the executable small.
* **Graceful Fallbacks:** When a page has no custom config file, fall back to a default heuristic mapping (`table`, `svg rect`, `.card`, `button`, `header`).
* **Zero Production Impact (Live Mode):** If embedded as an Easter egg, gate behind an environment flag or lazy dynamic import so zero code executes during normal app usage.