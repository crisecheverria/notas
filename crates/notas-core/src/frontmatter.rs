use std::collections::BTreeMap;

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The YAML block at the top of a note. Unknown keys are kept in `extra` and
/// written back untouched, so notes edited by other tools keep their metadata.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Frontmatter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<DateTime<Utc>>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_yaml::Value>,
}

/// Splits a file into its frontmatter and body. A missing or unparsable block
/// yields default frontmatter and the whole input as the body.
pub fn split(raw: &str) -> (Frontmatter, &str) {
    let raw_no_bom = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let Some(rest) = raw_no_bom
        .strip_prefix("---\n")
        .or_else(|| raw_no_bom.strip_prefix("---\r\n"))
    else {
        return (Frontmatter::default(), raw);
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            let yaml = &rest[..offset];
            let body = &rest[offset + line.len()..];
            return match serde_yaml::from_str::<Frontmatter>(yaml) {
                Ok(fm) => (fm, body.strip_prefix('\n').unwrap_or(body)),
                Err(_) => (Frontmatter::default(), raw),
            };
        }
        offset += line.len();
    }
    (Frontmatter::default(), raw)
}

pub fn join(fm: &Frontmatter, body: &str) -> Result<String> {
    let yaml = serde_yaml::to_string(fm)?;
    Ok(format!("---\n{yaml}---\n\n{body}"))
}
