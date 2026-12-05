//! A pack as a policy names it: `TOOL@VERSION`.

use std::fmt;

use crate::ToolchainError;

/// A tool and its exact version, as `TOOL@VERSION`: a tool of lowercase letters, digits and `-`,
/// and a version of letters, digits, `.`, `+` and `-`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainRef {
    /// The tool.
    pub tool: String,
    /// The exact version.
    pub version: String,
}

impl ToolchainRef {
    /// Reads `TOOL@VERSION`, or refuses the text with [`ToolchainError::Unknown`].
    pub fn parse(text: &str) -> Result<ToolchainRef, ToolchainError> {
        let refused = || ToolchainError::Unknown {
            reference: text.to_string(),
            arch: String::new(),
        };
        let (tool, version) = text.split_once('@').ok_or_else(refused)?;
        let tool_ok = !tool.is_empty()
            && tool
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        let version_ok = !version.is_empty()
            && version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b));
        if !tool_ok || !version_ok {
            return Err(refused());
        }
        Ok(ToolchainRef {
            tool: tool.to_string(),
            version: version.to_string(),
        })
    }

    /// The folder of the guest the pack is mounted at: `/toolchains/<tool>`.
    pub fn guest_path(&self) -> String {
        format!("/toolchains/{}", self.tool)
    }
}

impl fmt::Display for ToolchainRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.tool, self.version)
    }
}

/// The pattern of a reference, for a schema: what [`ToolchainRef::parse`] accepts.
pub const REFERENCE_PATTERN: &str = "^[a-z0-9-]+@[A-Za-z0-9.+-]+$";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_is_a_tool_and_an_exact_version() {
        let r = ToolchainRef::parse("node@26.14.0").unwrap();
        assert_eq!((r.tool.as_str(), r.version.as_str()), ("node", "26.14.0"));
        assert_eq!(r.guest_path(), "/toolchains/node");
        assert_eq!(r.to_string(), "node@26.14.0");
        for bad in [
            "node", "@1", "node@", "Node@1", "node@1 2", "no/de@1", "node@1@2", "../x@1",
        ] {
            assert!(ToolchainRef::parse(bad).is_err(), "{bad}");
        }
    }
}
