//! skills.py 的 Rust 对应物：六家 agent 技能矩阵扫描 + symlink 安装/移除。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// 六家 agent 的全局技能目录（home 相对；与 Python 版一致）
pub const AGENT_SKILL_DIRS: &[(&str, &str)] = &[
    ("claude-code", ".claude/skills"),
    ("kimi-code", ".kimi-code/skills"),
    ("zcode", ".zcode/skills"),
    ("minimax-code", ".minimax/skills"),
    ("codebuddy", ".codebuddy/skills"),
    ("opencode", ".config/opencode/skills"),
];

pub const AGENT_LABELS: &[(&str, &str)] = &[
    ("claude-code", "Claude Code"),
    ("kimi-code", "Kimi Code"),
    ("zcode", "ZCode"),
    ("minimax-code", "MiniMax Code"),
    ("codebuddy", "CodeBuddy"),
    ("opencode", "OpenCode"),
];

/// SKILL.md 正文在详情里的最大字符数
const SKILL_BODY_MAX_CHARS: usize = 16_000;

pub const HUB_DIR: &str = ".agents/skills";
const MAX_SCAN_ENTRIES: usize = 500;

/// skills._parse_frontmatter：`---` 块内 key: value 行（含续行折叠）。
pub fn parse_frontmatter(skill_md: &Path) -> BTreeMap<String, String> {
    let Ok(head) = std::fs::read_to_string(skill_md) else {
        return BTreeMap::new();
    };
    let head: String = head.chars().take(4000).collect();
    let Some(rest) = head.strip_prefix("---") else {
        return BTreeMap::new();
    };
    let Some(end) = rest.find("\n---") else {
        return BTreeMap::new();
    };
    let block = rest[..end].trim_start_matches(['\r', '\n']).to_string();
    let mut fields = BTreeMap::new();
    let mut current_key: Option<String> = None;
    let mut current_value: Vec<String> = Vec::new();
    for line in block.lines() {
        if let Some((key, value)) = split_field(line) {
            if let Some(previous) = current_key.take() {
                fields.insert(previous, current_value.join(" ").trim().to_string());
            }
            current_key = Some(key.to_lowercase());
            let trimmed = value.trim().to_string();
            current_value = if matches!(trimmed.as_str(), ">-" | "|-" | ">") {
                Vec::new()
            } else {
                vec![trimmed]
            };
        } else if current_key.is_some() && (line.starts_with("  ") || line.starts_with('\t')) {
            current_value.push(line.trim().to_string());
        } else if current_key.is_some() {
            let previous = current_key.take().unwrap();
            fields.insert(previous, current_value.join(" ").trim().to_string());
            current_value = Vec::new();
        }
    }
    if let Some(previous) = current_key {
        fields.insert(previous, current_value.join(" ").trim().to_string());
    }
    fields
}

fn split_field(line: &str) -> Option<(&str, &str)> {
    let mut chars = line.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let (key, rest) = line.split_once(':')?;
    if !key.chars().enumerate().all(|(index, ch)| {
        index == 0 || ch.is_alphanumeric() || ch == '_' || ch == '-'
    }) {
        return None;
    }
    Some((key, rest))
}

fn skill_entry(skill_dir: &Path) -> Option<Value> {
    let skill_md = skill_dir.join("SKILL.md");
    if !skill_md.is_file() {
        return None;
    }
    let fields = parse_frontmatter(&skill_md);
    let name = fields
        .get("name")
        .filter(|value| !value.is_empty())
        .cloned()
        .unwrap_or_else(|| {
            skill_dir
                .file_name()
                .map(|file_name| file_name.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
    let description = fields.get("description").cloned().unwrap_or_default();
    Some(json!({
        "name": name,
        "description": description,
        "path": skill_dir.to_string_lossy(),
    }))
}

fn entries_of(directory: &Path) -> BTreeMap<String, Value> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return BTreeMap::new();
    };
    let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    children.sort_by_key(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    });
    let mut map = BTreeMap::new();
    for child in children {
        if map.len() >= MAX_SCAN_ENTRIES {
            break;
        }
        let is_symlink = child.symlink_metadata().map(|meta| meta.is_symlink()).unwrap_or(false);
        let is_dir = child.is_dir();
        if !is_dir && !is_symlink {
            continue;
        }
        let Some(mut entry) = skill_entry(&child) else {
            continue;
        };
        let object = entry.as_object_mut().expect("skill entry is object");
        object.insert("kind".to_string(), json!(if is_symlink { "symlink" } else { "entity" }));
        if is_symlink {
            if let Ok(resolved) = child.canonicalize() {
                object.insert("target".to_string(), json!(resolved.to_string_lossy()));
            }
        }
        let key = child
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        map.insert(key, entry);
    }
    map
}

/// 去掉 SKILL.md 头部的 YAML frontmatter 段（--- ... ---）。
fn strip_frontmatter(raw: &str) -> &str {
    if let Some(rest) = raw.strip_prefix("---") {
        if let Some(end) = rest.find("\n---") {
            let after = &rest[end + 4..];
            return after.strip_prefix('\n').unwrap_or(after);
        }
    }
    raw
}

/// 单个技能详情：元信息 + 各 agent 安装位置 + SKILL.md 正文（hub 优先，截断）。
pub fn skill_detail(home: &Path, name: &str) -> Option<Value> {
    let hub_entries = entries_of(&home.join(HUB_DIR));
    let hub = hub_entries.get(name).cloned();
    let mut present = serde_json::Map::new();
    let mut first: Option<Value> = None;
    for (source, rel) in AGENT_SKILL_DIRS {
        let entries = entries_of(&home.join(rel));
        if let Some(entry) = entries.get(name) {
            present.insert(
                source.to_string(),
                json!({
                    "kind": entry.get("kind"),
                    "path": entry.get("path"),
                }),
            );
            if first.is_none() {
                first = Some(entry.clone());
            }
        }
    }
    let reference = hub.clone().or(first)?;
    let body = reference
        .get("path")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .map(|dir| dir.join("SKILL.md"))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|raw| {
            let body = strip_frontmatter(&raw);
            let mut out: String = body.chars().take(SKILL_BODY_MAX_CHARS).collect();
            if body.chars().count() > SKILL_BODY_MAX_CHARS {
                out.push_str("\n…（已截断）");
            }
            out
        })
        .unwrap_or_default();
    Some(json!({
        "id": name,
        "name": reference.get("name"),
        "description": reference.get("description").and_then(Value::as_str).unwrap_or(""),
        "in_hub": hub.is_some(),
        "hub_path": hub.as_ref().and_then(|entry| entry.get("path")).cloned().unwrap_or(Value::Null),
        "present": Value::Object(present),
        "skill_md_path": reference.get("path").and_then(Value::as_str).map(|p| format!("{p}/SKILL.md")),
        "body": body,
    }))
}

/// skills.scan_skills：六家目录 + 共享枢纽 → 技能×agent 矩阵。
pub fn scan_skills(home: &Path) -> Value {
    let hub_entries = entries_of(&home.join(HUB_DIR));
    let mut per_agent: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for (source, rel) in AGENT_SKILL_DIRS {
        per_agent.insert(source.to_string(), entries_of(&home.join(rel)));
    }
    let mut all_names: std::collections::BTreeSet<String> = hub_entries.keys().cloned().collect();
    for entries in per_agent.values() {
        all_names.extend(entries.keys().cloned());
    }
    let mut skills: Vec<Value> = Vec::new();
    for name in all_names {
        let hub = hub_entries.get(&name);
        let mut present = serde_json::Map::new();
        for (source, entries) in &per_agent {
            if let Some(entry) = entries.get(&name) {
                present.insert(
                    source.clone(),
                    json!({
                        "kind": entry.get("kind"),
                        "path": entry.get("path"),
                    }),
                );
            }
        }
        let first = AGENT_SKILL_DIRS
            .iter()
            .find_map(|(source, _)| per_agent.get(*source).and_then(|entries| entries.get(&name)))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let reference = hub.cloned().unwrap_or(first);
        skills.push(json!({
            "id": name,
            "name": reference.get("name"),
            "description": reference.get("description").and_then(Value::as_str).unwrap_or(""),
            "in_hub": hub.is_some(),
            "hub_path": hub.map(|entry| entry.get("path").cloned().unwrap_or(Value::Null)),
            "present": Value::Object(present),
        }));
    }
    let agents: Vec<Value> = AGENT_SKILL_DIRS
        .iter()
        .map(|(source, rel)| {
            let label = AGENT_LABELS
                .iter()
                .find(|(key, _)| key == source)
                .map(|(_, label)| *label)
                .unwrap_or(source);
            json!({
                "source": source,
                "label": label,
                "dir": home.join(rel).to_string_lossy(),
            })
        })
        .collect();
    json!({
        "hub": home.join(HUB_DIR).to_string_lossy(),
        "agents": agents,
        "skills": skills,
    })
}

/// skills.install_skill：symlink 进各目标 agent 的全局技能目录。
pub fn install_skill(home: &Path, skill_path: &str, agents: &[String]) -> Result<Value, String> {
    let skill_dir = PathBuf::from(skill_path);
    if !skill_dir.is_dir() || !skill_dir.join("SKILL.md").is_file() {
        return Err("invalid skill directory".to_string());
    }
    let Some(skill_name) = skill_dir.file_name().map(|name| name.to_string_lossy().into_owned())
    else {
        return Err("invalid skill directory".to_string());
    };
    let mut installed: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for source in agents {
        let Some((_, rel)) = AGENT_SKILL_DIRS.iter().find(|(key, _)| key == source) else {
            continue;
        };
        let target_dir = home.join(rel);
        std::fs::create_dir_all(&target_dir).map_err(|error| error.to_string())?;
        let link = target_dir.join(&skill_name);
        let exists_symlink = link
            .symlink_metadata()
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false);
        if exists_symlink || link.exists() {
            skipped.push(source.clone());
            continue;
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&skill_dir, &link).map_err(|error| error.to_string())?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&skill_dir, &link).map_err(|error| error.to_string())?;
        installed.push(source.clone());
    }
    Ok(json!({ "installed": installed, "skipped": skipped }))
}

/// skills.remove_skill：symlink 直接删；实体目录需 confirm_entity。
pub fn remove_skill(
    home: &Path,
    skill_name: &str,
    agents: &[String],
    confirm_entity: bool,
) -> Result<Value, String> {
    let mut removed: Vec<String> = Vec::new();
    let mut skipped_entity: Vec<String> = Vec::new();
    for source in agents {
        let Some((_, rel)) = AGENT_SKILL_DIRS.iter().find(|(key, _)| key == source) else {
            continue;
        };
        let link = home.join(rel).join(skill_name);
        let is_symlink = link
            .symlink_metadata()
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false);
        if is_symlink {
            std::fs::remove_file(&link).map_err(|error| error.to_string())?;
            removed.push(source.clone());
        } else if link.is_dir() {
            if confirm_entity {
                std::fs::remove_dir_all(&link).map_err(|error| error.to_string())?;
                removed.push(source.clone());
            } else {
                skipped_entity.push(source.clone());
            }
        }
    }
    Ok(json!({ "removed": removed, "skipped_entity": skipped_entity }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_skill(dir: &Path, name: &str, description: &str) -> PathBuf {
        let skill_dir = dir.join(name);
        fs::create_dir_all(&skill_dir).unwrap();
        fs::write(
            skill_dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {description}\n---\n# body\n"),
        )
        .unwrap();
        skill_dir
    }

    #[test]
    fn scan_matrix_and_install_remove() {
        let home = tempfile::tempdir().unwrap();
        let hub_skill = write_skill(&home.path().join(".agents/skills"), "shared", "枢纽技能");
        write_skill(&home.path().join(".claude/skills"), "claude-only", "claude 专属");
        let _ = hub_skill;

        let matrix = scan_skills(home.path());
        assert_eq!(matrix["skills"].as_array().unwrap().len(), 2);
        let shared = matrix["skills"]
            .as_array()
            .unwrap()
            .iter()
            .find(|skill| skill["id"] == "shared")
            .unwrap();
        assert_eq!(shared["in_hub"], true);
        assert_eq!(shared["description"], "枢纽技能");

        // 安装到 kimi-code
        let result = install_skill(
            home.path(),
            hub_skill.to_string_lossy().as_ref(),
            &["kimi-code".to_string(), "unknown-agent".to_string()],
        )
        .unwrap();
        assert_eq!(result["installed"], json!(["kimi-code"]));
        let link = home.path().join(".kimi-code/skills/shared");
        assert!(link.is_symlink());

        // 重复安装 → skipped
        let again = install_skill(
            home.path(),
            hub_skill.to_string_lossy().as_ref(),
            &["kimi-code".to_string()],
        )
        .unwrap();
        assert_eq!(again["skipped"], json!(["kimi-code"]));

        // 移除：symlink 直接删
        let removal = remove_skill(home.path(), "shared", &["kimi-code".to_string()], false).unwrap();
        assert_eq!(removal["removed"], json!(["kimi-code"]));
        assert!(!link.exists());

        // 实体目录需 confirm_entity
        let entity = write_skill(&home.path().join(".zcode/skills"), "entity-skill", "实体");
        let refused = remove_skill(home.path(), "entity-skill", &["zcode".to_string()], false).unwrap();
        assert_eq!(refused["skipped_entity"], json!(["zcode"]));
        assert!(entity.is_dir());
        let confirmed = remove_skill(home.path(), "entity-skill", &["zcode".to_string()], true).unwrap();
        assert_eq!(confirmed["removed"], json!(["zcode"]));
        assert!(!entity.exists());

        // 非法路径拒绝
        assert!(install_skill(home.path(), "/nonexistent", &["zcode".to_string()]).is_err());
    }
}
