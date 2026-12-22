# Migration Plan: `egui` / `eframe` → `macroquad`

## Status

Steps 1–6 are implemented (Linux). Still open: gamepad and `capture --play` smoke tests, and everything
under *Windows Compatibility Notes*.

What differs from the plan below:

- **Font fallback:** macroquad fonts have none, so `draw.rs` picks a font per character. `Ⓐ`/`Ⓑ` are in none
  of the bundled fonts and are drawn as a letter in a ring.
- **Anti-aliasing:** macroquad shapes have none; the window asks for 4x MSAA.
- **Mipmaps:** fighter atlases need them (egui generated them); done through `miniquad`.
- **HiDPI on X11:** `miniquad` takes the window size in physical pixels, so the game resizes itself at startup.
- **Numpad:** egui merged numpad and digit keys; `Kp1`–`Kp4` and `KpEnter` are now bound explicitly.
- **Texture limit:** read from OpenGL (`GL_MAX_TEXTURE_SIZE`) instead of a fixed 4096/8192.
- **Sprites:** drawn as UV quads, so `StageTextures` and the atlas code keep their 0..1 UV rects.

---

## Overview

`dom-fighter-native` uses **no `egui` widgets**—only `eframe` for the window/event loop and `egui::Painter` as a 2D drawing canvas. Because of that, migrating the renderer to `macroquad` is self-contained inside `crates/dom-fighter-native`.

- **No changes needed:** `crates/dom-fighter-core`, `crates/dom-fighter-capture`, and `crates/dom-fighter-native/src/gamepad.rs` (`gilrs` works alongside `macroquad`).
- **Scope:** `crates/dom-fighter-native` (`main.rs`, `render.rs`, `menu.rs`, `fighter_sprites.rs`, plus a new `draw.rs` helper module) and workspace/native `Cargo.toml` files.

---

## Current `egui` Surface Area

`Painter` methods used across `render.rs` and `menu.rs`:

| Method | Count | Macroquad equivalent |
| :--- | ---: | :--- |
| `rect_filled` | 51 | `draw_rectangle` / `draw_rounded_rect_filled` |
| `text` | 42 | `draw_text_aligned` helper (using `measure_text`) |
| `add` (`Mesh` / `Shape`) | 28 | `draw_texture_ex`, `draw_triangle`, `draw_poly`, `draw_line` |
| `line_segment` | 19 | `draw_line` |
| `rect` | 16 | `draw_rounded_rect_filled` + `draw_rounded_rect_lines` |
| `rect_stroke` | 6 | `draw_rectangle_lines` / `draw_rounded_rect_lines` |
| `circle_filled` | 4 | `draw_circle` |
| `with_clip_rect` | 2 | `with_scissor` helper (`quad_gl.scissor`) |
| `image` | 2 | `draw_texture_ex` |
| `layout` | 1 | `draw_text_wrapped` helper |
| `circle_stroke` / `circle` | 2 | `draw_circle_lines` / `draw_circle` |

---

## Key Differences to Account For

- **No built-in rounded rects or wrapped text layout:** Add a small `draw.rs` helper module for rounded rectangles, aligned text, wrapped text, and scissor clipping.
- **Native rotated & sub-UV sprite drawing:** `macroquad::texture::draw_texture_ex` supports `source`, `dest_size`, `rotation`, `flip_x`, and `pivot`, replacing the manual `Mesh` / `draw_rotated_uv_quad` helpers in `render.rs`.
- **Fonts:** `egui` bundles `default_fonts` (`Proportional` and `Monospace`). Bundle TTF/OTF font files with `include_bytes!` and load them once via `load_ttf_font_from_bytes` so typography stays crisp and matches the current UI.
- **CLI compatibility:** `dom-fighter` uses `clap` to dispatch `capture` vs `play`. Instead of putting `#[macroquad::main]` on `fn main()`, invoke `macroquad::Window::from_config(conf, async move { ... })` inside `launch_native_game`.
- **Clip rects:** The two `painter.with_clip_rect(...)` sites in `menu.rs` (fighter preview and wrapped special description) map to `get_internal_gl().quad_gl.scissor(...)` with coordinates scaled to physical screen pixels when HiDPI is enabled.

---

## Step-by-Step Plan

### 1. Add `macroquad` and create `crates/dom-fighter-native/src/draw.rs`
- Add `macroquad` to [Cargo.toml](file:///home/tommy/Source/DOMinion/Cargo.toml) and [crates/dom-fighter-native/Cargo.toml](file:///home/tommy/Source/DOMinion/crates/dom-fighter-native/Cargo.toml). (Optionally keep `eframe`/`egui` temporarily during the port for incremental compilation.)
- Create `crates/dom-fighter-native/src/draw.rs` with small drop-in helpers:
  - `Fonts { mono: Font, prop: Font }` loaded from embedded TTF/OTF bytes.
  - `draw_rounded_rect_filled` and `draw_rounded_rect_lines` (supporting small radii and inside/outside border alignment).
  - `draw_text_aligned(text, pos, align, size, color, font)` backed by `measure_text`.
  - `draw_text_wrapped(text, rect, size, color, font)` for the `painter.layout` call in `menu.rs`.
  - `with_scissor(rect, || { ... })` converting logical coords to physical pixels.

### 2. Port texture loading and `fighter_sprites.rs`
- Change `StageTextures` to hold `macroquad::texture::Texture2D` instead of `egui::TextureHandle`.
- Replace `upload_textures` in `main.rs` with `Texture2D::from_rgba8(w, h, &rgba_bytes)` and `tex.set_filter(FilterMode::Linear)`.
  - Drop the `PendingStageImages` deferral workaround—inside the `macroquad` async block the GL context is already active.
  - Keep image downscaling (`color_image_fitted` or equivalent) as a safety clamp for very large captured dashboards (e.g., max side 4096 or 8192).
- Update `crates/dom-fighter-native/src/fighter_sprites.rs`:
  - Load embedded PNG atlases with `Texture2D::from_file_with_format(bytes, Some(ImageFormat::Png))`.
  - Store pixel `Rect` source regions (or convert UV rects to pixel rects) and draw with `draw_texture_ex` using `source` and `flip_x`.

### 3. Port `crates/dom-fighter-native/src/render.rs`
- Replace `Painter` and `egui::*` types with `macroquad::prelude::*` and `draw.rs` helpers.
- Replace `draw_rotated_uv_quad` and `draw_rotated_solid_quad` with `draw_texture_ex` (`DrawTextureParams { dest_size, rotation, source, .. }`) and `draw_rectangle_ex` (`DrawRectangleParams { rotation, offset, .. }`).
- Replace the remaining `painter.add(egui::Shape::...)` calls (VFX sparks, arrows, outlines, polygons) with `draw_triangle`, `draw_poly`, and `draw_line`.
- Replace `painter.text(...)` calls with `draw_text_aligned(...)`.
- Drive `StageTransform::from_viewport` from `Rect::new(0.0, 0.0, screen_width(), screen_height())`.

### 4. Port `crates/dom-fighter-native/src/menu.rs`
- Replace `Painter` calls with `draw.rs` helpers:
  - Rounded panel backgrounds and borders (`PANEL_FILL`, inside/outside stroke styles).
  - `with_scissor` for the fighter preview boxes.
  - `draw_text_wrapped` for the special-move description box.
  - Reuse the ported `draw_fighter_preview` from `render.rs`.
- Replace the single `egui::Mesh` in `menu.rs` with `draw_triangle` / `draw_rectangle_ex`.

### 5. Port the game loop and input in `crates/dom-fighter-native/src/main.rs`
- Replace `eframe::run_native` in `launch_native_game` with:
  ```rust
  macroquad::Window::from_config(
      Conf {
          window_title: title,
          window_width: win_w as i32,
          window_height: win_h as i32,
          high_dpi: true,
          ..Default::default()
      },
      async move {
          // load textures & fonts, then run fixed-timestep loop
      },
  );
  ```
- Replace `DomFighterApp::ui` with a `loop { ... next_frame().await; }`:
  - Keep the existing fixed-timestep accumulator using `get_frame_time().min(0.1)` and the `steps < 5` cap.
  - Replace `egui::Key` checks with `is_key_down(KeyCode::...)` and `is_key_pressed(KeyCode::...)`.
  - Replace `i.modifiers.shift` (for `F4`) with `is_key_down(KeyCode::LeftShift) || is_key_down(KeyCode::RightShift)`.
  - Keep `self.gamepads.poll()` unchanged.
  - Start each frame with `clear_background(Color::from_rgba(12, 15, 22, 255))`.

### 6. Remove `egui` / `eframe` and verify
- Remove `eframe` and `egui` from both `Cargo.toml` files.
- Run `cargo check` and `cargo test` (update the image-fitting unit test to match the renamed helper).
- Manual smoke tests:
  - `dom-fighter play stages/demo_stage`: title screen, character select, fighter previews, stat bars, wrapped special description.
  - In-match: background scaling/letterboxing, rotated thrown props, UV-sliced table fragments, debug hitboxes (`F3`), hotkeys (`F2`/`F4`/`F5`/`R`/`Esc`), split keyboard, and gamepads.
  - `dom-fighter capture ... --play` launches cleanly via `Window::from_config`.
  - HiDPI scaling and font crispness on the target display server.

---

## Risks & Notes

- **Wayland / HiDPI:** `macroquad` builds on `miniquad` (X11 by default on Linux; runs via XWayland on Wayland unless configured). Verify window sizing, DPI scaling, and font rendering early in step 1.
- **Large textures:** `macroquad` doesn't expose `egui`'s `max_texture_side` input field, so keep a conservative downscale limit (e.g., 4096 or 8192 px) for full-page stage screenshots.
- **Follow-on win:** Dropping `eframe`/`wgpu` reduces compile times and binary size, and enables using `macroquad::audio` later with minimal extra plumbing.

---

## Windows Compatibility Notes

`macroquad` itself works well on Windows (it uses Win32 + OpenGL via `miniquad`), and `gilrs` supports Windows controllers out of the box (XInput/WGI) without `libudev`. Keep the following in mind so the full `dom-fighter` binary runs cleanly on Windows:

### Renderer & Loop (`dom-fighter-native`)
- **HiDPI / window sizing:** Test `Conf { high_dpi: true, .. }` on Windows with 125%–200% display scaling. Verify `with_scissor` coordinates convert logical units to physical pixels using `screen_width()` / `screen_height()` and DPI scale so menu previews and wrapped text don't clip incorrectly.
- **Line endings & embedded assets:** All fighter atlases (`include_bytes!`) and fonts are embedded in the binary, so no runtime path issues apply there.
- **Console vs GUI:** Because `dom-fighter` is also a CLI (`capture` / `play`), keep the default Windows console subsystem (don't add `#![windows_subsystem = "windows"]`).
- **Key mappings:** Verify `KeyCode` behavior for split-keyboard symbols (`Comma`, `Period`, `Slash`, `Semicolon`) and `Escape` / `Enter` on Windows keyboard layouts.
- **Cross-compile / CI check:** Add a `windows-latest` build/test job (or `cargo check --target x86_64-pc-windows-msvc` / `x86_64-pc-windows-gnu`) so Windows regressions are caught early.

### Capture CLI (`dom-fighter-capture/src/browser.rs`)
Unrelated to `egui` vs `macroquad`, but currently **blocks Windows**:
- `default_persistent_profile_dir` reads `env::var_os("HOME")` and bails if unset. On Windows, fall back to `LOCALAPPDATA` (e.g. `%LOCALAPPDATA%\dom-fighter\chrome-profile`) or `USERPROFILE`.
- `discover_browser` only searches Unix names on `PATH` and Flatpak. On Windows, also check `.exe` names and standard install locations under `ProgramFiles`, `ProgramFiles(x86)`, and `LOCALAPPDATA` (Chrome, Edge, Brave).

