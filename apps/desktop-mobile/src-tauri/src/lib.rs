use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;
use tauri::Manager;
use tauri_plugin_shell::ShellExt;
use tauri_plugin_shell::process::CommandChild;

const DEFAULT_DAEMON_BASE: &str = "http://127.0.0.1:18790";

#[derive(Default)]
struct ManagedSidecar {
    child: Mutex<Option<CommandChild>>,
}

impl ManagedSidecar {
    fn set(&self, child: CommandChild) {
        if let Ok(mut guard) = self.child.lock() {
            *guard = Some(child);
        }
    }

    fn stop(&self) {
        if let Ok(mut guard) = self.child.lock()
            && let Some(child) = guard.take()
        {
            let _ = child.kill();
        }
    }
}

fn daemon_base_url() -> String {
    std::env::var("AGENTLOOM_DAEMON_URL")
        .ok()
        .filter(|v| v.starts_with("http://127.0.0.1:") || v.starts_with("http://localhost:"))
        .unwrap_or_else(|| DEFAULT_DAEMON_BASE.to_string())
}

fn build_local_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())
}

async fn is_daemon_ready(client: &reqwest::Client) -> bool {
    let url = format!("{}/api/v1/health", daemon_base_url());
    client
        .get(&url)
        .timeout(Duration::from_millis(450))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
}

#[cfg(desktop)]
fn ensure_bundled_daemon_started(app: &tauri::AppHandle) {
    let already_up = tauri::async_runtime::block_on(async {
        match build_local_client() {
            Ok(client) => is_daemon_ready(&client).await,
            Err(_) => false,
        }
    });
    if already_up {
        return;
    }
    let host_name = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("agentloom-{}", std::env::consts::OS));

    if let Ok(cmd) = app.shell().sidecar("loom")
        && let Ok((_rx, child)) = cmd
            .args([
                "daemon",
                "--bind",
                "0.0.0.0:18790",
                "--enable-webui",
                "--enable-mdns",
                "--device-name",
                &host_name,
                "--sync-interval-secs",
                "5",
            ])
            .spawn()
    {
        app.state::<ManagedSidecar>().set(child);
        tauri::async_runtime::block_on(async {
            if let Ok(client) = build_local_client() {
                for _ in 0..20 {
                    if is_daemon_ready(&client).await {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(120)).await;
                }
            }
        });
    }
}

#[tauri::command]
async fn loom_rpc(
    method: String,
    path: String,
    body: Option<Value>,
    operation_id: Option<String>,
) -> Result<Value, String> {
    if !path.starts_with("/api/v1/") {
        return Err("invalid RPC path".into());
    }
    let url = format!("{}{}", daemon_base_url(), path);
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
    resp.json::<Value>()
        .await
        .map_err(|e| format!("DAEMON_PARSE:{e}"))
}

#[cfg(desktop)]
fn setup_desktop_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::WebviewUrl;
    use tauri::WebviewWindowBuilder;
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;

    let open_item = MenuItem::with_id(app, "open_console", "打开 AgentLoom", true, None::<&str>)?;
    let sync_item = MenuItem::with_id(app, "sync_now", "立即同步", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit_app", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open_item, &sync_item, &quit_item])?;

    let mut tray = TrayIconBuilder::new().menu(&menu);
    if let Some(icon) = app.default_window_icon().cloned() {
        tray = tray.icon(icon);
    }
    let _tray = tray
        .on_menu_event(|app_handle, event| match event.id.as_ref() {
            "open_console" => {
                if let Some(win) = app_handle.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.set_focus();
                } else {
                    let _ = WebviewWindowBuilder::new(
                        app_handle,
                        "main",
                        WebviewUrl::App("index.html".into()),
                    )
                    .title("AgentLoom")
                    .inner_size(1220.0, 800.0)
                    .build();
                }
            }
            "sync_now" => {
                tauri::async_runtime::spawn(async {
                    if let Ok(client) = build_local_client() {
                        let url = format!("{}/api/v1/sync/now", daemon_base_url());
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
        .plugin(tauri_plugin_shell::init())
        .manage(ManagedSidecar::default())
        .invoke_handler(tauri::generate_handler![loom_rpc])
        .setup(|app| {
            #[cfg(desktop)]
            {
                ensure_bundled_daemon_started(app.handle());
                setup_desktop_tray(app.handle())?;
            }
            Ok(())
        });

    let app = builder
        .build(tauri::generate_context!())
        .expect("failed to build AgentLoom Tauri shell");

    app.run(|app_handle, event| {
        #[cfg(desktop)]
        match event {
            tauri::RunEvent::ExitRequested { api, code, .. } if code.is_none() => {
                api.prevent_exit();
            }
            tauri::RunEvent::Exit => {
                app_handle.state::<ManagedSidecar>().stop();
            }
            _ => {}
        }
    });
}
