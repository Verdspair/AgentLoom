use serde_json::Value;
use tauri::Manager;

const DEFAULT_DAEMON_BASE: &str = "http://127.0.0.1:18790";

fn daemon_base_url() -> String {
    std::env::var("AGENTLOOM_DAEMON_URL")
        .ok()
        .filter(|v| v.starts_with("http://127.0.0.1:") || v.starts_with("http://localhost:"))
        .unwrap_or_else(|| DEFAULT_DAEMON_BASE.to_string())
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
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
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
    let resp = req.send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("daemon returned status {}", resp.status()));
    }
    resp.json::<Value>().await.map_err(|e| e.to_string())
}

#[cfg(desktop)]
fn setup_desktop_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;
    use tauri::WebviewUrl;
    use tauri::WebviewWindowBuilder;

    let open_item = MenuItem::with_id(app, "open_console", "Open AgentLoom Console", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit_app", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open_item, &quit_item])?;

    let _tray = TrayIconBuilder::new()
        .menu(&menu)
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
                    .title("AgentLoom Console")
                    .inner_size(1280.0, 820.0)
                    .build();
                }
            }
            "quit_app" => {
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
        .invoke_handler(tauri::generate_handler![loom_rpc])
        .setup(|app| {
            #[cfg(desktop)]
            setup_desktop_tray(app.handle())?;
            Ok(())
        });

    let app = builder
        .build(tauri::generate_context!())
        .expect("failed to build AgentLoom Tauri shell");

    app.run(|_app_handle, event| {
        #[cfg(desktop)]
        if let tauri::RunEvent::ExitRequested { api, code, .. } = event
            && code.is_none()
        {
            api.prevent_exit();
        }
    });
}
