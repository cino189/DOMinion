pub mod browser;
pub mod cdp;

use anyhow::{anyhow, bail, Context, Result};
use browser::{default_persistent_profile_dir, discover_browser, ManagedBrowser};
use cdp::{list_page_targets, CdpSession, CdpTargetInfo};
use clap::Args;
use dom_fighter_core::{ArenaObject, ElementMapping, MappingConfig, ObjectRole, Rect, StageManifest};
use image::Rgba;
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
    /// (e.g., SSO/MFA in a web app) and press ENTER when the page is ready to snapshot.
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
struct JsContainedElement {
    id: u32,
    parent_id: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    dom_ref: String,
    label: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsChartRegion {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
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
    #[serde(default)]
    contained_elements: Vec<JsContainedElement>,
    #[serde(default)]
    unextracted_charts: Vec<JsChartRegion>,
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
        println!(" 1. Log into your application in the browser.");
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

    let mappings_meta_json = serde_json::to_string(
        &config
            .mappings
            .iter()
            .enumerate()
            .map(|(idx, m)| {
                let is_bar = m
                    .interactions
                    .on_grab
                    .as_ref()
                    .map(|g| g.action.eq_ignore_ascii_case("pull_bar"))
                    .unwrap_or(false)
                    || m.id.to_ascii_lowercase().contains("bar");
                let priority = if is_bar {
                    0
                } else {
                    match m.role {
                        ObjectRole::HazardProp => 1,
                        ObjectRole::Platform => 2,
                        ObjectRole::ProjectileAmmo => 3,
                    }
                };
                let is_destructible_container = (m.role == ObjectRole::HazardProp
                    || (m.physics.destructible && m.role != ObjectRole::ProjectileAmmo))
                    && m.physics.drop_contents_on_break;
                json!({
                    "index": idx,
                    "selector": m.selector,
                    "is_bar": is_bar,
                    "is_control": m.role == ObjectRole::ProjectileAmmo && !is_bar,
                    "is_destructible_container": is_destructible_container,
                    "priority": priority,
                })
            })
            .collect::<Vec<_>>(),
    )?;
    let floor_sel_json = serde_json::to_string(&config.arena.floor_selector)?;

    let inspect_js = format!(
        r#"(() => {{
            const mappings = {mappings_meta_json}.slice().sort((a, b) => a.priority - b.priority || a.index - b.index);
            const floorSelector = {floor_sel_json};
            const vw = Math.max(window.innerWidth || 1280, 320);
            const vh = Math.max(window.innerHeight || 720, 240);
            const dpr = window.devicePixelRatio || 1;
            const MAX_OBJECTS = 96;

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

            const isVisible = (el) => {{
                const style = window.getComputedStyle(el);
                return style.display !== 'none'
                    && style.visibility !== 'hidden'
                    && parseFloat(style.opacity || '1') >= 0.05;
            }};

            const hasLargeChartDescendant = (el) => {{
                for (const chartEl of el.querySelectorAll('svg, canvas')) {{
                    const cr = chartEl.getBoundingClientRect();
                    if (cr.width >= 120 && cr.height >= 70) return true;
                }}
                return false;
            }};

            const clampRect = (r) => {{
                const x0 = Math.max(0, r.left);
                const y0 = Math.max(0, r.top);
                const x1 = Math.min(vw, r.right);
                const y1 = Math.min(vh, r.bottom);
                return {{ x: x0, y: y0, w: x1 - x0, h: y1 - y0 }};
            }};

            const intersectRect = (a, b) => {{
                const x0 = Math.max(a.x, b.x);
                const y0 = Math.max(a.y, b.y);
                const x1 = Math.min(a.x + a.w, b.x + b.w);
                const y1 = Math.min(a.y + a.h, b.y + b.h);
                return {{ x: x0, y: y0, w: Math.max(0, x1 - x0), h: Math.max(0, y1 - y0) }};
            }};

            // Clip element rect against any scrollable/clipping ancestor so off-scroll table rows
            // never bleed outside their scrollport or overlap panels underneath.
            const visibleClippedRect = (el) => {{
                let cr = clampRect(el.getBoundingClientRect());
                let p = el.parentElement;
                while (p && p !== document.body && p !== document.documentElement && cr.w > 0 && cr.h > 0) {{
                    const cs = window.getComputedStyle(p);
                    const ox = cs.overflowX || cs.overflow || 'visible';
                    const oy = cs.overflowY || cs.overflow || 'visible';
                    const clipsX = ox === 'hidden' || ox === 'clip' || ox === 'auto' || ox === 'scroll';
                    const clipsY = oy === 'hidden' || oy === 'clip' || oy === 'auto' || oy === 'scroll';
                    if (clipsX || clipsY) {{
                        const pr = p.getBoundingClientRect();
                        const x0 = clipsX ? Math.max(cr.x, pr.left) : cr.x;
                        const x1 = clipsX ? Math.min(cr.x + cr.w, pr.right) : cr.x + cr.w;
                        const y0 = clipsY ? Math.max(cr.y, pr.top) : cr.y;
                        const y1 = clipsY ? Math.min(cr.y + cr.h, pr.bottom) : cr.y + cr.h;
                        cr = {{ x: x0, y: y0, w: Math.max(0, x1 - x0), h: Math.max(0, y1 - y0) }};
                    }}
                    p = p.parentElement;
                }}
                return cr;
            }};

            const elementTextValue = (el) => {{
                if ('value' in el && typeof el.value === 'string' && el.value.trim().length > 0) {{
                    return el.value.trim();
                }}
                const txt = (el.innerText || '').trim();
                if (txt.length > 0) return txt;
                if (el.querySelectorAll) {{
                    for (const inp of el.querySelectorAll('input:not([type="hidden"]), textarea, select')) {{
                        if (typeof inp.value === 'string' && inp.value.trim().length > 0) {{
                            return inp.value.trim();
                        }}
                    }}
                }}
                return (el.getAttribute('placeholder') || el.getAttribute('aria-label') || '').trim();
            }};

            const overlapsExistingBar = (boxes, cand) => {{
                for (const b of boxes) {{
                    if (Math.abs(b.x - cand.x) < 4 && Math.abs(b.y - cand.y) < 4 &&
                        Math.abs(b.w - cand.w) < 6 && Math.abs(b.h - cand.h) < 6) {{
                        return true;
                    }}
                }}
                return false;
            }};

            // Discover classless SVG data bars inside any large <svg> chart
            const discoverSvgChartBars = () => {{
                const found = [];
                const boxes = [];
                for (const svg of document.querySelectorAll('svg')) {{
                    if (!isVisible(svg)) continue;
                    const sr = svg.getBoundingClientRect();
                    if (sr.width < 120 || sr.height < 70) continue;

                    for (const shape of svg.querySelectorAll('rect, path')) {{
                        if (shape.closest('defs, clipPath, mask, symbol, marker')) continue;
                        if (!isVisible(shape)) continue;
                        const cs = window.getComputedStyle(shape);
                        const fill = (cs.fill || '').trim().toLowerCase();
                        if (!fill || fill === 'none' || fill === 'transparent' ||
                            fill.startsWith('rgba(0, 0, 0, 0)') ||
                            parseFloat(cs.fillOpacity || '1') < 0.15) {{
                            continue;
                        }}
                        const cr = clampRect(shape.getBoundingClientRect());
                        if (cr.w < 8 || cr.h < 8) continue;
                        // Exclude full-plot background / grid / clip rects and wide line-series paths
                        if (cr.w > sr.width * 0.42 || (cr.w > sr.width * 0.65 && cr.h > sr.height * 0.65)) {{
                            continue;
                        }}
                        const st = shape.tagName.toLowerCase();
                        if (st === 'path') {{
                            const d = shape.getAttribute('d') || '';
                            if (!/[Zz]/.test(d)) continue;
                            // Skip tiny circular scatter markers
                            if (cr.w < 14 && cr.h < 14) continue;
                        }}
                        const isVertBar = cr.w >= 8 && cr.w <= Math.min(145, sr.width * 0.22) && cr.h >= 18;
                        const isHorizBar = cr.h >= 8 && cr.h <= Math.min(90, sr.height * 0.24) && cr.w >= 24;
                        if (!isVertBar && !isHorizBar) continue;
                        if (overlapsExistingBar(boxes, cr)) continue;

                        boxes.push(cr);
                        found.push(shape);
                    }}
                }}
                return found;
            }};

            const seen = new Set();
            const results = [];
            const containedResults = [];
            const svgsWithExtractedBars = new Set();
            const MAX_CHILDREN_PER_CONTAINER = 32;
            const MAX_CONTAINED_TOTAL = 160;
            let nextId = 1;

            const overlapsAcceptedChild = (boxes, cand) => {{
                const candArea = Math.max(1, cand.w * cand.h);
                for (const b of boxes) {{
                    const inter = intersectRect(b, cand);
                    if (inter.w > 0 && inter.h > 0) {{
                        const interArea = inter.w * inter.h;
                        const minArea = Math.min(candArea, Math.max(1, b.w * b.h));
                        if (interArea > 0.30 * minArea) return true;
                    }}
                }}
                return false;
            }};

            const tightenWideCellRect = (el, cr, txt) => {{
                if (cr.w <= 190 || txt.length === 0) return cr;
                const tag = el.tagName.toLowerCase();
                const cs = window.getComputedStyle(el);
                if (tag === 'input' || tag === 'textarea' || tag === 'select') {{
                    const bw = parseFloat(cs.borderTopWidth || '0') + parseFloat(cs.borderBottomWidth || '0');
                    const bg = (cs.backgroundColor || '').trim().toLowerCase();
                    const frameless = bw < 1 || bg === 'transparent' || bg.startsWith('rgba(0, 0, 0, 0)');
                    if (!frameless && cr.w <= 240) return cr;
                    const fontPx = Math.max(10, parseFloat(cs.fontSize || '13') || 13);
                    const estW = Math.min(cr.w, Math.max(54, Math.min(210, txt.length * fontPx * 0.62 + 24)));
                    const align = (cs.textAlign || 'left').toLowerCase();
                    let x = cr.x;
                    if (align === 'right' || align === 'end') {{
                        x = cr.x + cr.w - estW;
                    }} else if (align === 'center') {{
                        x = cr.x + (cr.w - estW) * 0.5;
                    }}
                    return {{ x, y: cr.y, w: estW, h: cr.h }};
                }}
                try {{
                    const range = document.createRange();
                    range.selectNodeContents(el);
                    const tr = intersectRect(clampRect(range.getBoundingClientRect()), cr);
                    if (tr.w >= 14 && tr.w < cr.w - 20) {{
                        const padX = 10;
                        const padY = 5;
                        const x0 = Math.max(cr.x, tr.x - padX);
                        const x1 = Math.min(cr.x + cr.w, tr.x + tr.w + padX);
                        const y0 = Math.max(cr.y, tr.y - padY);
                        const y1 = Math.min(cr.y + cr.h, tr.y + tr.h + padY);
                        if (x1 - x0 >= 22 && y1 - y0 >= 13) {{
                            return {{ x: x0, y: y0, w: Math.min(220, x1 - x0), h: y1 - y0 }};
                        }}
                    }}
                }} catch (_) {{}}
                return {{ x: cr.x, y: cr.y, w: Math.min(220, cr.w), h: cr.h }};
            }};

            // Extract table cells, text boxes (<input>/<textarea>), and controls inside a destructible
            // container so smashing the container in-game drops all its contents onto the floor.
            const extractContainedChildren = (containerEl, parentId, containerRect) => {{
                if (containedResults.length >= MAX_CONTAINED_TOTAL) return;
                const acceptedBoxes = [];
                const localItems = [];

                const tryAcceptChild = (child, isControlPass) => {{
                    if (seen.has(child) || child === containerEl) return false;
                    if (!isVisible(child)) return false;
                    if (child.querySelector && child.querySelector('table, [role="table"], [role="grid"]')) return false;

                    let cr = intersectRect(visibleClippedRect(child), containerRect);
                    if (cr.w < 18 || cr.h < 12) return false;
                    if (cr.w > containerRect.w * 0.92 && cr.h > containerRect.h * 0.85) return false;

                    const rawTxt = elementTextValue(child).replace(/\s+/g, ' ');
                    if (isControlPass) {{
                        if (cr.w < 28 && cr.h < 28 && rawTxt.length === 0) return false;
                        const ctag = child.tagName.toLowerCase();
                        if ((ctag === 'input' || ctag === 'textarea') && rawTxt.length === 0) {{
                            const cs = window.getComputedStyle(child);
                            const bw = parseFloat(cs.borderTopWidth || '0');
                            if (bw < 1) return false;
                        }}
                    }} else {{
                        if (rawTxt.length === 0) return false;
                        // Skip tiny 1-2 digit row index cells (#, 1, 2, ...) so real data cells get slots
                        if (cr.w < 34 && /^(#|\d{{1,2}})$/.test(rawTxt)) return false;
                    }}

                    cr = tightenWideCellRect(child, cr, rawTxt);
                    if (cr.w < 18 || cr.h < 12 || cr.w > 240) return false;
                    if (overlapsAcceptedChild(acceptedBoxes, cr)) return false;

                    seen.add(child);
                    acceptedBoxes.push(cr);

                    const id = nextId++;
                    const ctag = child.tagName.toLowerCase();
                    const rawCls = (child.getAttribute('class') || '').trim();
                    const cls = rawCls ? '.' + rawCls.split(/\s+/).slice(0, 2).join('.') : '';
                    const label = rawTxt ? rawTxt.slice(0, 40) : null;

                    localItems.push({{
                        id,
                        parent_id: parentId,
                        x: cr.x,
                        y: cr.y,
                        w: cr.w,
                        h: cr.h,
                        dom_ref: `${{ctag}}${{cls}}[data-dom-parent-id="${{parentId}}"]`,
                        label
                    }});
                    return true;
                }};

                // Pass 1: text boxes (<input>, <textarea>, [role="textbox"], [contenteditable]) & buttons
                const controls = containerEl.querySelectorAll(
                    'input:not([type="hidden"]):not([type="checkbox"]):not([type="radio"]), textarea, select, [role="textbox"], [contenteditable="true"], button, [role="button"]'
                );
                for (const ctrl of controls) {{
                    if (localItems.length >= MAX_CHILDREN_PER_CONTAINER || containedResults.length + localItems.length >= MAX_CONTAINED_TOTAL) break;
                    tryAcceptChild(ctrl, true);
                }}

                // Pass 2: HTML table cells (<th>, <td>) & ARIA grid cells
                const cells = containerEl.querySelectorAll(
                    'th, td, [role="columnheader"], [role="gridcell"], [role="cell"]'
                );
                for (const cell of cells) {{
                    if (localItems.length >= MAX_CHILDREN_PER_CONTAINER || containedResults.length + localItems.length >= MAX_CONTAINED_TOTAL) break;
                    tryAcceptChild(cell, false);
                }}

                // Pass 3: Fallback for custom CSS-grid / div-based tables without <td> or <input>
                if (localItems.length < 2) {{
                    const leaves = containerEl.querySelectorAll('div, span, p, code, label');
                    for (const leaf of leaves) {{
                        if (localItems.length >= MAX_CHILDREN_PER_CONTAINER || containedResults.length + localItems.length >= MAX_CONTAINED_TOTAL) break;
                        if (leaf.children.length > 0) continue;
                        tryAcceptChild(leaf, false);
                    }}
                }}

                for (const item of localItems) {{
                    containedResults.push(item);
                }}
            }};

            const pushElement = (el, mappingIdx, isBar, isControl, isDestructibleContainer) => {{
                if (seen.has(el) || results.length >= MAX_OBJECTS) return false;
                if (!isVisible(el)) return false;

                const cr = visibleClippedRect(el);
                const w = cr.w;
                const h = cr.h;
                const tag = el.tagName.toLowerCase();
                // Breakable pictures: <img>/<picture> mapped as destructible containers shatter into
                // pieces cut from their own pixels (see `detect_image_pieces_from_rgba`).
                const isImage = isDestructibleContainer && (tag === 'img' || tag === 'picture');
                if (isImage) {{
                    if (w < 64 || h < 48) return false;
                    // Skip pictures already inside a captured card, logo, or video tile.
                    if (el.parentElement && el.parentElement.closest('[data-dom-fighter-id]')) return false;
                    const imgEl = tag === 'img' ? el : el.querySelector('img');
                    if (imgEl && (!imgEl.complete || imgEl.naturalWidth === 0)) return false;
                }}
                if (isBar) {{
                    if (w < 8 || h < 8 || (w < 16 && h < 16)) return false;
                }} else if (isControl) {{
                    // Skip tiny 16x16 icon-only clear/chevron buttons so real UI controls & cards get slots
                    const txt = elementTextValue(el);
                    if (w < 26 && h < 22 && txt.length === 0) return false;
                    if (w < 18 || h < 14) return false;
                }} else {{
                    if (w < 18 || h < 12) return false;
                }}

                // Never capture giant root wrappers, table wrappers, or chart wrapper panels as single cards!
                if (w > vw * 0.94 && h > vh * 0.80) return false;
                const isTableLike = tag === 'table' || el.getAttribute('role') === 'table' || el.getAttribute('role') === 'grid';
                if (!isBar && !isTableLike && !isImage) {{
                    if (el.querySelector('table, [role="table"], [role="grid"]')) return false;
                    if (tag !== 'svg' && tag !== 'canvas' && hasLargeChartDescendant(el)) return false;
                    if (w > vw * 0.34 && h > vh * 0.24) return false;
                    if ((w > vw * 0.55 || h > vh * 0.50) && el.querySelectorAll('button, a[href]').length > 2) return false;
                }}

                seen.add(el);
                if (isBar) {{
                    const ownerSvg = el.closest('svg');
                    if (ownerSvg) svgsWithExtractedBars.add(ownerSvg);
                }}

                const id = nextId++;
                el.setAttribute('data-dom-fighter-id', String(id));

                const rawText = elementTextValue(el).replace(/\s+/g, ' ');
                const label = rawText ? rawText.slice(0, 40) : null;
                const rawCls = (el.getAttribute('class') || '').trim();
                const cls = rawCls ? '.' + rawCls.split(/\s+/).slice(0, 2).join('.') : '';

                results.push({{
                    id,
                    mapping_index: mappingIdx,
                    x: cr.x,
                    y: cr.y,
                    w,
                    h,
                    dom_ref: `${{tag}}${{cls}}[data-dom-fighter-id="${{id}}"]`,
                    label
                }});

                if (isDestructibleContainer) {{
                    extractContainedChildren(el, id, cr);
                }}
                return true;
            }};

            for (const m of mappings) {{
                let nodes = [];
                try {{
                    nodes = Array.from(document.querySelectorAll(m.selector));
                }} catch (_) {{}}
                if (m.is_bar) {{
                    for (const extraBar of discoverSvgChartBars()) {{
                        if (!nodes.includes(extraBar)) nodes.push(extraBar);
                    }}
                }}
                for (const el of nodes) {{
                    if (results.length >= MAX_OBJECTS) break;
                    pushElement(el, m.index, m.is_bar, m.is_control, m.is_destructible_container);
                }}
            }}

            // Record any large <canvas> (or <svg> with 0 DOM bars) so Rust can extract bitmap bars!
            const unextractedCharts = [];
            for (const chartEl of document.querySelectorAll('canvas, svg')) {{
                if (!isVisible(chartEl)) continue;
                if (chartEl.tagName.toLowerCase() === 'svg' && svgsWithExtractedBars.has(chartEl)) continue;
                const cr = clampRect(chartEl.getBoundingClientRect());
                if (cr.w >= 160 && cr.h >= 90) {{
                    unextractedCharts.push(cr);
                }}
            }}

            return {{
                title: document.title || 'Captured Arena',
                url: window.location.href,
                viewport_width: vw,
                viewport_height: vh,
                dpr,
                floor_y: floorY,
                elements: results,
                contained_elements: containedResults,
                unextracted_charts: unextractedCharts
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

    // Crop pixel-accurate sprites from intact_png using actual screenshot-to-viewport scale
    let intact_img =
        image::load_from_memory(&intact_png).context("failed to decode intact viewport PNG")?;
    let mut background_img = image::load_from_memory(&background_png)
        .context("failed to decode background viewport PNG")?
        .into_rgba8();
    let img_w = intact_img.width();
    let img_h = intact_img.height();
    let scale_x = img_w as f32 / inspection.viewport_width.max(1.0);
    let scale_y = img_h as f32 / inspection.viewport_height.max(1.0);

    let mut arena_objects =
        Vec::with_capacity(inspection.elements.len() + inspection.contained_elements.len() + 16);
    let mut container_sprites: std::collections::HashMap<u32, image::RgbaImage> =
        std::collections::HashMap::new();
    let mut max_id = 0u32;
    for item in &inspection.elements {
        max_id = max_id.max(item.id);
        let Some(mapping) = config.mappings.get(item.mapping_index) else {
            continue;
        };

        let px = (item.x * scale_x).round().max(0.0) as u32;
        let py = (item.y * scale_y).round().max(0.0) as u32;
        if px >= img_w || py >= img_h {
            continue;
        }
        // Clamp instead of `px + pw > img_w`: a huge DOM rect saturates to u32::MAX and would overflow.
        let pw = ((item.w * scale_x).round().max(1.0) as u32).min(img_w - px);
        let ph = ((item.h * scale_y).round().max(1.0) as u32).min(img_h - py);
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

        let obj = ArenaObject::from_mapping(
            item.id,
            mapping,
            Rect::new(item.x, item.y, item.w, item.h),
            Some(rel_sprite),
            Some(item.dom_ref.clone()),
            item.label.clone(),
        );
        if obj.is_destructible_container() {
            container_sprites.insert(item.id, cropped.to_rgba8());
        }
        arena_objects.push(obj);
    }

    // Register DOM cells, text boxes (<input>), and buttons extracted inside destructible tables
    // as UV-mapped child objects so breaking a table drops them onto the floor!
    let parent_rects: std::collections::HashMap<u32, Rect> = arena_objects
        .iter()
        .filter(|o| o.is_destructible_container())
        .map(|o| (o.id, o.rect))
        .collect();
    for child in &inspection.contained_elements {
        max_id = max_id.max(child.id);
        let Some(&prect) = parent_rects.get(&child.parent_id) else {
            continue;
        };
        if prect.w < 8.0 || prect.h < 8.0 {
            continue;
        }
        let u0 = ((child.x - prect.x) / prect.w).clamp(0.0, 1.0);
        let v0 = ((child.y - prect.y) / prect.h).clamp(0.0, 1.0);
        let u1 = ((child.x + child.w - prect.x) / prect.w).clamp(u0, 1.0);
        let v1 = ((child.y + child.h - prect.y) / prect.h).clamp(v0, 1.0);
        if u1 - u0 < 0.01 || v1 - v0 < 0.01 {
            continue;
        }
        arena_objects.push(ArenaObject::contained_cell(
            child.id,
            child.parent_id,
            Rect::new(child.x, child.y, child.w, child.h),
            child.parent_id,
            Rect::new(u0, v0, u1 - u0, v1 - v0),
            Some(child.dom_ref.clone()),
            child.label.clone(),
        ));
    }

    // Fallback bitmap bar extraction for HTML5 <canvas> charts (e.g., ECharts / Chart.js)
    // or custom chart regions where bars have no individual DOM nodes!
    let mut background_modified = false;
    if !inspection.unextracted_charts.is_empty() && arena_objects.len() < 96 {
        let bar_mapping: ElementMapping = config
            .mappings
            .iter()
            .find(|m| {
                m.interactions
                    .on_grab
                    .as_ref()
                    .map(|g| g.action.eq_ignore_ascii_case("pull_bar"))
                    .unwrap_or(false)
                    || m.id.to_ascii_lowercase().contains("bar")
            })
            .cloned()
            .unwrap_or_else(|| MappingConfig::default_heuristic().mappings[2].clone());

        let safe_id: String = bar_mapping
            .id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let intact_rgba = intact_img.to_rgba8();

        for chart in &inspection.unextracted_charts {
            let cx = (chart.x * scale_x).round().max(0.0) as u32;
            let cy = (chart.y * scale_y).round().max(0.0) as u32;
            let cw = ((chart.w * scale_x).round().max(1.0) as u32).min(img_w.saturating_sub(cx));
            let ch = ((chart.h * scale_y).round().max(1.0) as u32).min(img_h.saturating_sub(cy));
            if cw < 80 || ch < 50 {
                continue;
            }

            let detected = detect_bitmap_chart_bars(&intact_rgba, cx, cy, cw, ch);
            for (bar_idx, bar) in detected.into_iter().enumerate() {
                if arena_objects.len() >= 96 {
                    break;
                }
                max_id += 1;
                let id = max_id;
                let rel_sprite = format!("sprites/{safe_id}_{id:02}.png");
                let cropped = intact_img.crop_imm(bar.px, bar.py, bar.pw, bar.ph);
                cropped
                    .save(output_dir.join(&rel_sprite))
                    .with_context(|| format!("failed to write canvas bar sprite {rel_sprite}"))?;

                // Erase just this bar rectangle from background_img using the chart background color
                let fill_px = Rgba([bar.bg_rgb[0], bar.bg_rgb[1], bar.bg_rgb[2], 255]);
                let ex1 = (bar.px + bar.pw + 1).min(background_img.width());
                let ey1 = (bar.py + bar.ph + 1).min(background_img.height());
                for yy in bar.py.saturating_sub(1)..ey1 {
                    for xx in bar.px.saturating_sub(1)..ex1 {
                        background_img.put_pixel(xx, yy, fill_px);
                    }
                }
                background_modified = true;

                let css_rect = Rect::new(
                    bar.px as f32 / scale_x,
                    bar.py as f32 / scale_y,
                    bar.pw as f32 / scale_x,
                    bar.ph as f32 / scale_y,
                );
                arena_objects.push(ArenaObject::from_mapping(
                    id,
                    &bar_mapping,
                    css_rect,
                    Some(rel_sprite),
                    Some(format!("canvas.chart-bar[data-bar-index=\"{}\"]", bar_idx + 1)),
                    Some(format!("Chart Bar #{}", bar_idx + 1)),
                ));
            }
        }
    }

    if background_modified {
        background_img
            .save(output_dir.join("background.png"))
            .context("failed to write inpainted background.png")?;
    } else {
        fs::write(output_dir.join("background.png"), &background_png)
            .context("failed to write background.png")?;
    }

    let mut manifest = StageManifest {
        title: inspection.title,
        source_url: inspection.url,
        viewport_width: inspection.viewport_width,
        viewport_height: inspection.viewport_height,
        device_pixel_ratio: inspection.dpr,
        floor_y: inspection.floor_y,
        background_path: "background.png".to_string(),
        objects: arena_objects,
    };

    // Fallback bitmap cell detection for canvas/virtualized tables whose DOM had no cell elements
    manifest.populate_missing_container_cells(|cid| {
        container_sprites
            .get(&cid)
            .map(|img| (img.as_raw().as_slice(), img.width(), img.height()))
    });

    let manifest_json = manifest.to_json_pretty()?;
    fs::write(output_dir.join("manifest.json"), manifest_json)
        .context("failed to write manifest.json")?;

    Ok(manifest)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedBitmapBar {
    pub px: u32,
    pub py: u32,
    pub pw: u32,
    pub ph: u32,
    pub bg_rgb: [u8; 3],
}

/// Scans a rendered chart region (such as an HTML5 `<canvas>` bar chart) for solid-colored
/// vertical bar columns, bridging thin line-series overlays that cross the bars.
pub fn detect_bitmap_chart_bars(
    img: &image::RgbaImage,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
) -> Vec<DetectedBitmapBar> {
    let fits = |start: u32, len: u32, max: u32| start.checked_add(len).is_some_and(|end| end <= max);
    if rw < 60 || rh < 40 || !fits(rx, rw, img.width()) || !fits(ry, rh, img.height()) {
        return Vec::new();
    }

    // Sample corner/margin pixels to estimate the chart card background color
    let sample_pts = [
        (rx + 6, ry + 6),
        (rx + rw.saturating_sub(7), ry + 6),
        (rx + 6, ry + rh / 2),
        (rx + rw.saturating_sub(7), ry + rh / 2),
    ];
    let mut rs = [0u8; 4];
    let mut gs = [0u8; 4];
    let mut bs = [0u8; 4];
    for (i, (sx, sy)) in sample_pts.into_iter().enumerate() {
        let p = img.get_pixel(sx.min(img.width() - 1), sy.min(img.height() - 1));
        rs[i] = p[0];
        gs[i] = p[1];
        bs[i] = p[2];
    }
    rs.sort_unstable();
    gs.sort_unstable();
    bs.sort_unstable();
    let bg = [rs[1], gs[1], bs[1]];

    let is_bar_px = |p: &Rgba<u8>| -> bool {
        let dr = p[0] as i32 - bg[0] as i32;
        let dg = p[1] as i32 - bg[1] as i32;
        let db = p[2] as i32 - bg[2] as i32;
        let dist2 = dr * dr + dg * dg + db * db;
        let max_c = p[0].max(p[1]).max(p[2]);
        let min_c = p[0].min(p[1]).min(p[2]);
        dist2 > 1800 && (max_c - min_c) > 32
    };

    // Per-column longest contiguous vertical run of roughly uniform saturated bar fill
    let mut col_runs: Vec<(u32, u32, u32)> = Vec::with_capacity(rw as usize);
    for dx in 0..rw {
        let x = rx + dx;
        let mut best_len = 0u32;
        let mut best_y0 = 0u32;
        let mut best_y1 = 0u32;
        let mut dy = 0u32;
        while dy < rh {
            let p = img.get_pixel(x, ry + dy);
            if is_bar_px(p) {
                let y0 = dy;
                let (r0, g0, b0) = (p[0] as i32, p[1] as i32, p[2] as i32);
                let mut gaps = 0u32;
                dy += 1;
                while dy < rh {
                    let q = img.get_pixel(x, ry + dy);
                    let diff = (q[0] as i32 - r0).abs()
                        + (q[1] as i32 - g0).abs()
                        + (q[2] as i32 - b0).abs();
                    if diff < 56 {
                        gaps = 0;
                    } else if gaps < 4 {
                        // Bridge 1-3px line-series overlays crossing across a bar
                        gaps += 1;
                    } else {
                        break;
                    }
                    dy += 1;
                }
                let y1 = dy - gaps;
                if y1 - y0 > best_len {
                    best_len = y1 - y0;
                    best_y0 = y0;
                    best_y1 = y1;
                }
            } else {
                dy += 1;
            }
        }
        col_runs.push((best_len, best_y0, best_y1));
    }

    let min_h = (rh / 8).max(18);
    let max_bar_w = (rw / 5).max(16);
    let mut candidates = Vec::new();
    let mut dx = 0usize;
    while dx < rw as usize {
        let (len, y0, y1) = col_runs[dx];
        if len >= min_h {
            let x0 = dx;
            let mut ys0 = vec![y0];
            let mut ys1 = vec![y1];
            dx += 1;
            while dx < rw as usize
                && col_runs[dx].0 >= min_h
                && (col_runs[dx].2 as i32 - y1 as i32).abs() <= 8
            {
                ys0.push(col_runs[dx].1);
                ys1.push(col_runs[dx].2);
                dx += 1;
            }
            let bw = (dx - x0) as u32;
            if bw >= 10 && bw <= max_bar_w {
                ys0.sort_unstable();
                ys1.sort_unstable();
                let top = ys0[ys0.len() / 2];
                let bot = ys1[ys1.len() / 2];
                if bot > top + 14 {
                    candidates.push(DetectedBitmapBar {
                        px: rx + x0 as u32,
                        py: ry + top,
                        pw: bw,
                        ph: bot - top,
                        bg_rgb: bg,
                    });
                }
            }
        } else {
            dx += 1;
        }
    }

    // Require at least 2 bars in a chart series so solid decorative badges aren't misclassified
    if candidates.len() < 2 {
        return Vec::new();
    }
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_workspace_mapping_configs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let default_cfg =
            load_mapping_config(Some(&root.join("configs/default.json"))).expect("default.json");

        assert_eq!(default_cfg.mappings.len(), 5);
        let images = default_cfg
            .mappings
            .iter()
            .find(|m| m.id == "images")
            .expect("images mapping");
        assert!(images.physics.destructible && images.physics.drop_contents_on_break);

        let onestream_cfg = load_mapping_config(Some(&root.join("configs/onestream.json")))
            .expect("onestream.json");
        assert!(onestream_cfg.mappings.iter().any(|m| m.id == "onestream-images"));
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
                title: "Acme Ops — Operations".to_string(),
                url: "https://ops.acme.example/app/dashboard".to_string(),
                web_socket_debugger_url: Some("ws://127.0.0.1:9222/devtools/page/2".to_string()),
            },
        ];

        let picked = select_target_tab(&tabs, Some("acme"), None).expect("matched acme tab");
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

    #[test]
    fn detects_individual_bars_inside_canvas_bar_chart_with_line_overlay() {
        let mut img = image::RgbaImage::from_pixel(420, 220, Rgba([31, 41, 55, 255]));
        // Paint 4 vertical blue bars with different heights
        let bar_specs = [(40u32, 60u32, 36u32, 130u32), (110, 50, 36, 140), (180, 70, 36, 120), (250, 45, 36, 145)];
        for &(bx, by, bw, bh) in &bar_specs {
            for y in by..(by + bh) {
                for x in bx..(bx + bw) {
                    img.put_pixel(x, y, Rgba([58, 106, 192, 255]));
                }
            }
        }
        // Paint a 2px purple horizontal line overlay crossing right across all 4 bars
        for x in 30..310 {
            img.put_pixel(x, 85, Rgba([168, 118, 220, 255]));
            img.put_pixel(x, 86, Rgba([168, 118, 220, 255]));
        }

        let detected = detect_bitmap_chart_bars(&img, 0, 0, 420, 220);
        assert_eq!(detected.len(), 4);
        for (got, &(_, expected_y, expected_w, expected_h)) in detected.iter().zip(&bar_specs) {
            assert_eq!(got.pw, expected_w);
            assert!((got.py as i32 - expected_y as i32).abs() <= 2);
            assert!((got.ph as i32 - expected_h as i32).abs() <= 2);
        }
    }

    #[test]
    fn extracts_contained_cells_from_demo_and_vortex_table_sprites() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");

        // 1. Demo dashboard table (`data_tables_08.png`: 3 cols x 4 rows = 12 cells)
        let demo_dir = root.join("stages/demo_stage");
        let mut demo_manifest = StageManifest::from_json_str(
            &fs::read_to_string(demo_dir.join("manifest.json")).unwrap(),
        )
        .unwrap();
        let demo_table_img = image::open(demo_dir.join("sprites/data_tables_08.png"))
            .unwrap()
            .into_rgba8();
        let added_demo = demo_manifest.populate_missing_container_cells(|cid| {
            (cid == 8).then(|| {
                (
                    demo_table_img.as_raw().as_slice(),
                    demo_table_img.width(),
                    demo_table_img.height(),
                )
            })
        });
        assert_eq!(
            added_demo, 12,
            "demo ops-table should yield all 12 cells (3 columns x 4 rows)"
        );

        // 2. Vortex Quant arena tables (`vortex_tables_45..47.png` + existing header buttons)
        let vortex_dir = root.join("stages/vortex_arena");
        let mut vortex_manifest = StageManifest::from_json_str(
            &fs::read_to_string(vortex_dir.join("manifest.json")).unwrap(),
        )
        .unwrap();
        let mut table_imgs = std::collections::HashMap::new();
        for obj in &vortex_manifest.objects {
            if obj.is_destructible_container() {
                if let Some(ref rel) = obj.sprite_path {
                    let rgba = image::open(vortex_dir.join(rel)).unwrap().into_rgba8();
                    table_imgs.insert(obj.id, rgba);
                }
            }
        }
        let added_vortex = vortex_manifest.populate_missing_container_cells(|cid| {
            table_imgs
                .get(&cid)
                .map(|img| (img.as_raw().as_slice(), img.width(), img.height()))
        });
        assert!(
            added_vortex >= 20,
            "vortex tables should extract data cells/text boxes from table sprites, got {added_vortex}"
        );

        let normalized = vortex_manifest.normalized_for_gameplay();
        for tid in [45u32, 46u32, 47u32] {
            let child_count = normalized
                .objects
                .iter()
                .filter(|o| o.parent_id == Some(tid))
                .count();
            assert!(
                child_count >= 4,
                "vortex table #{tid} should have contained child objects ready to drop (got {child_count})"
            );
        }
    }
}
