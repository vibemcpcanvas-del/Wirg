//! Atomic per-workspace project CRUD compatible with `adaptive_runner/project_store.py`.

use crate::llm::DEFAULT_MODEL;
use crate::rules::KeymapConfig;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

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
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file");
        let tmp_path = path.with_file_name(format!(".{file_name}.{}.tmp", Uuid::new_v4()));
        let write_result = (|| -> Result<(), StoreError> {
            let mut file = fs::File::create(&tmp_path)?;
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(StoreError::Io(err));
        }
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
                if !line.trim().is_empty() {
                    chat_history.push(serde_json::from_str(line)?);
                }
            }
        }

        let settings_path = dir.join("settings.json");
        let settings = if settings_path.exists() {
            serde_json::from_str(&fs::read_to_string(settings_path)?)?
        } else {
            ProjectSettings::default()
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
        let next_order = existing
            .iter()
            .map(|p| p.meta.order)
            .max()
            .unwrap_or(-1)
            + 1;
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
            .unwrap_or(&remaining[0])
            .clone();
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
        };
        let mut encoded = serde_json::to_string_pretty(&bundle)?;
        encoded.push('\n');
        Ok(encoded)
    }

    pub fn import_project_json(&self, raw_json: &str) -> Result<Project, StoreError> {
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

        let renamed = store.rename_project(&second.meta.project_id, "사냥 루틴").unwrap();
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
        store.save_project(&proj).unwrap();

        let exported = store.export_project_json(&proj.meta.project_id).unwrap();
        let imported = store.import_project_json(&exported).unwrap();

        assert_ne!(imported.meta.project_id, proj.meta.project_id);
        assert_eq!(imported.meta.title, "보스 루틴");
        assert_eq!(imported.keymap_data, proj.keymap_data);
        assert_eq!(imported.chat_history, proj.chat_history);
        assert_eq!(imported.settings, proj.settings);
    }
}
