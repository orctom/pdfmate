use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppStateData {
    pub version: u32,
    pub recent_files: Vec<RecentFile>,
    pub reading_states: HashMap<String, ReadingState>,
}

impl Default for AppStateData {
    fn default() -> Self {
        Self {
            version: 1,
            recent_files: Vec::new(),
            reading_states: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecentFile {
    pub path: String,
    pub opened_at_unix_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReadingState {
    pub page_index: usize,
    pub scroll_y: f32,
    pub zoom: f32,
}

pub fn default_state_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("pdfmate").join("state.json"))
}

pub fn load_state(path: &Path) -> AppStateData {
    let Ok(bytes) = fs::read(path) else {
        return AppStateData::default();
    };
    match serde_json::from_slice::<AppStateData>(&bytes) {
        Ok(state) => state,
        Err(e) => {
            log::warn!("failed to load state {}: {e}", path.display());
            AppStateData::default()
        }
    }
}

pub fn save_state(path: &Path, state: &AppStateData) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(state)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut file = fs::File::create(&tmp_path)?;
    file.write_all(&json)?;
    file.flush()?;
    drop(file);
    fs::rename(tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_state_json() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut state = AppStateData::default();
        state.recent_files.push(RecentFile {
            path: "/tmp/a.pdf".into(),
            opened_at_unix_ms: 1,
        });
        state.reading_states.insert(
            "/tmp/a.pdf".into(),
            ReadingState {
                page_index: 2,
                scroll_y: 10.0,
                zoom: 1.5,
            },
        );
        save_state(&path, &state).unwrap();
        let loaded = load_state(&path);
        assert_eq!(loaded.recent_files.len(), 1);
        assert_eq!(
            loaded
                .reading_states
                .get("/tmp/a.pdf")
                .unwrap()
                .page_index,
            2
        );
    }

    #[test]
    fn corrupt_state_returns_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(&path, "{not json").unwrap();
        let loaded = load_state(&path);
        assert!(loaded.recent_files.is_empty());
        assert!(loaded.reading_states.is_empty());
    }
}
