pub mod browser;
pub mod cdp;

use anyhow::{anyhow, bail, Context, Result};
use browser::{default_persistent_profile_dir, discover_browser, ManagedBrowser};
use cdp::{list_page_targets, CdpSession, CdpTargetInfo};
use clap::Args;
use dom_fighter_core::{ArenaObject, MappingConfig, Rect, StageManifest};
use serde::Deserialize;
use serde_json::json;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};
use url::Url;

#[derive(Debug, Clone, Args)]
pub struct CaptureArgs {
    /// Target URL (https://...) or local HTML file path. Optional when attaching via --cdp-url.
    pub target: Option<String>,

    /// Declarative JSON mapping file (falls back to built-in heuristic rules if omitted)
    #[arg(short, long)]
    pub config: Option<PathBuf>,

    /// Output directory for the generated stage bundle (background.png, manifest.json, sprites/)
    #[arg(short, long, default_value = "stages/captured_stage")]
    pub output: PathBuf,

    /// Open a visible browser window with a persistent login profile so you can authenticate
    /// (e.g., SSO/MFA in Vortex SPA) and press ENTER when the page is ready to snapshot.
    #[arg(short, long)]
    pub interactive: bool,

    /// Attach to an already-running Chrome/Chromium CDP endpoint (e.g., http://127.0.0.1:9222)
    /// to capture an already-authenticated tab in place without launching a new browser.
    #[arg(long)]
    pub cdp_url: Option<String>,

    /// Substring to select a specific open tab by URL or title (useful with --cdp-url or --interactive)
    #[arg(long)]
    pub tab_match: Option<String>,

    /// Custom Chrome/Chromium user-data-dir for persisting login cookies/tokens in --interactive mode
    #[arg(long)]
    pub user_data_dir: Option<PathBuf>,

    /// Explicit path to Chrome/Chromium binary (or 'flatpak:com.google.Chrome')
    #[arg(long)]
    pub chrome_bin: Option<String>,

    /// Viewport width when launching a managed browser
    #[arg(long, default_value_t = 1280)]
    pub width: u32,

    /// Viewport height when launching a managed browser
    #[arg(long, default_value_t = 720)]
    pub height: u32,

    /// Optional CSS selector to wait for before capturing (useful for SPAs)
    #[arg(long)]
    pub wait_for_selector: Option<String>,

    /// Extra settle delay in milliseconds after page load before snapshotting
    #[arg(long, default_value_t = 700)]
    pub wait_ms: u64,
}

#[derive(Debug, Deserialize)]
struct JsEvaluatedElement {
    id: u32,
    mapping_index: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    dom_ref: String,
    label: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsDomInspection {
    title: String,
    url: String,
    viewport_width: f32,
    viewport_height: f32,
    dpr: f32,
    floor_y: f32,
    elements: Vec<JsEvaluatedElement>,
}

pub fn load_mapping_config(path: Option<&Path>) -> Result<MappingConfig> {
    match path {
        Some(p) => {
            let raw = fs::read_to_string(p)
                .with_context(|| format!("failed to read mapping config {}", p.display()))?;
            MappingConfig::from_json_str(&raw)
                .with_context(|| format!("invalid mapping config in {}", p.display()))
        }
        None => Ok(MappingConfig::default_heuristic()),
    }
}

fn normalize_target_url(target: &str) -> Result<(String, Option<PathBuf>)> {
    if target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with("file://")
    {
        if target.starts_with("file://") {
            if let Ok(u) = Url::parse(target) {
                if let Ok(fp) = u.to_file_path() {
                    return Ok((target.to_string(), Some(fp)));
                }
            }
        }
        return Ok((target.to_string(), None));
    }

    let candidate_path = Path::new(target);
    if candidate_path.exists() {
        let abs = fs::canonicalize(candidate_path)
            .with_context(|| format!("failed to resolve local path {}", candidate_path.display()))?;
        let file_url = Url::from_file_path(&abs)
            .map_err(|_| anyhow!("could not convert {} to file:// URL", abs.display()))?;
        return Ok((file_url.to_string(), Some(abs)));
    }

    // Convenience: bare domain like "example.com" -> "https://example.com"
    Ok((format!("https://{target}"), None))
}

fn select_target_tab<'a>(
    tabs: &'a [CdpTargetInfo],
    tab_match: Option<&str>,
    target_url: Option<&str>,
) -> Result<&'a CdpTargetInfo> {
    if tabs.is_empty() {
        bail!("No inspectable page tabs found on CDP endpoint");
    }

    if let Some(needle) = tab_match {
        let lower = needle.to_ascii_lowercase();
        if let Some(t) = tabs.iter().find(|t| {
            t.url.to_ascii_lowercase().contains(&lower)
                || t.title.to_ascii_lowercase().contains(&lower)
        }) {
            return Ok(t);
        }
        let available: Vec<String> = tabs
            .iter()
            .map(|t| format!("  - '{}' ({})", t.title, t.url))
            .collect();
        bail!(
            "No open browser tab matched --tab-match '{needle}'. Open tabs:\n{}",
            available.join("\n")
        );
    }

    if let Some(url_str) = target_url {
        if let Ok(parsed) = Url::parse(url_str) {
            if let Some(host) = parsed.host_str() {
                if let Some(t) = tabs.iter().find(|t| t.url.contains(host)) {
                    return Ok(t);
                }
            }
        }
        if let Some(t) = tabs.iter().find(|t| t.url == url_str) {
            return Ok(t);
        }
    }

    tabs.iter()
        .find(|t| {
            !t.url.starts_with("devtools://")
                && !t.url.starts_with("chrome://")
                && t.url != "about:blank"
        })
        .or_else(|| tabs.first())
        .ok_or_else(|| anyhow!("No suitable browser tab found"))
}

pub fn run_capture(args: &CaptureArgs) -> Result<StageManifest> {
    let config = load_mapping_config(args.config.as_deref())?;

    if args.cdp_url.is_none() && args.target.is_none() {
        bail!(
            "Please provide either a <TARGET> URL/HTML file or --cdp-url http://127.0.0.1:9222 to attach to an open browser."
        );
    }

    let normalized_target = match args.target.as_deref() {
        Some(t) => Some(normalize_target_url(t)?),
        None => None,
    };
    let target_url = normalized_target.as_ref().map(|(u, _)| u.clone());
    let local_file_path = normalized_target.and_then(|(_, p)| p);

    let mut _managed_browser: Option<ManagedBrowser> = None;

    let cdp_base_url = if let Some(ref existing_cdp) = args.cdp_url {
        println!("[capture] Attaching to existing browser CDP at {existing_cdp} ...");
        existing_cdp.clone()
    } else {
        let browser = discover_browser(args.chrome_bin.as_deref())?;
        let headless = !args.interactive;
        let profile_dir = if args.interactive {
            Some(match args.user_data_dir.clone() {
                Some(d) => d,
                None => default_persistent_profile_dir(&browser)?,
            })
        } else {
            args.user_data_dir.clone()
        };

        let initial_url = target_url.as_deref().unwrap_or("about:blank");
        println!(
            "[capture] Launching {} ({}) ...",
            browser.display_name(),
            if headless {
                "headless"
            } else {
                "interactive auth window"
            }
        );
        if let Some(ref prof) = profile_dir {
            println!(
                "[capture] Using persistent browser profile: {}",
                prof.display()
            );
        }

        let launched = ManagedBrowser::launch(
            &browser,
            headless,
            profile_dir,
            initial_url,
            (args.width, args.height),
            local_file_path.as_deref(),
        )?;
        let url = launched.cdp_base_url.clone();
        _managed_browser = Some(launched);
        url
    };

    if args.interactive {
        println!();
        println!("==================================================================");
        println!(" INTERACTIVE AUTH MODE");
        println!(" 1. Log into your application (e.g., Vortex SPA) in the browser.");
        println!(" 2. Navigate & scroll to the exact screen you want as your arena.");
        println!(" 3. Press [ENTER] here when the page is rendered and ready!");
        println!("==================================================================");
        print!("> Press [ENTER] to capture snapshot... ");
        io::stdout().flush()?;
        let mut line = String::new();
        let _ = io::stdin().lock().read_line(&mut line);
    }

    // Discover & select the active page tab
    let tabs = wait_for_tabs(&cdp_base_url, Duration::from_secs(10))?;
    let chosen = select_target_tab(&tabs, args.tab_match.as_deref(), target_url.as_deref())?;
    let ws_url = chosen
        .web_socket_debugger_url
        .as_deref()
        .ok_or_else(|| anyhow!("Selected tab has no webSocketDebuggerUrl"))?;

    println!(
        "[capture] Connected to tab: '{}' ({})",
        if chosen.title.is_empty() {
            "untitled"
        } else {
            &chosen.title
        },
        chosen.url
    );

    let mut session = CdpSession::connect(ws_url)?;
    session.call("Page.enable", json!({}))?;
    session.call("Runtime.enable", json!({}))?;

    // Only override viewport metrics & force navigation in non-interactive headless mode
    let is_headless_managed = args.cdp_url.is_none() && !args.interactive;
    if is_headless_managed {
        session.call(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": args.width,
                "height": args.height,
                "deviceScaleFactor": 1.0,
                "mobile": false,
            }),
        )?;

        if let Some(ref url_to_open) = target_url {
            if chosen.url != *url_to_open {
                session.call("Page.navigate", json!({ "url": url_to_open }))?;
            }
        }
        wait_for_document_complete(&mut session, Duration::from_secs(20))?;
    }

    if let Some(ref sel) = args.wait_for_selector {
        println!("[capture] Waiting for selector '{sel}' ...");
        wait_for_selector(&mut session, sel, Duration::from_secs(30))?;
    }

    if args.wait_ms > 0 && !args.interactive {
        thread::sleep(Duration::from_millis(args.wait_ms));
    }

    let manifest = capture_session_to_bundle(&mut session, &config, &args.output)?;
    println!(
        "[capture] Saved stage bundle to '{}' ({} interactive DOM objects cropped)",
        args.output.display(),
        manifest.objects.len()
    );
    Ok(manifest)
}

fn wait_for_tabs(cdp_base_url: &str, timeout: Duration) -> Result<Vec<CdpTargetInfo>> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if let Ok(tabs) = list_page_targets(cdp_base_url) {
            if !tabs.is_empty() {
                return Ok(tabs);
            }
        }
        thread::sleep(Duration::from_millis(120));
    }
    list_page_targets(cdp_base_url)
}

fn wait_for_document_complete(session: &mut CdpSession, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        let state = session.evaluate_json("document.readyState")?;
        if state.as_str() == Some("complete") {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

fn wait_for_selector(session: &mut CdpSession, selector: &str, timeout: Duration) -> Result<()> {
    let selector_json = serde_json::to_string(selector)?;
    let expr = format!("Boolean(document.querySelector({selector_json}))");
    let start = Instant::now();
    while start.elapsed() < timeout {
        if session.evaluate_json(&expr)?.as_bool() == Some(true) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(150));
    }
    bail!("Timed out waiting for CSS selector '{selector}'")
}

fn capture_session_to_bundle(
    session: &mut CdpSession,
    config: &MappingConfig,
    output_dir: &Path,
) -> Result<StageManifest> {
    let sprites_dir = output_dir.join("sprites");
    fs::create_dir_all(&sprites_dir)
        .with_context(|| format!("failed to create {}", sprites_dir.display()))?;

    let selectors_json = serde_json::to_string(
        &config
            .mappings
            .iter()
            .map(|m| m.selector.as_str())
            .collect::<Vec<_>>(),
    )?;
    let floor_sel_json = serde_json::to_string(&config.arena.floor_selector)?;

    let inspect_js = format!(
        r#"(() => {{
            const selectors = {selectors_json};
            const floorSelector = {floor_sel_json};
            const vw = Math.max(window.innerWidth || 1280, 320);
            const vh = Math.max(window.innerHeight || 720, 240);
            const dpr = window.devicePixelRatio || 1;

            // Clean up any stale attributes from an interrupted prior run
            document.querySelectorAll('[data-dom-fighter-id]').forEach(el => {{
                el.removeAttribute('data-dom-fighter-id');
            }});

            let floorY = vh - 22;
            try {{
                const floorEl = document.querySelector(floorSelector);
                if (floorEl) {{
                    const fr = floorEl.getBoundingClientRect();
                    if (fr.bottom > vh * 0.55 && fr.bottom <= vh - 8) {{
                        floorY = fr.bottom;
                    }}
                }}
            }} catch (_) {{}}

            const seen = new Set();
            const results = [];
            let nextId = 1;

            selectors.forEach((sel, mappingIdx) => {{
                let nodes = [];
                try {{
                    nodes = Array.from(document.querySelectorAll(sel));
                }} catch (_) {{
                    return;
                }}
                for (const el of nodes) {{
                    if (seen.has(el) || results.length >= 72) continue;
                    const style = window.getComputedStyle(el);
                    if (style.display === 'none' || style.visibility === 'hidden' || parseFloat(style.opacity || '1') < 0.05) {{
                        continue;
                    }}
                    const r = el.getBoundingClientRect();
                    const x0 = Math.max(0, r.left);
                    const y0 = Math.max(0, r.top);
                    const x1 = Math.min(vw, r.right);
                    const y1 = Math.min(vh, r.bottom);
                    const w = x1 - x0;
                    const h = y1 - y0;

                    if (w < 16 || h < 10) continue;
                    // Skip giant root/layout wrappers so we only pick distinct cards, bars, tables & controls
                    if (w > vw * 0.94 && h > vh * 0.80) continue;
                    const tag = el.tagName.toLowerCase();
                    if (tag !== 'table' && (w > vw * 0.62 || h > vh * 0.58) && el.querySelectorAll('table, button, a[href]').length > 2) {{
                        continue;
                    }}

                    seen.add(el);
                    const id = nextId++;
                    el.setAttribute('data-dom-fighter-id', String(id));

                    const rawText = (el.innerText || el.getAttribute('aria-label') || '').trim().replace(/\s+/g, ' ');
                    const label = rawText ? rawText.slice(0, 40) : null;
                    const cls = (typeof el.className === 'string' && el.className.trim())
                        ? '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.')
                        : '';

                    results.push({{
                        id,
                        mapping_index: mappingIdx,
                        x: x0,
                        y: y0,
                        w,
                        h,
                        dom_ref: `${{tag}}${{cls}}[data-dom-fighter-id="${{id}}"]`,
                        label
                    }});
                }}
            }});

            return {{
                title: document.title || 'Captured Arena',
                url: window.location.href,
                viewport_width: vw,
                viewport_height: vh,
                dpr,
                floor_y: floorY,
                elements: results
            }};
        }})()"#
    );

    let inspection_val = session.evaluate_json(&inspect_js)?;
    let inspection: JsDomInspection = serde_json::from_value(inspection_val)
        .context("failed to deserialize DOM inspection payload")?;

    // Pass 1: Capture intact screenshot with all UI elements visible
    let intact_png = session.capture_viewport_png_bytes()?;

    // Pass 2: Temporarily hide matched elements to capture clean background.png,
    // and ALWAYS restore original inline styles immediately afterwards!
    let hide_js = r#"new Promise((resolve) => {
        window.__domFighterSavedStyles = [];
        document.querySelectorAll('[data-dom-fighter-id]').forEach((el) => {
            window.__domFighterSavedStyles.push([el, el.getAttribute('style')]);
            el.style.setProperty('transition', 'none', 'important');
            el.style.setProperty('visibility', 'hidden', 'important');
        });
        requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)));
    })"#;

    let bg_capture_result = (|| -> Result<Vec<u8>> {
        session.evaluate_json(hide_js)?;
        session.capture_viewport_png_bytes()
    })();

    let restore_js = r#"(() => {
        if (Array.isArray(window.__domFighterSavedStyles)) {
            for (const [el, prevStyle] of window.__domFighterSavedStyles) {
                if (prevStyle === null) {
                    el.removeAttribute('style');
                } else {
                    el.setAttribute('style', prevStyle);
                }
            }
            delete window.__domFighterSavedStyles;
        }
        document.querySelectorAll('[data-dom-fighter-id]').forEach((el) => {
            el.removeAttribute('data-dom-fighter-id');
        });
        return true;
    })()"#;
    let _ = session.evaluate_json(restore_js);

    let background_png = bg_capture_result?;
    fs::write(output_dir.join("background.png"), &background_png)
        .context("failed to write background.png")?;

    // Crop pixel-accurate sprites from intact_png using actual screenshot-to-viewport scale
    let intact_img =
        image::load_from_memory(&intact_png).context("failed to decode intact viewport PNG")?;
    let img_w = intact_img.width();
    let img_h = intact_img.height();
    let scale_x = img_w as f32 / inspection.viewport_width.max(1.0);
    let scale_y = img_h as f32 / inspection.viewport_height.max(1.0);

    let mut arena_objects = Vec::with_capacity(inspection.elements.len());
    for item in &inspection.elements {
        let Some(mapping) = config.mappings.get(item.mapping_index) else {
            continue;
        };

        let px = (item.x * scale_x).round().max(0.0) as u32;
        let py = (item.y * scale_y).round().max(0.0) as u32;
        let mut pw = (item.w * scale_x).round().max(1.0) as u32;
        let mut ph = (item.h * scale_y).round().max(1.0) as u32;

        if px >= img_w || py >= img_h {
            continue;
        }
        if px + pw > img_w {
            pw = img_w - px;
        }
        if py + ph > img_h {
            ph = img_h - py;
        }
        if pw < 4 || ph < 4 {
            continue;
        }

        let safe_id: String = mapping
            .id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let rel_sprite = format!("sprites/{safe_id}_{:02}.png", item.id);
        let cropped = intact_img.crop_imm(px, py, pw, ph);
        cropped
            .save(output_dir.join(&rel_sprite))
            .with_context(|| format!("failed to write sprite {rel_sprite}"))?;

        arena_objects.push(ArenaObject::from_mapping(
            item.id,
            mapping,
            Rect::new(item.x, item.y, item.w, item.h),
            Some(rel_sprite),
            Some(item.dom_ref.clone()),
            item.label.clone(),
        ));
    }

    let manifest = StageManifest {
        title: inspection.title,
        source_url: inspection.url,
        viewport_width: inspection.viewport_width,
        viewport_height: inspection.viewport_height,
        device_pixel_ratio: inspection.dpr,
        floor_y: inspection.floor_y,
        background_path: "background.png".to_string(),
        objects: arena_objects,
    };

    let manifest_json = manifest.to_json_pretty()?;
    fs::write(output_dir.join("manifest.json"), manifest_json)
        .context("failed to write manifest.json")?;

    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_workspace_mapping_configs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let default_cfg =
            load_mapping_config(Some(&root.join("configs/default.json"))).expect("default.json");
        let vortex_cfg = load_mapping_config(Some(&root.join("configs/vortex_spa.json")))
            .expect("vortex_spa.json");

        assert_eq!(default_cfg.mappings.len(), 4);
        assert_eq!(vortex_cfg.mappings.len(), 4);
        assert_eq!(vortex_cfg.match_rule.host_glob.as_deref(), Some("*vortex*"));
    }

    #[test]
    fn selects_authenticated_tab_by_tab_match() {
        let tabs = vec![
            CdpTargetInfo {
                id: "1".to_string(),
                target_type: "page".to_string(),
                title: "New Tab".to_string(),
                url: "chrome://newtab/".to_string(),
                web_socket_debugger_url: Some("ws://127.0.0.1:9222/devtools/page/1".to_string()),
            },
            CdpTargetInfo {
                id: "2".to_string(),
                target_type: "page".to_string(),
                title: "Vortex SPA — Operations".to_string(),
                url: "https://vortex.internal.corp/app/dashboard".to_string(),
                web_socket_debugger_url: Some("ws://127.0.0.1:9222/devtools/page/2".to_string()),
            },
        ];

        let picked = select_target_tab(&tabs, Some("vortex"), None).expect("matched vortex tab");
        assert_eq!(picked.id, "2");
    }

    #[test]
    fn normalizes_local_html_file_to_file_url() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let demo = root.join("assets/demo_dashboard.html");
        let (url_str, local_path) =
            normalize_target_url(demo.to_str().unwrap()).expect("file url");
        assert!(url_str.starts_with("file:///"));
        assert!(local_path.unwrap().ends_with("assets/demo_dashboard.html"));
    }
}
