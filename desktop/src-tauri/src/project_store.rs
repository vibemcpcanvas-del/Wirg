//! Atomic per-workspace project CRUD compatible with `adaptive_runner/project_store.py`.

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
        keymap_data.normalize_and_validate()?;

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

        Ok(Project {
            meta: ProjectMeta {
                project_id: project_id.to_string(),
                title: meta_raw.title,
                order: meta_raw.order,
            },
            keymap_data,
            graph_data,
            chat_history,
        })
    }

    pub fn save_project(&self, project: &Project) -> Result<(), StoreError> {
        let mut validated_keymap = project.keymap_data.clone();
        validated_keymap.normalize_and_validate()?;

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
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
