use std::fs;
use std::path::Path;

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
