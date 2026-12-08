use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;
use tauri::State;

const DEFAULT_DAEMON_BASE: &str = "http://127.0.0.1:18790";

struct DaemonEndpointState {
    base_url: Mutex<String>,
}

impl Default for DaemonEndpointState {
    fn default() -> Self {
        let initial = std::env::var("AGENTLOOM_DAEMON_URL")
            .ok()
            .and_then(|v| normalize_daemon_url(&v))
            .unwrap_or_else(|| DEFAULT_DAEMON_BASE.to_string());
        Self {
            base_url: Mutex::new(initial),
        }
    }
}

impl DaemonEndpointState {
    fn current(&self) -> String {
        self.base_url
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| DEFAULT_DAEMON_BASE.to_string())
    }

    fn set(&self, url: String) {
        if let Ok(mut guard) = self.base_url.lock() {
            *guard = url;
        }
    }
}

#[cfg(desktop)]
struct WindowBehaviorState {
    close_behavior: Mutex<String>,
}

#[cfg(desktop)]
impl Default for WindowBehaviorState {
    fn default() -> Self {
        Self {
            close_behavior: Mutex::new("destroy_webview_keep_tray".to_string()),
        }
    }
}

#[cfg(desktop)]
impl WindowBehaviorState {
    fn current(&self) -> String {
        self.close_behavior
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "destroy_webview_keep_tray".to_string())
    }

    fn set(&self, behavior: String) {
        if let Ok(mut guard) = self.close_behavior.lock() {
            *guard = behavior;
        }
    }
}

fn normalize_daemon_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

#[cfg(desktop)]
enum SidecarHandle {
    Tauri(tauri_plugin_shell::process::CommandChild),
    Direct(std::process::Child),
}

#[cfg(desktop)]
struct TrayMenuItems {
    open_item: tauri::menu::MenuItem<tauri::Wry>,
    sync_item: tauri::menu::MenuItem<tauri::Wry>,
    quit_item: tauri::menu::MenuItem<tauri::Wry>,
}

#[cfg(desktop)]
#[derive(Default)]
struct TrayMenuState {
    items: Mutex<Option<TrayMenuItems>>,
}

#[cfg(desktop)]
fn detect_initial_is_zh() -> bool {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(key) {
            let lower = val.to_ascii_lowercase();
            if lower.starts_with("zh") {
                return true;
            }
            if !lower.is_empty() && !lower.starts_with("c") && !lower.starts_with("posix") {
                return false;
            }
        }
    }
    false
}

#[cfg(desktop)]
fn tray_labels(is_zh: bool) -> (&'static str, &'static str, &'static str) {
    if is_zh {
        ("打开 AgentLoom", "立即同步", "退出")
    } else {
        ("Open AgentLoom", "Sync Now", "Quit")
    }
}

#[tauri::command]
fn sync_tray_locale(app: tauri::AppHandle, locale: String) -> Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri::Manager;
        let is_zh = locale.to_ascii_lowercase().starts_with("zh");
        let (open_lbl, sync_lbl, quit_lbl) = tray_labels(is_zh);
        if let Some(state) = app.try_state::<TrayMenuState>()
            && let Ok(guard) = state.items.lock()
            && let Some(ref items) = *guard
        {
            let _ = items.open_item.set_text(open_lbl);
            let _ = items.sync_item.set_text(sync_lbl);
            let _ = items.quit_item.set_text(quit_lbl);
        }
    }
    #[cfg(not(desktop))]
    let _ = (&app, &locale);
    Ok(())
}

#[cfg(desktop)]
#[derive(Default)]
struct ManagedSidecar {
    child: Mutex<Option<SidecarHandle>>,
}

#[cfg(desktop)]
impl ManagedSidecar {
    fn set(&self, child: SidecarHandle) {
        if let Ok(mut guard) = self.child.lock() {
            *guard = Some(child);
        }
    }

    fn stop(&self) {
        if let Ok(mut guard) = self.child.lock()
            && let Some(handle) = guard.take()
        {
            match handle {
                SidecarHandle::Tauri(child) => {
                    let _ = child.kill();
                }
                SidecarHandle::Direct(mut child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
    }
}

fn build_local_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

#[cfg(desktop)]
async fn is_daemon_ready(client: &reqwest::Client, base_url: &str) -> bool {
    let url = format!("{base_url}/api/v1/health");
    client
        .get(&url)
        .timeout(Duration::from_millis(450))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

#[cfg(desktop)]
async fn sync_initial_window_behavior(app: &tauri::AppHandle, base_url: &str) {
    use tauri::Manager;
    let Ok(client) = build_local_client() else {
        return;
    };
    let url = format!("{base_url}/api/v1/settings");
    if let Ok(resp) = client
        .get(&url)
        .timeout(Duration::from_millis(800))
        .send()
        .await
        && let Ok(val) = resp.json::<Value>().await
        && let Some(behavior) = val
            .get("appearance")
            .and_then(|a| a.get("closeWindowBehavior"))
            .and_then(Value::as_str)
    {
        app.state::<WindowBehaviorState>().set(behavior.to_string());
    }
}

#[cfg(desktop)]
fn resolve_device_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .or_else(|_| std::env::var("HOST"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("agentloom-{}", std::env::consts::OS))
}

#[cfg(desktop)]
fn spawn_portable_sibling_loom(args: &[&str]) -> Option<SidecarHandle> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let binary_name = if cfg!(windows) { "loom.exe" } else { "loom" };
    let candidate = exe_dir.join(binary_name);
    if !candidate.is_file() {
        return None;
    }
    let mut cmd = std::process::Command::new(candidate);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().ok().map(SidecarHandle::Direct)
}

#[cfg(desktop)]
fn ensure_bundled_daemon_started(app: &tauri::AppHandle) {
    use tauri::Manager;
    use tauri_plugin_shell::ShellExt;

    let base_url = app.state::<DaemonEndpointState>().current();
    let already_up = tauri::async_runtime::block_on(async {
        match build_local_client() {
            Ok(client) => is_daemon_ready(&client, &base_url).await,
            Err(_) => false,
        }
    });
    if already_up {
        tauri::async_runtime::block_on(sync_initial_window_behavior(app, &base_url));
        return;
    }
    let host_name = resolve_device_name();
    let args = [
        "daemon",
        "--bind",
        "0.0.0.0:18790",
        "--enable-webui",
        "--enable-mdns",
        "--device-name",
        &host_name,
        "--sync-interval-secs",
        "30",
    ];

    let spawned = app
        .shell()
        .sidecar("loom")
        .ok()
        .and_then(|cmd| cmd.args(args).spawn().ok())
        .map(|(_rx, child)| SidecarHandle::Tauri(child))
        .or_else(|| spawn_portable_sibling_loom(&args));

    if let Some(handle) = spawned {
        app.state::<ManagedSidecar>().set(handle);
        tauri::async_runtime::block_on(async {
            if let Ok(client) = build_local_client() {
                for _ in 0..25 {
                    if is_daemon_ready(&client, &base_url).await {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(120)).await;
                }
            }
            sync_initial_window_behavior(app, &base_url).await;
        });
    }
}

#[cfg(desktop)]
fn show_or_reopen_main_window(app_handle: &tauri::AppHandle) {
    use tauri::Manager;
    use tauri::WebviewUrl;
    use tauri::WebviewWindowBuilder;

    if let Some(win) = app_handle.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    } else {
        let _ = WebviewWindowBuilder::new(app_handle, "main", WebviewUrl::App("index.html".into()))
            .title("AgentLoom")
            .inner_size(1220.0, 800.0)
            .min_inner_size(380.0, 640.0)
            .build();
    }
}

#[tauri::command]
fn set_daemon_base_url(
    endpoint: State<'_, DaemonEndpointState>,
    url: String,
) -> Result<String, String> {
    let normalized = normalize_daemon_url(&url)
        .ok_or_else(|| "daemon url must start with http:// or https://".to_string())?;
    endpoint.set(normalized.clone());
    Ok(normalized)
}

#[tauri::command]
async fn loom_rpc(
    app: tauri::AppHandle,
    endpoint: State<'_, DaemonEndpointState>,
    method: String,
    path: String,
    body: Option<Value>,
    operation_id: Option<String>,
) -> Result<Value, String> {
    if !path.starts_with("/api/v1/") {
        return Err("invalid RPC path".into());
    }
    #[cfg(desktop)]
    if method == "PUT"
        && path == "/api/v1/settings"
        && let Some(behavior) = body
            .as_ref()
            .and_then(|v| v.get("appearance"))
            .and_then(|a| a.get("closeWindowBehavior"))
            .and_then(Value::as_str)
    {
        use tauri::Manager;
        app.state::<WindowBehaviorState>().set(behavior.to_string());
    }
    #[cfg(not(desktop))]
    let _ = &app;

    let url = format!("{}{}", endpoint.current(), path);
    let client = build_local_client()?;
    let mut req = match method.as_str() {
        "GET" => client.get(&url),
        "POST" => client.post(&url),
        "PUT" => client.put(&url),
        "DELETE" => client.delete(&url),
        _ => return Err("unsupported method".into()),
    };
    if let Some(op) = operation_id {
        req = req.header("X-Operation-Id", op);
    }
    if let Some(payload) = body {
        req = req.json(&payload);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("DAEMON_UNREACHABLE:{e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let code = status.as_u16();
        let detail = resp
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| format!("daemon returned status {status}"));
        return Err(format!("DAEMON_HTTP:{code}:{detail}"));
    }
    let parsed = resp
        .json::<Value>()
        .await
        .map_err(|e| format!("DAEMON_PARSE:{e}"))?;

    #[cfg(desktop)]
    if method == "GET"
        && path == "/api/v1/settings"
        && let Some(behavior) = parsed
            .get("appearance")
            .and_then(|a| a.get("closeWindowBehavior"))
            .and_then(Value::as_str)
    {
        use tauri::Manager;
        app.state::<WindowBehaviorState>().set(behavior.to_string());
    }

    Ok(parsed)
}

#[cfg(desktop)]
fn setup_desktop_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::Manager;
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let (open_lbl, sync_lbl, quit_lbl) = tray_labels(detect_initial_is_zh());
    let open_item = MenuItem::with_id(app, "open_console", open_lbl, true, None::<&str>)?;
    let sync_item = MenuItem::with_id(app, "sync_now", sync_lbl, true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit_app", quit_lbl, true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open_item, &sync_item, &quit_item])?;
    if let Ok(mut guard) = app.state::<TrayMenuState>().items.lock() {
        *guard = Some(TrayMenuItems {
            open_item: open_item.clone(),
            sync_item: sync_item.clone(),
            quit_item: quit_item.clone(),
        });
    }

    let mut tray = TrayIconBuilder::new().menu(&menu);
    if let Some(icon) = app.default_window_icon().cloned() {
        tray = tray.icon(icon);
    }
    let _tray = tray
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_tray_icon_event(|tray_handle, event| {
            if !cfg!(target_os = "macos")
                && let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
            {
                show_or_reopen_main_window(tray_handle.app_handle());
            }
        })
        .on_menu_event(|app_handle, event| match event.id.as_ref() {
            "open_console" => {
                show_or_reopen_main_window(app_handle);
            }
            "sync_now" => {
                let base_url = app_handle.state::<DaemonEndpointState>().current();
                tauri::async_runtime::spawn(async move {
                    if let Ok(client) = build_local_client() {
                        let url = format!("{base_url}/api/v1/sync/now");
                        let _ = client.post(url).json(&serde_json::json!({})).send().await;
                    }
                });
            }
            "quit_app" => {
                app_handle.state::<ManagedSidecar>().stop();
                app_handle.exit(0);
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(DaemonEndpointState::default())
        .invoke_handler(tauri::generate_handler![
            loom_rpc,
            set_daemon_base_url,
            sync_tray_locale
        ]);

    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(ManagedSidecar::default())
        .manage(WindowBehaviorState::default())
        .manage(TrayMenuState::default())
        .on_window_event(|window, event| {
            use tauri::Manager;
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let behavior = window.app_handle().state::<WindowBehaviorState>().current();
                if behavior == "minimize_to_tray" {
                    api.prevent_close();
                    let _ = window.minimize();
                }
            }
        });

    let app = builder
        .setup(|app| {
            #[cfg(desktop)]
            {
                ensure_bundled_daemon_started(app.handle());
                setup_desktop_tray(app.handle())?;
            }
            let _ = app;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("failed to build AgentLoom Tauri shell");

    app.run(|app_handle, event| {
        #[cfg(desktop)]
        {
            use tauri::Manager;
            match event {
                tauri::RunEvent::ExitRequested { api, code, .. } if code.is_none() => {
                    api.prevent_exit();
                }
                #[cfg(target_os = "macos")]
                tauri::RunEvent::Reopen {
                    has_visible_windows: false,
                    ..
                } => {
                    show_or_reopen_main_window(app_handle);
                }
                tauri::RunEvent::Exit => {
                    app_handle.state::<ManagedSidecar>().stop();
                }
                _ => {}
            }
        }
        #[cfg(not(desktop))]
        {
            let _ = (app_handle, event);
        }
    });
}
