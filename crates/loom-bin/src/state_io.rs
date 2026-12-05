use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceProfile {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
}

pub fn current_platform_label() -> &'static str {
    match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        "android" => "android-termux",
        _ => "linux",
    }
}

fn expand_env_placeholders(input: &str) -> String {
    let mut out = input.to_string();
    for var in ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "HOMEPATH", "HOME"] {
        if let Ok(val) = std::env::var(var)
            && !val.is_empty()
        {
            let pct_upper = format!("%{var}%");
            let pct_lower = format!("%{}%", var.to_ascii_lowercase());
            out = out.replace(&pct_upper, &val).replace(&pct_lower, &val);
            if var == "HOME" {
                out = out.replace("${HOME}", &val).replace("$HOME", &val);
            }
        }
    }
    out
}

pub fn normalize_user_path(raw: &str) -> PathBuf {
    let mut s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s = s[1..s.len() - 1].trim();
    }
    let stripped = if let Some(tail) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{tail}")
    } else if let Some(tail) = s.strip_prefix(r"\\?\") {
        tail.to_string()
    } else {
        s.to_string()
    };
    let expanded = expand_env_placeholders(&stripped);
    if expanded == "~"
        && let Some(home) = dirs::home_dir()
    {
        return home;
    }
    if let Some(tail) = expanded
        .strip_prefix("~/")
        .or_else(|| expanded.strip_prefix(r"~\"))
        && let Some(home) = dirs::home_dir()
    {
        let mut pb = home;
        for part in tail.split(['/', '\\']).filter(|p| !p.is_empty()) {
            pb.push(part);
        }
        return pb;
    }
    PathBuf::from(expanded)
}

pub fn load_or_create_device_profile(
    data_dir: &Path,
    requested_name: &str,
) -> anyhow::Result<DeviceProfile> {
    let path = data_dir.join("device.json");
    if path.exists() {
        let mut profile: DeviceProfile = serde_json::from_slice(&fs::read(&path)?)?;
        if !requested_name.is_empty() && requested_name != "local-device" {
            profile.device_name = requested_name.to_string();
            write_json_atomic(&path, &profile)?;
        }
        return Ok(profile);
    }
    fs::create_dir_all(data_dir)?;
    let profile = DeviceProfile {
        device_id: format!("dev-{}", &Uuid::new_v4().to_string()[..12]),
        device_name: requested_name.to_string(),
        platform: current_platform_label().to_string(),
    };
    write_json_atomic(&path, &profile)?;
    Ok(profile)
}

pub fn write_json_atomic<T: Serialize + ?Sized>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", Uuid::new_v4()));
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_quoted_verbatim_and_tilde_user_paths() {
        assert_eq!(
            normalize_user_path(r#"  "C:\Users\alice\demo"  "#),
            PathBuf::from(r"C:\Users\alice\demo")
        );
        assert_eq!(
            normalize_user_path("'/tmp/agent-demo'"),
            PathBuf::from("/tmp/agent-demo")
        );
        assert_eq!(
            normalize_user_path(r"\\?\C:\Users\alice\demo"),
            PathBuf::from(r"C:\Users\alice\demo")
        );
        if let Some(home) = dirs::home_dir() {
            assert_eq!(normalize_user_path("~"), home);
            assert_eq!(
                normalize_user_path("~/.demo-agent/sessions"),
                home.join(".demo-agent").join("sessions")
            );
        }
    }
}
