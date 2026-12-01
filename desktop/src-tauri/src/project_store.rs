//! Atomic per-workspace project CRUD compatible with `adaptive_runner/project_store.py`.

use crate::llm::DEFAULT_MODEL;
use crate::rules::KeymapConfig;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

const KEEP_RECENT_CHAT_TURNS: usize = 8;
const MAX_ROLLING_SUMMARY_CHARS: usize = 1500;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("invalid project id")]
    InvalidProjectId,
    #[error("project title cannot be empty")]
    EmptyTitle,
    #[error("cannot delete the last remaining project")]
    CannotDeleteLastProject,
    #[error("project not found: {0}")]
    NotFound(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid keymap: {0}")]
    Rule(#[from] crate::rules::RuleError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub project_id: String,
    pub title: String,
    pub order: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSettings {
    #[serde(default = "default_target_mode")]
    pub target_mode: String,
    #[serde(default = "default_target_window")]
    pub target_window: String,
    #[serde(default = "default_assistant_model")]
    pub assistant_model: String,
}

fn default_target_mode() -> String {
    "virtual".to_string()
}

fn default_target_window() -> String {
    "Sandbox (Virtual)".to_string()
}

fn default_assistant_model() -> String {
    DEFAULT_MODEL.to_string()
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            target_mode: default_target_mode(),
            target_window: default_target_window(),
            assistant_model: default_assistant_model(),
        }
    }
}

/// Persistent per-project LLM context memory for incremental rule building.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectContextMemory {
    #[serde(default)]
    pub rolling_summary: String,
    #[serde(default)]
    pub summarized_turn_count: usize,
    #[serde(default)]
    pub domain_notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedMeta {
    title: String,
    #[serde(default)]
    order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ActivePointer {
    active: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub meta: ProjectMeta,
    pub keymap_data: KeymapConfig,
    pub graph_data: Value,
    pub chat_history: Vec<Value>,
    #[serde(default)]
    pub settings: ProjectSettings,
    #[serde(default)]
    pub context_memory: ProjectContextMemory,
}

impl Project {
    /// Deterministically compacts older chat turns (beyond the latest 8) into
    /// `context_memory.rolling_summary` so long multi-turn sessions stay bounded
    /// without losing prior routine intent or applied/cancelled proposal outcomes.
    pub fn compact_context_memory(&mut self) {
        if self.chat_history.len() <= KEEP_RECENT_CHAT_TURNS {
            return;
        }
        let target_count = self.chat_history.len() - KEEP_RECENT_CHAT_TURNS;
        if target_count <= self.context_memory.summarized_turn_count {
            return;
        }

        let mut lines: Vec<String> = self
            .context_memory
            .rolling_summary
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();

        for entry in &self.chat_history[self.context_memory.summarized_turn_count..target_count] {
            let role = entry
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("assistant");
            let raw_text = entry
                .get("text")
                .or_else(|| entry.get("content"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if raw_text.is_empty() {
                continue;
            }
            let snippet: String = raw_text
                .replace('\n', " ")
                .chars()
                .take(90)
                .collect();
            let resolved_tag = entry
                .get("proposal")
                .and_then(|p| p.get("resolved"))
                .and_then(Value::as_str)
                .map(|r| match r {
                    "applied" => "[적용됨]",
                    "cancelled" => "[취소됨]",
                    _ => "",
                })
                .unwrap_or("");
            let prefix = if role == "user" { "U" } else { "A" };
            if resolved_tag.is_empty() {
                lines.push(format!("- {prefix}: {snippet}"));
            } else {
                lines.push(format!("- {prefix}{resolved_tag}: {snippet}"));
            }
        }

        // Keep newest lines within the character budget.
        let mut kept: Vec<String> = Vec::new();
        let mut total_chars = 0usize;
        for line in lines.into_iter().rev() {
            let len = line.chars().count() + 1;
            if total_chars + len > MAX_ROLLING_SUMMARY_CHARS && !kept.is_empty() {
                break;
            }
            total_chars += len;
            kept.push(line);
        }
        kept.reverse();

        self.context_memory.rolling_summary = kept.join("\n");
        self.context_memory.summarized_turn_count = target_count;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PortableProjectBundle {
    #[serde(default)]
    meta: Option<PersistedMeta>,
    keymap_data: KeymapConfig,
    #[serde(default = "empty_object")]
    graph_data: Value,
    #[serde(default)]
    chat_history: Vec<Value>,
    #[serde(default)]
    settings: ProjectSettings,
    #[serde(default)]
    context_memory: ProjectContextMemory,
}

fn empty_object() -> Value {
    serde_json::json!({})
}

pub struct ProjectStore {
    root: PathBuf,
    active_path: PathBuf,
}

impl ProjectStore {
    pub fn new(workspace: impl AsRef<Path>) -> Self {
        let base = workspace.as_ref().join(".adaptive-runner");
        Self {
            root: base.join("projects"),
            active_path: base.join("active-project.json"),
        }
    }

    fn project_dir(&self, project_id: &str) -> Result<PathBuf, StoreError> {
        let valid = !project_id.is_empty()
            && project_id.len() <= 64
            && project_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            return Err(StoreError::InvalidProjectId);
        }
        Ok(self.root.join(project_id))
    }

    fn write_text_atomic(path: &Path, content: &str) -> Result<(), StoreError> {
        crate::security_io::write_secure_atomic(path, content.as_bytes())?;
        Ok(())
    }

    fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), StoreError> {
        let mut encoded = serde_json::to_string_pretty(value)?;
        encoded.push('\n');
        Self::write_text_atomic(path, &encoded)
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, StoreError> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let mut projects = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            if !entry.path().is_dir() {
                continue;
            }
            if let Some(name) = entry.file_name().to_str() {
                if let Ok(project) = self.load_project(name) {
                    projects.push(project);
                }
            }
        }
        projects.sort_by_key(|p| p.meta.order);
        Ok(projects)
    }

    pub fn load_project(&self, project_id: &str) -> Result<Project, StoreError> {
        let dir = self.project_dir(project_id)?;
        let meta_raw: PersistedMeta =
            serde_json::from_str(&fs::read_to_string(dir.join("meta.json"))?)?;
        let mut keymap_data: KeymapConfig =
            serde_json::from_str(&fs::read_to_string(dir.join("keymap.json"))?)?;
        keymap_data.normalize_and_validate_studio_lanes()?;

        let graph_path = dir.join("graph.json");
        let graph_data = if graph_path.exists() {
            serde_json::from_str(&fs::read_to_string(graph_path)?)?
        } else {
            serde_json::json!({})
        };

        let chat_path = dir.join("chat-history.jsonl");
        let mut chat_history = Vec::new();
        if chat_path.exists() {
            for line in fs::read_to_string(chat_path)?.lines() {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    // Phase 24 (RT-16): Skip truncated/corrupt tail lines instead of hiding the entire project.
                    if let Ok(entry) = serde_json::from_str(trimmed) {
                        chat_history.push(entry);
                    }
                }
            }
        }

        let settings_path = dir.join("settings.json");
        let settings = if settings_path.exists() {
            serde_json::from_str(&fs::read_to_string(settings_path)?)?
        } else {
            ProjectSettings::default()
        };

        let memory_path = dir.join("context-memory.json");
        let context_memory = if memory_path.exists() {
            serde_json::from_str(&fs::read_to_string(memory_path)?)?
        } else {
            ProjectContextMemory::default()
        };

        Ok(Project {
            meta: ProjectMeta {
                project_id: project_id.to_string(),
                title: meta_raw.title,
                order: meta_raw.order,
            },
            keymap_data,
            graph_data,
            chat_history,
            settings,
            context_memory,
        })
    }

    pub fn save_project(&self, project: &Project) -> Result<(), StoreError> {
        let mut validated_keymap = project.keymap_data.clone();
        validated_keymap.normalize_and_validate_studio_lanes()?;

        let dir = self.project_dir(&project.meta.project_id)?;
        Self::write_json_atomic(
            &dir.join("meta.json"),
            &PersistedMeta {
                title: project.meta.title.clone(),
                order: project.meta.order,
            },
        )?;
        Self::write_json_atomic(&dir.join("keymap.json"), &validated_keymap)?;
        Self::write_json_atomic(&dir.join("graph.json"), &project.graph_data)?;
        Self::write_json_atomic(&dir.join("settings.json"), &project.settings)?;
        Self::write_json_atomic(&dir.join("context-memory.json"), &project.context_memory)?;

        let mut chat_content = String::new();
        for entry in &project.chat_history {
            chat_content.push_str(&serde_json::to_string(entry)?);
            chat_content.push('\n');
        }
        Self::write_text_atomic(&dir.join("chat-history.jsonl"), &chat_content)?;
        Ok(())
    }

    pub fn create_project(&self, title: &str) -> Result<Project, StoreError> {
        let existing = self.list_projects()?;
        let next_order = existing.iter().map(|p| p.meta.order).max().unwrap_or(-1) + 1;
        let mut project_id = Uuid::new_v4().to_string()[..8].to_string();
        while self.project_dir(&project_id)?.exists() {
            project_id = Uuid::new_v4().to_string()[..8].to_string();
        }
        let project = Project {
            meta: ProjectMeta {
                project_id,
                title: title.to_string(),
                order: next_order,
            },
            keymap_data: KeymapConfig::default(),
            graph_data: serde_json::json!({}),
            chat_history: Vec::new(),
            settings: ProjectSettings::default(),
            context_memory: ProjectContextMemory::default(),
        };
        self.save_project(&project)?;
        Ok(project)
    }

    pub fn active_project_id(&self) -> Option<String> {
        let text = fs::read_to_string(&self.active_path).ok()?;
        let pointer: ActivePointer = serde_json::from_str(&text).ok()?;
        Some(pointer.active)
    }

    pub fn set_active(&self, project_id: &str) -> Result<(), StoreError> {
        let _ = self.project_dir(project_id)?;
        Self::write_json_atomic(
            &self.active_path,
            &ActivePointer {
                active: project_id.to_string(),
            },
        )
    }

    pub fn ensure_default(&self) -> Result<Project, StoreError> {
        let projects = self.list_projects()?;
        if !projects.is_empty() {
            let active = self.active_project_id();
            let selected = active
                .as_deref()
                .and_then(|id| projects.iter().find(|p| p.meta.project_id == id))
                .unwrap_or(&projects[0])
                .clone();
            self.set_active(&selected.meta.project_id)?;
            return Ok(selected);
        }
        let created = self.create_project("기본 프로젝트")?;
        self.set_active(&created.meta.project_id)?;
        Ok(created)
    }

    pub fn rename_project(&self, project_id: &str, new_title: &str) -> Result<Project, StoreError> {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return Err(StoreError::EmptyTitle);
        }
        let mut project = self.load_project(project_id)?;
        project.meta.title = trimmed.to_string();
        self.save_project(&project)?;
        Ok(project)
    }

    pub fn delete_project(&self, project_id: &str) -> Result<Project, StoreError> {
        let _ = self.project_dir(project_id)?;
        let existing = self.list_projects()?;
        if !existing.iter().any(|p| p.meta.project_id == project_id) {
            return Err(StoreError::NotFound(project_id.to_string()));
        }
        if existing.len() <= 1 {
            return Err(StoreError::CannotDeleteLastProject);
        }
        let dir = self.project_dir(project_id)?;
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        let remaining = self.list_projects()?;
        let active_id = self.active_project_id();
        let next_active = active_id
            .as_deref()
            .filter(|id| *id != project_id)
            .and_then(|id| remaining.iter().find(|p| p.meta.project_id == id))
            .or_else(|| remaining.first())
            .cloned()
            .ok_or(StoreError::CannotDeleteLastProject)?;
        self.set_active(&next_active.meta.project_id)?;
        Ok(next_active)
    }

    pub fn export_project_json(&self, project_id: &str) -> Result<String, StoreError> {
        let project = self.load_project(project_id)?;
        let bundle = PortableProjectBundle {
            meta: Some(PersistedMeta {
                title: project.meta.title,
                order: project.meta.order,
            }),
            keymap_data: project.keymap_data,
            graph_data: project.graph_data,
            chat_history: project.chat_history,
            settings: project.settings,
            context_memory: project.context_memory,
        };
        let mut encoded = serde_json::to_string_pretty(&bundle)?;
        encoded.push('\n');
        Ok(encoded)
    }

    pub fn import_project_json(&self, raw_json: &str) -> Result<Project, StoreError> {
        const MAX_IMPORT_BYTES: usize = 2 * 1024 * 1024;
        if raw_json.len() > MAX_IMPORT_BYTES {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "project import payload exceeds 2 MiB limit",
            )));
        }
        let mut bundle: PortableProjectBundle = serde_json::from_str(raw_json)?;
        bundle.keymap_data.normalize_and_validate_studio_lanes()?;
        let title = bundle
            .meta
            .as_ref()
            .map(|m| m.title.trim())
            .filter(|t| !t.is_empty())
            .unwrap_or("가져온 프로젝트");

        let mut created = self.create_project(title)?;
        created.keymap_data = bundle.keymap_data;
        created.graph_data = bundle.graph_data;
        created.chat_history = bundle.chat_history;
        created.settings = bundle.settings;
        created.context_memory = bundle.context_memory;
        self.save_project(&created)?;
        self.set_active(&created.meta.project_id)?;
        Ok(created)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::InputRule;
    use tempfile::TempDir;

    #[test]
    fn round_trips_default_project_atomically() {
        let dir = TempDir::new().unwrap();
        let store = ProjectStore::new(dir.path());
        let project = store.ensure_default().unwrap();
        assert_eq!(project.meta.title, "기본 프로젝트");
        let loaded = store.load_project(&project.meta.project_id).unwrap();
        assert_eq!(loaded.keymap_data, KeymapConfig::default());
        assert_eq!(
            store.active_project_id().as_deref(),
            Some(project.meta.project_id.as_str())
        );
    }

    #[test]
    fn rename_and_delete_project_preserve_last_slot_invariant() {
        let dir = TempDir::new().unwrap();
        let store = ProjectStore::new(dir.path());
        let first = store.ensure_default().unwrap();
        let second = store.create_project("보조 루틴").unwrap();

        let renamed = store
            .rename_project(&second.meta.project_id, "사냥 루틴")
            .unwrap();
        assert_eq!(renamed.meta.title, "사냥 루틴");

        let new_active = store.delete_project(&second.meta.project_id).unwrap();
        assert_eq!(new_active.meta.project_id, first.meta.project_id);
        assert!(matches!(
            store.delete_project(&first.meta.project_id),
            Err(StoreError::CannotDeleteLastProject)
        ));
    }

    #[test]
    fn export_and_import_round_trip_rules_chat_and_settings() {
        let dir = TempDir::new().unwrap();
        let store = ProjectStore::new(dir.path());
        let mut proj = store.create_project("보스 루틴").unwrap();
        proj.keymap_data.input_rules.push(InputRule {
            keys: vec!["d".into()],
            conditions: vec![],
            minimum_interval_seconds: 0.5,
            refresh_interval_seconds: Some(19.0),
        });
        proj.chat_history = vec![serde_json::json!({"role": "user", "text": "D키 19초마다"})];
        proj.settings = ProjectSettings {
            target_mode: "windows".into(),
            target_window: "Game Client".into(),
            assistant_model: "gemini-3-8-flash".into(),
        };
        proj.context_memory = ProjectContextMemory {
            rolling_summary: "- U: 보스전 설치기 루틴 구성".into(),
            summarized_turn_count: 1,
            domain_notes: vec!["D키는 30초 설치기".into()],
        };
        store.save_project(&proj).unwrap();

        let exported = store.export_project_json(&proj.meta.project_id).unwrap();
        let imported = store.import_project_json(&exported).unwrap();

        assert_ne!(imported.meta.project_id, proj.meta.project_id);
        assert_eq!(imported.meta.title, "보스 루틴");
        assert_eq!(imported.keymap_data, proj.keymap_data);
        assert_eq!(imported.chat_history, proj.chat_history);
        assert_eq!(imported.settings, proj.settings);
        assert_eq!(imported.context_memory, proj.context_memory);
    }

    #[test]
    fn compact_context_memory_rolls_older_turns_and_preserves_resolution() {
        let dir = TempDir::new().unwrap();
        let store = ProjectStore::new(dir.path());
        let mut proj = store.create_project("장기 세션").unwrap();
        for i in 0..12 {
            proj.chat_history.push(serde_json::json!({
                "role": if i % 2 == 0 { "user" } else { "assistant" },
                "text": format!("대화 턴 {i}"),
                "proposal": if i % 2 == 1 {
                    serde_json::json!({ "resolved": "applied" })
                } else {
                    serde_json::Value::Null
                }
            }));
        }
        proj.compact_context_memory();
        assert_eq!(proj.context_memory.summarized_turn_count, 4);
        assert!(proj.context_memory.rolling_summary.contains("대화 턴 0"));
        assert!(proj.context_memory.rolling_summary.contains("[적용됨]"));
        assert!(!proj.context_memory.rolling_summary.contains("대화 턴 11"));
    }
}
