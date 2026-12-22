use anyhow::{Context, Result, anyhow, bail};
use std::env;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub enum BrowserExecutable {
    Native(PathBuf),
    Flatpak { app_id: String },
}

impl BrowserExecutable {
    pub fn display_name(&self) -> String {
        match self {
            Self::Native(p) => p.display().to_string(),
            Self::Flatpak { app_id } => format!("flatpak ({app_id})"),
        }
    }
}

pub fn discover_browser(override_bin: Option<&str>) -> Result<BrowserExecutable> {
    if let Some(bin) = override_bin {
        if bin.starts_with("flatpak:") {
            let app_id = bin.trim_start_matches("flatpak:").to_string();
            return Ok(BrowserExecutable::Flatpak { app_id });
        }
        let p = PathBuf::from(bin);
        if p.exists() {
            return Ok(BrowserExecutable::Native(p));
        }
        if let Some(found) = which_in_path(bin) {
            return Ok(BrowserExecutable::Native(found));
        }
        bail!("Specified browser binary '{bin}' was not found");
    }

    let candidates = [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "brave-browser",
        "microsoft-edge",
    ];
    for name in candidates {
        if let Some(found) = which_in_path(name) {
            return Ok(BrowserExecutable::Native(found));
        }
    }

    let flatpak_apps = [
        "com.google.Chrome",
        "org.chromium.Chromium",
        "com.brave.Browser",
        "com.microsoft.Edge",
    ];
    if which_in_path("flatpak").is_some() {
        for app_id in flatpak_apps {
            let export_bin = Path::new("/var/lib/flatpak/exports/bin").join(app_id);
            let user_export = env::var_os("HOME")
                .map(PathBuf::from)
                .map(|h| h.join(".local/share/flatpak/exports/bin").join(app_id));
            if export_bin.exists() || user_export.map(|p| p.exists()).unwrap_or(false) {
                return Ok(BrowserExecutable::Flatpak {
                    app_id: app_id.to_string(),
                });
            }
        }
    }

    bail!(
        "No Chromium-based browser found (checked google-chrome, chromium, brave, edge, and Flatpak Chrome). \
         Pass --chrome-bin <path> or attach to an open browser via --cdp-url http://127.0.0.1:9222"
    )
}

fn which_in_path(bin_name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn allocate_free_local_port() -> Result<u16> {
    let listener =
        TcpListener::bind("127.0.0.1:0").context("failed to bind ephemeral localhost port")?;
    Ok(listener.local_addr()?.port())
}

pub fn default_persistent_profile_dir(browser: &BrowserExecutable) -> Result<PathBuf> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("HOME environment variable is not set"))?;
    let dir = match browser {
        // Inside Flatpak's per-app data directory so Flatpak Chrome always has write access
        // without extra sandbox overrides, persisting SPA cookies/SSO sessions across runs!
        BrowserExecutable::Flatpak { app_id } => home
            .join(".var/app")
            .join(app_id)
            .join("data/dom-fighter-profile"),
        BrowserExecutable::Native(_) => home.join(".local/share/dom-fighter/chrome-profile"),
    };
    fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create profile dir {}", dir.display()))?;
    Ok(dir)
}

/// Inside Flatpak's mount namespace, `~/.var/app/<app_id>/{data,cache,config}` is mounted
/// at `/var/{data,cache,config}` rather than the host `~/.var/app/...` path.
fn host_to_flatpak_container_path(app_id: &str, host_path: &Path) -> PathBuf {
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        let app_base = home.join(".var/app").join(app_id);
        for subdir in ["data", "cache", "config"] {
            let host_sub = app_base.join(subdir);
            if let Ok(rel) = host_path.strip_prefix(&host_sub) {
                return Path::new("/var").join(subdir).join(rel);
            }
        }
    }
    host_path.to_path_buf()
}

pub struct ManagedBrowser {
    child: Child,
    pub cdp_base_url: String,
    temp_profile_dir: Option<PathBuf>,
    stderr_log_path: PathBuf,
}

impl ManagedBrowser {
    pub fn launch(
        browser: &BrowserExecutable,
        headless: bool,
        profile_dir: Option<PathBuf>,
        initial_url: &str,
        viewport: (u32, u32),
        extra_readable_path: Option<&Path>,
    ) -> Result<Self> {
        let port = allocate_free_local_port()?;
        let mut temp_profile_dir = None;

        let actual_profile_dir = match profile_dir {
            Some(dir) => {
                fs::create_dir_all(&dir)?;
                dir
            }
            None => {
                let base = match browser {
                    BrowserExecutable::Flatpak { app_id } => env::var_os("HOME")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| PathBuf::from("/tmp"))
                        .join(".var/app")
                        .join(app_id)
                        .join("cache"),
                    BrowserExecutable::Native(_) => env::temp_dir(),
                };
                let dir = base.join(format!(
                    "dom-fighter-headless-{}-{port}",
                    std::process::id()
                ));
                fs::create_dir_all(&dir)?;
                temp_profile_dir = Some(dir.clone());
                dir
            }
        };

        let container_profile_arg = match browser {
            BrowserExecutable::Flatpak { app_id } => {
                host_to_flatpak_container_path(app_id, &actual_profile_dir)
            }
            BrowserExecutable::Native(_) => actual_profile_dir.clone(),
        };

        let mut cmd = match browser {
            BrowserExecutable::Native(bin) => Command::new(bin),
            BrowserExecutable::Flatpak { app_id } => {
                let mut c = Command::new("flatpak");
                c.arg("run");
                // Only add --filesystem if user passed a custom host path outside ~/.var/app/<app_id>
                if container_profile_arg == actual_profile_dir {
                    c.arg(format!("--filesystem={}:rw", actual_profile_dir.display()));
                }
                if let Some(read_path) = extra_readable_path {
                    let dir = if read_path.is_dir() {
                        read_path
                    } else {
                        read_path.parent().unwrap_or(read_path)
                    };
                    c.arg(format!("--filesystem={}:ro", dir.display()));
                }
                c.arg(app_id);
                c
            }
        };

        cmd.arg(format!("--remote-debugging-port={port}"))
            .arg("--remote-allow-origins=*")
            .arg(format!(
                "--user-data-dir={}",
                container_profile_arg.display()
            ))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg(format!("--window-size={},{}", viewport.0, viewport.1));

        if headless {
            cmd.arg("--headless=new")
                .arg("--disable-gpu")
                .arg("--hide-scrollbars")
                .arg("--mute-audio");
        }

        let stderr_log_path = env::temp_dir().join(format!(
            "dom-fighter-browser-{}-{port}.log",
            std::process::id()
        ));
        let stderr_file = fs::File::create(&stderr_log_path)
            .context("failed to create temporary browser stderr log")?;
        let stdout_file = stderr_file.try_clone()?;

        cmd.arg(initial_url)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout_file))
            .stderr(Stdio::from(stderr_file));

        let child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn browser {}", browser.display_name()))?;

        let cdp_base_url = format!("http://127.0.0.1:{port}");
        let mut managed = Self {
            child,
            cdp_base_url,
            temp_profile_dir,
            stderr_log_path,
        };
        managed.wait_until_ready(Duration::from_secs(15))?;
        Ok(managed)
    }

    fn read_stderr_snippet(&self) -> String {
        fs::read_to_string(&self.stderr_log_path)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    fn wait_until_ready(&mut self, timeout: Duration) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if let Some(status) = self.child.try_wait()? {
                let log = self.read_stderr_snippet();
                bail!(
                    "Browser exited immediately with status {status}.\nBrowser output:\n{log}\n\
                     (If Chrome is already open using the same profile, pass --cdp-url or let dom-fighter use its dedicated profile.)"
                );
            }
            if crate::cdp::http_get_raw(&format!("{}/json/version", self.cdp_base_url)).is_ok() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(120));
        }
        let log = self.read_stderr_snippet();
        bail!(
            "Timed out waiting for browser CDP endpoint at {}.\nBrowser output:\n{}",
            self.cdp_base_url,
            log
        )
    }
}

impl Drop for ManagedBrowser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.stderr_log_path);
        if let Some(dir) = self.temp_profile_dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}
