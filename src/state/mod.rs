use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    Dark,
    EyeCare,
    /// 日间模式；未知/历史值（如旧的 "system"）也归到日间。
    #[default]
    #[serde(other)]
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppStateData {
    pub version: u32,
    pub recent_files: Vec<RecentFile>,
    pub reading_states: HashMap<String, ReadingState>,
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default)]
    pub open_tabs: Vec<String>,
    #[serde(default)]
    pub active_tab_path: Option<String>,
}

impl Default for AppStateData {
    fn default() -> Self {
        Self {
            version: 1,
            recent_files: Vec::new(),
            reading_states: HashMap::new(),
            theme: ThemePreference::Light,
            open_tabs: Vec::new(),
            active_tab_path: None,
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

impl AppStateData {
    pub fn record_recent(&mut self, path: String, now_ms: u64) {
        self.recent_files.retain(|f| f.path != path);
        self.recent_files.insert(
            0,
            RecentFile {
                path,
                opened_at_unix_ms: now_ms,
            },
        );
        if self.recent_files.len() > 10 {
            self.recent_files.truncate(10);
        }
    }

    pub fn remove_recent(&mut self, path: &str) {
        self.recent_files.retain(|f| f.path != path);
    }

    pub fn clear_recent(&mut self) {
        self.recent_files.clear();
    }

    pub fn set_reading_state(&mut self, path: String, state: ReadingState) {
        self.reading_states.insert(path, state);
    }

    pub fn reading_state(&self, path: &str) -> Option<ReadingState> {
        self.reading_states.get(path).cloned()
    }
}

pub fn clamp_reading_state(
    mut state: ReadingState,
    page_count: usize,
    min_zoom: f32,
    max_zoom: f32,
) -> ReadingState {
    if page_count == 0 {
        state.page_index = 0;
    } else if state.page_index >= page_count {
        state.page_index = page_count - 1;
    }
    if state.scroll_y < 0.0 {
        state.scroll_y = 0.0;
    }
    state.zoom = state.zoom.clamp(min_zoom, max_zoom);
    state
}

pub fn normalize_path_key(path: &Path) -> String {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    match abs.canonicalize() {
        Ok(p) => p.to_string_lossy().to_string(),
        Err(_) => abs.to_string_lossy().to_string(),
    }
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
            loaded.reading_states.get("/tmp/a.pdf").unwrap().page_index,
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

    #[test]
    fn recent_list_dedupes_and_caps_at_10() {
        let mut state = AppStateData::default();
        for i in 0..12 {
            state.record_recent(format!("/tmp/{i}.pdf"), i as u64);
        }
        state.record_recent("/tmp/5.pdf".into(), 99);
        assert_eq!(state.recent_files.len(), 10);
        assert_eq!(state.recent_files[0].path, "/tmp/5.pdf");
    }

    #[test]
    fn clamp_reading_state_bounds_values() {
        let rs = ReadingState {
            page_index: 99,
            scroll_y: -5.0,
            zoom: 10.0,
        };
        let clamped = clamp_reading_state(rs, 3, 0.25, 5.0);
        assert_eq!(clamped.page_index, 2);
        assert_eq!(clamped.scroll_y, 0.0);
        assert_eq!(clamped.zoom, 5.0);
    }

    #[test]
    fn normalize_path_key_returns_string() {
        let key = normalize_path_key(Path::new("/tmp/does-not-exist.pdf"));
        assert!(key.ends_with("does-not-exist.pdf"));
    }

    #[test]
    fn theme_defaults_to_light_and_roundtrips() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut state = AppStateData::default();
        assert_eq!(state.theme, ThemePreference::Light);
        state.theme = ThemePreference::Dark;
        save_state(&path, &state).unwrap();
        let loaded = load_state(&path);
        assert_eq!(loaded.theme, ThemePreference::Dark);
    }

    #[test]
    fn old_state_without_theme_defaults_to_light() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(
            &path,
            r#"{"version":1,"recent_files":[],"reading_states":{}}"#,
        )
        .unwrap();
        let loaded = load_state(&path);
        assert_eq!(loaded.theme, ThemePreference::Light);
    }

    #[test]
    fn legacy_system_theme_maps_to_light() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(
            &path,
            r#"{"version":1,"recent_files":[],"reading_states":{},"theme":"system"}"#,
        )
        .unwrap();
        let loaded = load_state(&path);
        assert_eq!(loaded.theme, ThemePreference::Light);
    }

    #[test]
    fn eye_care_theme_roundtrips() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        let state = AppStateData {
            theme: ThemePreference::EyeCare,
            ..AppStateData::default()
        };
        save_state(&path, &state).unwrap();
        let loaded = load_state(&path);
        assert_eq!(loaded.theme, ThemePreference::EyeCare);
    }

    #[test]
    fn open_tabs_roundtrip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        let state = AppStateData {
            open_tabs: vec!["/tmp/a.pdf".into(), "/tmp/b.pdf".into()],
            active_tab_path: Some("/tmp/b.pdf".into()),
            ..AppStateData::default()
        };
        save_state(&path, &state).unwrap();
        let loaded = load_state(&path);
        assert_eq!(loaded.open_tabs, vec!["/tmp/a.pdf", "/tmp/b.pdf"]);
        assert_eq!(loaded.active_tab_path.as_deref(), Some("/tmp/b.pdf"));
    }

    #[test]
    fn old_state_without_open_tabs_defaults() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("state.json");
        std::fs::write(
            &path,
            r#"{"version":1,"recent_files":[],"reading_states":{},"theme":"system"}"#,
        )
        .unwrap();
        let loaded = load_state(&path);
        assert!(loaded.open_tabs.is_empty());
        assert_eq!(loaded.active_tab_path, None);
    }
}
