use crate::{AdapterError, path_ref::valid_segment};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(try_from = "Vec<String>")]
pub struct GlobPattern(Vec<String>);

impl TryFrom<Vec<String>> for GlobPattern {
    type Error = AdapterError;

    fn try_from(segments: Vec<String>) -> Result<Self, Self::Error> {
        Self::new(segments)
    }
}

impl GlobPattern {
    pub fn new(segments: Vec<String>) -> Result<Self, AdapterError> {
        if segments.is_empty()
            || segments.len() > 64
            || !segments.iter().all(|value| valid_segment(value))
            || segments
                .iter()
                .filter(|segment| segment.as_str() == "**")
                .count()
                > 1
        {
            return Err(AdapterError::schema("Invalid logical glob"));
        }
        Ok(Self(segments))
    }

    pub fn segments(&self) -> &[String] {
        &self.0
    }

    pub(crate) fn may_match_prefix<T: AsRef<str>>(&self, path: &[T]) -> bool {
        if path.len() > 64 || !path.iter().all(|value| valid_segment(value.as_ref())) {
            return false;
        }
        let cross = self.0.iter().position(|segment| segment == "**");
        if cross.is_none() && path.len() > self.0.len() {
            return false;
        }
        self.0
            .iter()
            .take(cross.unwrap_or(self.0.len()))
            .zip(path)
            .all(|(pattern, value)| matches_segment(pattern, value.as_ref()))
    }

    pub fn matches<T: AsRef<str>>(&self, path: &[T]) -> bool {
        if path.len() > 64 || !path.iter().all(|value| valid_segment(value.as_ref())) {
            return false;
        }
        let matches = |pattern: &[String], path: &[T]| {
            pattern
                .iter()
                .zip(path)
                .all(|(pattern, value)| matches_segment(pattern, value.as_ref()))
        };
        if let Some(index) = self.0.iter().position(|segment| segment == "**") {
            let suffix = &self.0[index + 1..];
            path.len() + 1 >= self.0.len()
                && matches(&self.0[..index], &path[..index])
                && matches(suffix, &path[path.len() - suffix.len()..])
        } else {
            self.0.len() == path.len() && matches(&self.0, path)
        }
    }
}

fn matches_segment(pattern: &str, value: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let value: Vec<char> = value.chars().collect();
    let (mut p, mut v, mut retry) = (0, 0, None);
    while v < value.len() {
        match pattern.get(p) {
            Some('*') => {
                retry = Some((p, v));
                p += 1;
            }
            Some(character) if *character == '?' || *character == value[v] => {
                p += 1;
                v += 1;
            }
            _ => match retry {
                Some((star, consumed)) => {
                    v = consumed + 1;
                    retry = Some((star, v));
                    p = star + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|character| *character == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_unicode_segments_without_shell_rules() {
        let glob = GlobPattern::new(vec!["assets".into(), "**".into(), "?.md".into()]).unwrap();
        assert!(glob.matches(&["assets", "🥏.md"]));
        assert!(glob.matches(&["assets", "deep", "é.md"]));
        assert!(!glob.matches(&["assets", "e\u{301}.md"]));
        assert!(!glob.matches(&["assets", "../file.md"]));
        assert!(!glob.matches(&["other", "x.md"]));
        let literal = GlobPattern::new(vec!["[a]{b}*.md".into()]).unwrap();
        assert!(literal.matches(&["[a]{b}xyz.md"]));
        assert!(!literal.matches(&["abxyz.md"]));
        assert!(GlobPattern::new(vec!["**".into(), "**".into()]).is_err());
    }
}
