//! YAML frontmatter parsing and validation for rule files.

use serde::Deserialize;

/// Frontmatter fields of a rule file (design section 5.1).
#[derive(Debug, Clone, PartialEq)]
pub struct Frontmatter {
    pub id: String,
    pub scope: Option<Vec<String>>,
    pub tags: Vec<String>,
    pub priority: Priority,
    pub status: Status,
    pub kind: Kind,
    pub rationale: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Hard,
    Soft,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Active,
    Deprecated,
    Proposal,
}

/// What the rule is for (design 18): `rule` is injectable, `reference` is
/// only searchable — specs/runbooks never pollute the injection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Rule,
    Reference,
}

/// Raw frontmatter as written in the file (fields optional at this stage).
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: Option<String>,
    /// Accepts a single string or a list of strings.
    scope: Option<OneOrMany>,
    tags: Option<OneOrMany>,
    priority: Option<String>,
    status: Option<String>,
    kind: Option<String>,
    rationale: Option<String>,
}

/// String or list of strings (single is sugar for a list of one).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    fn into_vec(self) -> Vec<String> {
        match self {
            OneOrMany::One(value) => vec![value],
            OneOrMany::Many(values) => values,
        }
    }
}

/// Split `---`-delimited frontmatter from the body.
///
/// Returns `(frontmatter_yaml, body)`; `None` when the file has no frontmatter.
pub fn split(content: &str) -> Option<(&str, &str)> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let rest = content.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    let yaml = &rest[..end];
    let body = rest[end + 1..].trim_start_matches("---\n").trim();
    Some((yaml, body))
}

/// Parse and validate frontmatter against required fields.
///
/// `require_fields` comes from `lint.require_fields` in the config.
/// Empty scope lists are rejected here; semantic checks (absolute paths,
/// annulled scopes) belong to lint.
pub fn parse(yaml: &str, require_fields: &[String]) -> Result<Frontmatter, String> {
    let raw: Raw = serde_yaml::from_str(yaml).map_err(|e| format!("invalid frontmatter: {e}"))?;
    let fields = raw;
    let id = require(&fields.id, "id", require_fields)?;
    // Scope is always optional: absent scope means "applies always"
    // (design 6.1). An *empty* scope list, however, is a bug (design 6.4).
    let scope: Option<Vec<String>> = match fields.scope.clone() {
        None => None,
        Some(list) => {
            let values = list.into_vec();
            if values.iter().all(|value| value.trim().is_empty()) {
                return Err(
                    "scope is an empty list; a rule without targets is a bug, not a rule"
                        .to_string(),
                );
            }
            Some(values)
        }
    };
    let tags = match fields.tags.clone() {
        None => require_absent("tags", require_fields)?,
        Some(list) => list.into_vec(),
    };
    let priority = match &fields.priority {
        None => {
            require_absent("priority", require_fields)?;
            Priority::Soft
        }
        Some(text) => parse_priority(text)?,
    };
    let status = match &fields.status {
        None => {
            require_absent("status", require_fields)?;
            Status::Active
        }
        Some(text) => parse_status(text)?,
    };
    let kind = match fields.kind.as_deref() {
        None => Kind::Rule,
        Some("rule") => Kind::Rule,
        Some("reference") => Kind::Reference,
        Some(other) => {
            return Err(format!(
                "invalid kind `{other}` (expected rule | reference)"
            ))
        }
    };
    let rationale = match &fields.rationale {
        None => {
            require_absent("rationale", require_fields)?;
            String::new()
        }
        Some(text) => text.trim().to_string(),
    };
    Ok(Frontmatter {
        id,
        scope,
        tags,
        priority,
        status,
        kind,
        rationale,
    })
}

fn require(value: &Option<String>, field: &str, required: &[String]) -> Result<String, String> {
    let text = value.clone().unwrap_or_default();
    if text.trim().is_empty() && required.iter().any(|name| name == field) {
        return Err(format!("required field `{field}` is missing or empty"));
    }
    Ok(text.trim().to_string())
}

fn require_absent(field: &str, required: &[String]) -> Result<Vec<String>, String> {
    if required.iter().any(|name| name == field) {
        return Err(format!("required field `{field}` is missing"));
    }
    Ok(Vec::new())
}

fn parse_priority(text: &str) -> Result<Priority, String> {
    match text.trim() {
        "hard" => Ok(Priority::Hard),
        "soft" => Ok(Priority::Soft),
        other => Err(format!("invalid priority `{other}` (expected hard | soft)")),
    }
}

fn parse_status(text: &str) -> Result<Status, String> {
    match text.trim() {
        "active" => Ok(Status::Active),
        "deprecated" => Ok(Status::Deprecated),
        "proposal" => Ok(Status::Proposal),
        other => Err(format!(
            "invalid status `{other}` (expected active | deprecated | proposal)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [&str; 6] = ["id", "scope", "tags", "priority", "status", "rationale"];

    fn required_all() -> Vec<String> {
        ALL.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn parses_full_frontmatter() {
        let yaml = "id: auth\nscope:\n  - src/**\n  - \"!src/legacy/**\"\ntags: [auth]\npriority: hard\nstatus: active\nrationale: keep auth consistent\n";
        let front = parse(yaml, &required_all()).expect("valid");
        assert_eq!(front.id, "auth");
        assert_eq!(
            front.scope,
            Some(vec!["src/**".to_string(), "!src/legacy/**".to_string()])
        );
        assert_eq!(front.priority, Priority::Hard);
        assert_eq!(front.status, Status::Active);
    }

    #[test]
    fn scope_accepts_single_string() {
        let yaml = "id: a\nscope: src/**\n";
        let front = parse(yaml, &[]).expect("valid");
        assert_eq!(front.scope, Some(vec!["src/**".to_string()]));
    }

    #[test]
    fn empty_scope_is_rejected() {
        let yaml = "id: a\nscope: []\n";
        let error = parse(yaml, &[]).expect_err("must fail");
        assert!(error.contains("empty list"));
    }

    #[test]
    fn missing_required_field_fails() {
        let yaml = "id: a\nscope: src/**\n";
        let error = parse(yaml, &required_all()).expect_err("must fail");
        assert!(error.contains("`tags`"));
    }

    #[test]
    fn missing_required_priority_fails() {
        let yaml = "id: a\nscope: src/**\ntags: [t]\n";
        let error = parse(yaml, &required_all()).expect_err("must fail");
        assert!(error.contains("`priority`"));
    }

    #[test]
    fn absent_scope_is_valid_applies_always() {
        let yaml = "id: a\n";
        let front = parse(yaml, &[]).expect("valid");
        assert_eq!(front.scope, None);
    }

    #[test]
    fn invalid_priority_fails() {
        let yaml = "id: a\npriority: urgent\n";
        let error = parse(yaml, &[]).expect_err("must fail");
        assert!(error.contains("invalid priority"));
    }

    #[test]
    fn invalid_status_fails() {
        let yaml = "id: a\nstatus: archived\n";
        assert!(parse(yaml, &[]).is_err());
    }

    #[test]
    fn kind_field_parses_both_values() {
        let front = parse("id: a\nkind: reference\n", &[]).expect("valid");
        assert_eq!(front.kind, Kind::Reference);
        let front = parse("id: a\nkind: rule\n", &[]).expect("valid");
        assert_eq!(front.kind, Kind::Rule);
        assert!(parse("id: a\nkind: bogus\n", &[]).is_err());
        // default when absent
        let front = parse("id: a\n", &[]).expect("valid");
        assert_eq!(front.kind, Kind::Rule);
    }

    #[test]
    fn unknown_field_fails() {
        let yaml = "id: a\nscoope: x\n";
        assert!(parse(yaml, &[]).is_err());
    }

    #[test]
    fn split_extracts_yaml_and_body() {
        let content = "---\nid: a\n---\nbody text\n";
        let (yaml, body) = split(content).expect("frontmatter present");
        assert!(yaml.contains("id: a"));
        assert_eq!(body, "body text");
    }

    #[test]
    fn split_without_frontmatter_is_none() {
        assert!(split("plain text\n").is_none());
    }
}
