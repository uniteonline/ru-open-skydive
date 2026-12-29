use crate::config::app_data_dir;
use crate::privacy::PrivacyGuard;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStep {
    pub action: String,
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub combo: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub delta: i32,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub risky: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedWorkflow {
    pub id: String,
    pub name: String,
    pub trigger_phrase: String,
    pub window_hint: String,
    pub created_at: u64,
    pub run_count: u64,
    pub steps: Vec<WorkflowStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct WorkflowFile {
    version: u32,
    workflows: Vec<SavedWorkflow>,
}

fn workflows_path() -> PathBuf {
    app_data_dir().join("workflows.json")
}

fn norm(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .replace('ё', "е")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn list_workflows() -> Vec<SavedWorkflow> {
    let path = workflows_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str::<WorkflowFile>(raw.trim_start_matches('\u{feff}'))
        .map(|f| f.workflows)
        .unwrap_or_default()
}

fn write_workflows(list: &[SavedWorkflow]) -> Result<(), String> {
    let path = workflows_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let data = WorkflowFile {
        version: 1,
        workflows: list.to_vec(),
    };
    let json = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())
}

pub fn save_workflow(
    name: &str,
    trigger_phrase: &str,
    window_hint: &str,
    steps: Vec<WorkflowStep>,
    guard: &PrivacyGuard,
) -> Result<SavedWorkflow, String> {
    let clean_name = name.trim().chars().take(72).collect::<String>();
    if clean_name.is_empty() {
        return Err("Введите название сценария.".into());
    }
    if steps.is_empty() {
        return Err("Сначала выполните хотя бы одну команду, чтобы сохранить её как 0-токен макрос.".into());
    }
    if !window_hint.trim().is_empty() {
        let verdict = guard.can_capture(window_hint);
        if !verdict.allowed {
            return Err(verdict.reason_ru);
        }
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut rnd = [0u8; 5];
    let _ = getrandom::fill(&mut rnd);
    let id = rnd.iter().map(|b| format!("{b:02x}")).collect::<String>();

    let wf = SavedWorkflow {
        id,
        name: clean_name.clone(),
        trigger_phrase: if trigger_phrase.trim().is_empty() {
            clean_name.clone()
        } else {
            trigger_phrase.trim().chars().take(120).collect()
        },
        window_hint: window_hint.trim().chars().take(120).collect(),
        created_at: now,
        run_count: 0,
        steps,
    };

    let target = norm(&wf.name);
    let mut existing = list_workflows();
    existing.retain(|item| norm(&item.name) != target);
    existing.insert(0, wf.clone());
    existing.truncate(50);
    write_workflows(&existing)?;
    Ok(wf)
}

pub fn delete_workflow(id: &str) -> Result<bool, String> {
    let mut existing = list_workflows();
    let before = existing.len();
    existing.retain(|w| w.id != id);
    if existing.len() == before {
        return Ok(false);
    }
    write_workflows(&existing)?;
    Ok(true)
}

pub fn find_workflow_by_phrase(command: &str) -> Option<SavedWorkflow> {
    let target = norm(command);
    if target.is_empty() {
        return None;
    }
    list_workflows()
        .into_iter()
        .find(|wf| norm(&wf.name) == target || norm(&wf.trigger_phrase) == target)
}

pub fn increment_run_count(id: &str) {
    let mut list = list_workflows();
    let mut changed = false;
    for wf in &mut list {
        if wf.id == id {
            wf.run_count += 1;
            changed = true;
        }
    }
    if changed {
        let _ = write_workflows(&list);
    }
}
