use crate::AdapterError;
use serde::{Deserialize, Deserializer, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

pub fn is_slug(value: &str) -> bool {
    let mut bytes = value.bytes();
    value.len() <= 64
        && bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

pub(crate) fn valid_segment(value: &str) -> bool {
    !value.is_empty()
        && !matches!(value, "." | "..")
        && value.chars().count() <= 255
        && !value
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\' | ':'))
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase", try_from = "PathRefParts")]
pub struct PathRef {
    root_id: String,
    segments: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PathRefParts {
    root_id: String,
    segments: Vec<String>,
}

impl TryFrom<PathRefParts> for PathRef {
    type Error = AdapterError;

    fn try_from(parts: PathRefParts) -> Result<Self, Self::Error> {
        Self::new(parts.root_id, parts.segments)
    }
}

impl PathRef {
    pub fn new(root_id: impl Into<String>, segments: Vec<String>) -> Result<Self, AdapterError> {
        let root_id = root_id.into();
        if !is_slug(&root_id)
            || segments.len() > 64
            || !segments.iter().all(|value| valid_segment(value))
        {
            return Err(AdapterError::path("Invalid logical path"));
        }
        Ok(Self { root_id, segments })
    }

    pub fn root_id(&self) -> &str {
        &self.root_id
    }
    pub fn segments(&self) -> &[String] {
        &self.segments
    }
}

impl AsRef<PathRef> for PathRef {
    fn as_ref(&self) -> &PathRef {
        self
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct FilePathRef(PathRef);

impl FilePathRef {
    pub fn new(root_id: impl Into<String>, segments: Vec<String>) -> Result<Self, AdapterError> {
        PathRef::new(root_id, segments)?.try_into()
    }

    pub fn root_id(&self) -> &str {
        self.0.root_id()
    }
    pub fn segments(&self) -> &[String] {
        self.0.segments()
    }
}

impl TryFrom<PathRef> for FilePathRef {
    type Error = AdapterError;

    fn try_from(value: PathRef) -> Result<Self, Self::Error> {
        if value.segments().is_empty() {
            return Err(AdapterError::path("A file path requires a segment"));
        }
        Ok(Self(value))
    }
}

impl AsRef<PathRef> for FilePathRef {
    fn as_ref(&self) -> &PathRef {
        &self.0
    }
}

impl<'de> Deserialize<'de> for FilePathRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::try_from(PathRef::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

pub(crate) fn reparse_or_symlink(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0 || metadata.is_symlink()
    }
    #[cfg(not(windows))]
    {
        metadata.is_symlink()
    }
}

pub(crate) fn local_component_allowed(segment: &str) -> bool {
    if !valid_segment(segment) || segment.ends_with('.') || segment.ends_with(char::is_whitespace) {
        return false;
    }
    #[cfg(windows)]
    if segment.contains(['<', '>', '"', '|', '?', '*']) || segment.encode_utf16().count() > 255 {
        return false;
    }
    let stem = segment
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) {
        return false;
    }
    !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(crate) fn canonical_root(root: &Path) -> Result<PathBuf, AdapterError> {
    let metadata =
        fs::symlink_metadata(root).map_err(|_| AdapterError::path("Root is not accessible"))?;
    if !metadata.is_dir() || reparse_or_symlink(&metadata) {
        return Err(AdapterError::path("Root is not an ordinary directory"));
    }
    let canonical =
        fs::canonicalize(root).map_err(|_| AdapterError::path("Root is not accessible"))?;
    let observed = fs::symlink_metadata(&canonical)
        .map_err(|_| AdapterError::path("Root is not accessible"))?;
    if !observed.is_dir()
        || reparse_or_symlink(&observed)
        || crate::scan::file_identity(&metadata) != crate::scan::file_identity(&observed)
    {
        return Err(AdapterError::path("The root changed during resolution"));
    }
    Ok(canonical)
}

pub(crate) fn portable_name(value: &str) -> String {
    value
        .nfd()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .nfd()
        .collect()
}

fn exact_component(parent: &Path, name: &str) -> Result<(), AdapterError> {
    let normalized = portable_name(name);
    let entries = fs::read_dir(parent)
        .map_err(|_| AdapterError::path("A path component is not accessible"))?;
    let mut exact = false;
    let started = std::time::Instant::now();
    for (index, entry) in entries.enumerate() {
        if index >= 100_000 || started.elapsed() > std::time::Duration::from_secs(1) {
            return Err(AdapterError::limit(
                "Path collision check exceeded its limit",
            ));
        }
        let entry = entry.map_err(|_| AdapterError::path("A path component is not accessible"))?;
        let entry = entry.file_name();
        if let Some(entry) = entry.to_str() {
            if entry == name {
                exact = true;
            } else if portable_name(entry) == normalized {
                return Err(AdapterError::path("A path component is ambiguous"));
            }
        }
    }
    if !exact {
        return Err(AdapterError::path("A path component is not accessible"));
    }
    Ok(())
}

pub fn resolve_path_ref(
    root_physical: impl AsRef<Path>,
    path_ref: impl AsRef<PathRef>,
) -> Result<PathBuf, AdapterError> {
    let path_ref = path_ref.as_ref();
    let root = canonical_root(root_physical.as_ref())?;
    let mut current = root.clone();
    for (index, segment) in path_ref.segments().iter().enumerate() {
        if !local_component_allowed(segment) {
            return Err(AdapterError::path("A path component is not portable"));
        }
        exact_component(&current, segment)?;
        current.push(segment);
        let metadata = fs::symlink_metadata(&current)
            .map_err(|_| AdapterError::path("A path component is not accessible"))?;
        let parent_component = index + 1 < path_ref.segments().len();
        if reparse_or_symlink(&metadata)
            || (parent_component && !metadata.is_dir())
            || (!metadata.is_dir() && !crate::scan::ordinary_file(&metadata))
        {
            return Err(AdapterError::path(
                "The path contains a link or a non-ordinary component",
            ));
        }
    }
    let final_path = fs::canonicalize(&current)
        .map_err(|_| AdapterError::path("A path component is not accessible"))?;
    if final_path != current || !final_path.starts_with(&root) {
        return Err(AdapterError::path(
            "The logical path does not resolve inside its root",
        ));
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_and_unportable_paths() {
        let root = tempfile::tempdir().unwrap();
        for name in ["", ".", "..", "a/b", "a\\b", "a:b", "a\0b", "a\u{009f}"] {
            assert!(PathRef::new("root", vec![name.to_owned()]).is_err());
        }
        for name in ["CoN.md", "LPT³.txt", "leading ", "ending."] {
            let reference = PathRef::new("root", vec![name.to_owned()]).unwrap();
            assert!(resolve_path_ref(root.path(), &reference).is_err());
        }
        assert!(PathRef::new("Root", vec![]).is_err());
        assert!(PathRef::new("root", vec!["x".into(); 65]).is_err());
        assert!(PathRef::new("root", vec!["é".repeat(255)]).is_ok());
        assert!(PathRef::new("root", vec!["é".repeat(256)]).is_err());
        assert!(FilePathRef::new("root", vec![]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_and_physical_escape() {
        let root = tempfile::tempdir().unwrap();
        let exterior = tempfile::tempdir().unwrap();
        fs::write(exterior.path().join("record"), b"synthetic").unwrap();
        std::os::unix::fs::symlink(exterior.path(), root.path().join("out")).unwrap();
        let attempted = PathRef::new("root", vec!["out".into(), "record".into()]).unwrap();
        assert!(resolve_path_ref(root.path(), &attempted).is_err());
        fs::write(root.path().join("doc"), b"synthetic").unwrap();
        let allowed = FilePathRef::new("root", vec!["doc".into()]).unwrap();
        assert_eq!(
            resolve_path_ref(root.path(), &allowed).unwrap(),
            root.path().canonicalize().unwrap().join("doc")
        );
    }

    #[test]
    fn rejects_inexact_local_names_and_portable_collisions() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("Fixture"), b"synthetic").unwrap();
        let alias = PathRef::new("root", vec!["fixture".into()]).unwrap();
        assert!(resolve_path_ref(root.path(), &alias).is_err());
        fs::write(root.path().join("fixture"), b"other synthetic").unwrap();
        if fs::read_dir(root.path()).unwrap().count() > 1 {
            assert!(resolve_path_ref(root.path(), &alias).is_err());
            let exact = PathRef::new("root", vec!["Fixture".into()]).unwrap();
            assert!(resolve_path_ref(root.path(), &exact).is_err());
        }
    }
}
