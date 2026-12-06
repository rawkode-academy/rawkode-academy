use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The name of a group or repository in paths: 1 to 64 lowercase letters, digits and `-`, not
/// starting or ending with `-`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Slug(String);

/// Why a string is not a [`Slug`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid slug {0:?}: use 1 to 64 lowercase letters, digits and -, not at either end")]
pub struct SlugError(String);

/// The longest slug, in bytes.
const SLUG_MAX: usize = 64;

impl Slug {
    /// The slug as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Slug {
    type Err = SlugError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let allowed = s
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        let valid = !s.is_empty()
            && s.len() <= SLUG_MAX
            && allowed
            && !s.starts_with('-')
            && !s.ends_with('-');
        if valid {
            Ok(Self(s.to_owned()))
        } else {
            Err(SlugError(s.to_owned()))
        }
    }
}

impl fmt::Display for Slug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Slug {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Slug {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// A node's path in the forge's tree: its ancestors' slugs and its own, joined by `/`. The
/// root group's path has no segments.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodePath(Vec<Slug>);

/// Why a string is not a [`NodePath`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NodePathError {
    /// The path has no segments where one was needed, or an empty segment.
    #[error("empty path or path segment in {0:?}")]
    Empty(String),
    /// The path is longer than [`PATH_MAX`] bytes.
    #[error("path {0:?} is longer than 1024 bytes")]
    TooLong(String),
    /// A segment is not a slug.
    #[error(transparent)]
    Slug(#[from] SlugError),
}

/// The longest path, in bytes.
pub const PATH_MAX: usize = 1024;

/// The segment that separates a repository's path from its resources: `<path>/-/<resource>`.
/// No slug is `-`, so the separator never appears inside a path.
pub const RESOURCE_SEPARATOR: &str = "-";

impl NodePath {
    /// The root group's path.
    pub fn root() -> Self {
        Self(Vec::new())
    }

    /// Whether this is the root's path.
    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    /// The slugs, outermost first.
    pub fn segments(&self) -> &[Slug] {
        &self.0
    }

    /// The last slug: the node's own name, or `None` for the root.
    pub fn slug(&self) -> Option<&Slug> {
        self.0.last()
    }

    /// The parent's path, or `None` for the root.
    pub fn parent(&self) -> Option<Self> {
        let (_, rest) = self.0.split_last()?;
        Some(Self(rest.to_vec()))
    }

    /// The path of the child `slug`, or an error if it would be longer than [`PATH_MAX`].
    pub fn child(&self, slug: &Slug) -> Result<Self, NodePathError> {
        let mut segments = self.0.clone();
        segments.push(slug.clone());
        let child = Self(segments);
        if child.len() > PATH_MAX {
            return Err(NodePathError::TooLong(child.to_string()));
        }
        Ok(child)
    }

    /// The path's length in bytes, as text.
    pub fn len(&self) -> usize {
        self.0.iter().map(|slug| slug.as_str().len()).sum::<usize>()
            + self.0.len().saturating_sub(1)
    }

    /// Whether the path has no segments; the same as [`NodePath::is_root`].
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The paths of this node's ancestors, nearest first, ending with the top-level one. The
    /// root is not included.
    pub fn ancestors(&self) -> impl Iterator<Item = NodePath> + '_ {
        (1..self.0.len())
            .rev()
            .map(|len| Self(self.0[..len].to_vec()))
    }

    /// Splits `text` at its first `/-/` (or a trailing `/-`) into a node path and the resource
    /// after the separator; `None` when there is no separator. Matching is by whole segment, so
    /// `a-/b` or `-a` never split.
    pub fn split_resource(text: &str) -> Result<(Self, Option<String>), NodePathError> {
        let segments: Vec<&str> = text.split('/').collect();
        match segments.iter().position(|s| *s == RESOURCE_SEPARATOR) {
            Some(at) => {
                let path = segments[..at].join("/").parse()?;
                Ok((path, Some(segments[at + 1..].join("/"))))
            }
            None => Ok((text.parse()?, None)),
        }
    }
}

impl FromStr for NodePath {
    type Err = NodePathError;

    /// Parses a non-empty path; the root has no text form.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() > PATH_MAX {
            return Err(NodePathError::TooLong(s.to_owned()));
        }
        if s.is_empty() || s.split('/').any(str::is_empty) {
            return Err(NodePathError::Empty(s.to_owned()));
        }
        let segments = s
            .split('/')
            .map(str::parse)
            .collect::<Result<Vec<Slug>, _>>()?;
        Ok(Self(segments))
    }
}

impl fmt::Display for NodePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, slug) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("/")?;
            }
            f.write_str(slug.as_str())?;
        }
        Ok(())
    }
}

impl Serialize for NodePath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for NodePath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        if text.is_empty() {
            return Ok(Self::root());
        }
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_and_refuses() {
        for good in ["a", "acme", "my-repo-2"] {
            assert!(good.parse::<Slug>().is_ok(), "{good}");
        }
        let long = "a".repeat(SLUG_MAX + 1);
        for bad in ["", "-a", "a-", "A", "a_b", "a/b", long.as_str()] {
            assert!(bad.parse::<Slug>().is_err(), "{bad}");
        }
    }

    #[test]
    fn paths_parse_and_print() {
        let path: NodePath = "acme/platform/api".parse().expect("valid");
        assert_eq!(path.segments().len(), 3);
        assert_eq!(path.to_string(), "acme/platform/api");
        assert_eq!(path.len(), "acme/platform/api".len());
        assert_eq!(path.slug().map(Slug::as_str), Some("api"));
        assert_eq!(
            path.parent().map(|p| p.to_string()),
            Some("acme/platform".to_owned())
        );
        let ancestors: Vec<String> = path.ancestors().map(|p| p.to_string()).collect();
        assert_eq!(ancestors, ["acme/platform", "acme"]);
        assert!(NodePath::root().is_root());
        assert_eq!(NodePath::root().parent(), None);
        let top: NodePath = "notes".parse().expect("valid");
        assert_eq!(top.parent(), Some(NodePath::root()));
    }

    #[test]
    fn paths_refuse_empty_long_and_invalid_segments() {
        for empty in ["", "/", "a//b", "a/", "/a"] {
            assert!(
                matches!(empty.parse::<NodePath>(), Err(NodePathError::Empty(_))),
                "{empty:?}"
            );
        }
        let long = vec!["a".repeat(64); 16].join("/");
        assert!(long.len() > PATH_MAX);
        assert!(matches!(
            long.parse::<NodePath>(),
            Err(NodePathError::TooLong(_))
        ));
        for bad in ["-", "a/-", "a/-/b", "A/b", "a/b c"] {
            assert!(
                matches!(bad.parse::<NodePath>(), Err(NodePathError::Slug(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_child_path_is_at_most_1024_bytes() {
        let segment: Slug = "a".repeat(63).parse().expect("slug");
        let mut path = NodePath::root();
        // 16 segments of 63 bytes and 15 separators: 1023 bytes.
        for _ in 0..16 {
            path = path.child(&segment).expect("short enough");
        }
        assert_eq!(path.len(), 1023);
        let one: Slug = "b".parse().expect("slug");
        assert!(matches!(path.child(&one), Err(NodePathError::TooLong(_))));
    }

    #[test]
    fn the_resource_separator_splits_at_whole_segments() {
        let (path, resource) =
            NodePath::split_resource("acme/api/-/extensions/x/tools").expect("valid");
        assert_eq!(path.to_string(), "acme/api");
        assert_eq!(resource.as_deref(), Some("extensions/x/tools"));
        let (path, resource) = NodePath::split_resource("acme/api").expect("valid");
        assert_eq!(path.to_string(), "acme/api");
        assert_eq!(resource, None);
        let (_, resource) = NodePath::split_resource("acme/api/-").expect("valid");
        assert_eq!(resource.as_deref(), Some(""));
        // `a-` and `-a` are not separators (and not slugs).
        assert!(NodePath::split_resource("a-/b").is_err());
        assert!(NodePath::split_resource("-/b").is_err());
    }
}
