use crate::{AdapterError, path_ref::reparse_or_symlink};
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};
use std::fmt;
use std::fs::{self, File, Metadata};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct ScanLimits {
    pub max_depth: usize,
    pub max_files: usize,
    pub max_total_bytes: u64,
    pub max_file_bytes: u64,
    pub max_record_bytes: usize,
    pub max_records: usize,
    pub max_duration: Duration,
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_depth: 16,
            max_files: 10_000,
            max_total_bytes: 64 * 1024 * 1024,
            max_file_bytes: 16 * 1024 * 1024,
            max_record_bytes: 65_536,
            max_records: 10_000,
            max_duration: Duration::from_secs(2),
        }
    }
}

pub(crate) struct ScanBudget {
    limits: ScanLimits,
    started: Instant,
    entries: usize,
    bytes: u64,
}

impl ScanBudget {
    pub(crate) fn new(limits: &ScanLimits) -> Self {
        Self {
            limits: limits.clone(),
            started: Instant::now(),
            entries: 0,
            bytes: 0,
        }
    }

    pub(crate) fn check(&self) -> Result<(), AdapterError> {
        if self.remaining_duration().is_zero() {
            return Err(AdapterError::limit("The scan reached its time limit"));
        }
        Ok(())
    }

    pub(crate) fn visit(&mut self) -> Result<(), AdapterError> {
        self.check()?;
        if self.entries >= self.limits.max_files {
            return Err(AdapterError::limit("The scan reached its entry limit"));
        }
        self.entries += 1;
        Ok(())
    }

    pub(crate) fn charge_bytes(&mut self, bytes: u64) -> Result<(), AdapterError> {
        if bytes > self.limits.max_file_bytes {
            return Err(AdapterError::limit(
                "The scan reached its per-file byte limit",
            ));
        }
        self.charge_total_bytes(bytes)
    }

    pub(crate) fn charge_total_bytes(&mut self, bytes: u64) -> Result<(), AdapterError> {
        self.check()?;
        if bytes > self.remaining_bytes() {
            return Err(AdapterError::limit("The scan reached its total byte limit"));
        }
        self.bytes += bytes;
        Ok(())
    }

    pub(crate) fn remaining_bytes(&self) -> u64 {
        self.limits.max_total_bytes - self.bytes
    }

    pub(crate) fn remaining_duration(&self) -> Duration {
        self.limits
            .max_duration
            .saturating_sub(self.started.elapsed())
    }

    pub(crate) fn scoped_limits(&self) -> ScanLimits {
        ScanLimits {
            max_duration: self.remaining_duration(),
            max_total_bytes: self.remaining_bytes(),
            ..self.limits.clone()
        }
    }
}

pub(crate) fn is_sensitive_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "credential",
        "auth",
        "token",
        "cookie",
        "secret",
        "password",
        "private_key",
        "apikey",
        "api_key",
    ]
    .iter()
    .any(|marker| name.contains(marker))
        || name.starts_with(".env")
        || [".key", ".pem", ".p12", ".pfx", ".kdbx"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        || matches!(
            name.as_str(),
            ".netrc" | "id_rsa" | "id_ed25519" | ".npmrc" | ".pypirc" | ".git-credentials" | ".ssh"
        )
}

pub(crate) fn hard_denied_component(name: &str) -> bool {
    is_sensitive_name(name)
        || matches!(
            name.to_ascii_lowercase().as_str(),
            ".git"
                | ".hg"
                | ".svn"
                | ".venv"
                | "venv"
                | "node_modules"
                | "target"
                | "__pycache__"
                | ".cache"
                | ".agent-sync"
        )
        || is_sqlite_sidecar(name)
}

pub(crate) fn is_sqlite_sidecar(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["-wal", "-shm", "-journal"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
}

pub(crate) fn ordinary_file(metadata: &Metadata) -> bool {
    if !metadata.is_file() || reparse_or_symlink(metadata) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.nlink() == 1
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub(crate) fn file_identity(metadata: &Metadata) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", metadata.dev(), metadata.ino())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.creation_time().to_string()
    }
    #[cfg(not(any(unix, windows)))]
    {
        metadata
            .created()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|time| time.as_nanos().to_string())
            .unwrap_or_default()
    }
}

#[cfg(windows)]
fn windows_handle_identity(file: &File) -> Option<String> {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct FileInfo {
        attributes: u32,
        creation: FileTime,
        last_access: FileTime,
        last_write: FileTime,
        volume_serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "GetFileInformationByHandle"]
        fn file_information(handle: *mut c_void, information: *mut FileInfo) -> i32;
    }

    let mut info = FileInfo::default();
    let ok = unsafe { file_information(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        return None;
    }
    Some(format!(
        "{:x}:{:x}:{:x}",
        info.volume_serial, info.index_high, info.index_low
    ))
}

pub(crate) fn file_identity_of_file(file: &File, metadata: &Metadata) -> String {
    #[cfg(windows)]
    {
        windows_handle_identity(file).unwrap_or_else(|| file_identity(metadata))
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        file_identity(metadata)
    }
}

pub(crate) fn file_identity_of_path(path: &Path, metadata: &Metadata) -> String {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        if let Ok(handle) = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0x02000000 | 0x00200000)
            .open(path)
            && let Some(id) = windows_handle_identity(&handle)
        {
            return id;
        }
        file_identity(metadata)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        file_identity(metadata)
    }
}

#[cfg(unix)]
fn open_without_links(path: &Path) -> std::io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;

    let path = std::path::absolute(path)?;
    #[cfg(target_os = "macos")]
    let path = {
        let mut path = path;
        for (alias, destination) in [("/var", "private/var"), ("/tmp", "private/tmp")] {
            if let Ok(tail) = path.strip_prefix(alias)
                && fs::read_link(alias).ok().as_deref() == Some(Path::new(destination))
            {
                path = Path::new("/").join(destination).join(tail);
                break;
            }
        }
        path
    };
    let open = |parent, name: &std::ffi::CStr, flags| {
        let descriptor = unsafe { libc::openat(parent, name.as_ptr(), flags) };
        if descriptor < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(unsafe { File::from_raw_fd(descriptor) })
        }
    };
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
    let mut parent = open(libc::AT_FDCWD, c"/", flags | libc::O_DIRECTORY)?;
    let mut components = path.components().peekable();
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
    }
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(std::io::Error::from(std::io::ErrorKind::InvalidInput));
        };
        let name = CString::new(name.as_bytes())?;
        let flags = if components.peek().is_some() {
            flags | libc::O_DIRECTORY
        } else {
            flags
        };
        parent = open(parent.as_raw_fd(), &name, flags)?;
    }
    Ok(parent)
}

#[cfg(windows)]
fn open_without_links(path: &Path) -> std::io::Result<File> {
    use std::ffi::{OsString, c_void};
    use std::os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle};

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct FileInfo {
        attributes: u32,
        creation: FileTime,
        last_access: FileTime,
        last_write: FileTime,
        volume_serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "GetFinalPathNameByHandleW"]
        fn final_handle_path(
            handle: *mut c_void,
            buffer: *mut u16,
            capacity: u32,
            flags: u32,
        ) -> u32;
        #[link_name = "GetFileInformationByHandle"]
        fn file_information(handle: *mut c_void, information: *mut FileInfo) -> i32;
    }

    let denied = || std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let canonical = fs::canonicalize(path)?;
    let supplied = std::path::absolute(path)?;
    let strip_verbatim = |value: &str| -> String {
        if let Some(tail) = value.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{tail}")
        } else {
            value.strip_prefix(r"\\?\").unwrap_or(value).to_owned()
        }
    };
    if !strip_verbatim(canonical.to_str().ok_or_else(denied)?)
        .eq_ignore_ascii_case(&strip_verbatim(supplied.to_str().ok_or_else(denied)?))
    {
        return Err(denied());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(0x00200000)
        .open(path)?;
    let handle = file.as_raw_handle();
    let mut file_info = FileInfo::default();
    let info_ok = unsafe { file_information(handle, &mut file_info) };
    if info_ok == 0 || file_info.links != 1 || file_info.attributes & 0x400 != 0 {
        return Err(denied());
    }
    let mut actual = vec![0_u16; 32768];
    let count =
        unsafe { final_handle_path(handle, actual.as_mut_ptr(), actual.len() as u32, 0) } as usize;
    if count == 0
        || count >= actual.len()
        || Path::new(&OsString::from_wide(&actual[..count])) != canonical
    {
        return Err(denied());
    }
    Ok(file)
}

#[cfg(not(any(unix, windows)))]
fn open_without_links(path: &Path) -> std::io::Result<File> {
    let absolute = std::path::absolute(path)?;
    if fs::canonicalize(path)? != absolute {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    }
    File::open(path)
}

pub(crate) fn open_regular(path: &Path) -> Result<File, AdapterError> {
    if !fs::symlink_metadata(path)
        .ok()
        .as_ref()
        .is_some_and(ordinary_file)
    {
        return Err(AdapterError::path("Source is not an ordinary file"));
    }
    let file = open_without_links(path)
        .map_err(|_| AdapterError::path("Source is not safely readable"))?;
    if !file.metadata().ok().as_ref().is_some_and(ordinary_file) {
        return Err(AdapterError::path("Source is not an ordinary file"));
    }
    Ok(file)
}

pub(crate) fn read_bounded(path: &Path, byte_limit: u64) -> Result<Vec<u8>, AdapterError> {
    let file = open_regular(path)?;
    let metadata = file
        .metadata()
        .map_err(|_| AdapterError::unavailable("File metadata is unavailable"))?;
    if metadata.len() > byte_limit {
        return Err(AdapterError::limit("File exceeds its byte limit"));
    }
    let mut bytes = Vec::new();
    (&file)
        .take(byte_limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| AdapterError::unavailable("File read is unavailable"))?;
    let observed = file
        .metadata()
        .map_err(|_| AdapterError::unavailable("File metadata is unavailable"))?;
    if bytes.len() as u64 > byte_limit {
        return Err(AdapterError::limit("File exceeds its byte limit"));
    }
    if metadata.len() != observed.len()
        || metadata.modified().ok() != observed.modified().ok()
        || metadata.len() != bytes.len() as u64
    {
        return Err(AdapterError::unavailable(
            "File changed during the bounded read",
        ));
    }
    Ok(bytes)
}

pub(crate) fn strict_json(bytes: &[u8]) -> Result<Value, AdapterError> {
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    let result =
        UniqueJson::deserialize(&mut parser).and_then(|value| parser.end().map(|_| value.0));
    result.map_err(|_| AdapterError::bad_input("Invalid JSON or duplicate JSON member"))
}

struct UniqueJson(Value);

impl<'de> Deserialize<'de> for UniqueJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(UniqueVisitor).map(Self)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON data with unique object members")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("Invalid JSON number"))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }
    fn visit_string<E: de::Error>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut values: A) -> Result<Value, A::Error> {
        let mut result = Vec::new();
        while let Some(value) = values.next_element::<UniqueJson>()? {
            result.push(value.0);
        }
        Ok(Value::Array(result))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut values: A) -> Result<Value, A::Error> {
        let mut result = Map::new();
        while let Some(name) = values.next_key::<String>()? {
            if result.contains_key(&name) {
                return Err(de::Error::custom("Duplicate JSON member"));
            }
            result.insert(name, values.next_value::<UniqueJson>()?.0);
        }
        Ok(Value::Object(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_json_rejects_duplicates_at_every_depth_and_extra_values() {
        for value in [
            r#"{"a":1,"a":2}"#,
            r#"{"b":[{"nested":1,"nested":2}]}"#,
            r#"{} {}"#,
        ] {
            assert!(strict_json(value.as_bytes()).is_err());
        }
        assert_eq!(
            strict_json(br#"{"a":[null,true,{"name":"synthetic"}]}"#).unwrap()["a"][2]["name"],
            "synthetic"
        );
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_read_refuses_hardlinks_and_linked_ancestors() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let file = other.path().join("synthetic.log");
        fs::write(&file, b"mock log\n").unwrap();
        std::os::unix::fs::symlink(other.path(), root.path().join("linked")).unwrap();
        assert!(open_regular(&root.path().join("linked/synthetic.log")).is_err());
        fs::hard_link(&file, root.path().join("hard.log")).unwrap();
        assert!(open_regular(&root.path().join("hard.log")).is_err());
        assert!(open_regular(&file).is_err());
    }
}
