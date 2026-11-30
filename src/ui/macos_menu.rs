#![cfg(target_os = "macos")]

use muda::{
    accelerator::{Accelerator, CMD_OR_CTRL},
    CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu,
};
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum NativeMenuAction {
    Open,
    OpenRecent(String),
    ClearRecent,
    RemoveMissingRecent,
    Print,
    Properties,
    CloseTab,
    Quit,
    ThemeSystem,
    ThemeLight,
    ThemeDark,
}

pub struct NativeMenu {
    _menu: Menu,
    recent_submenu: Submenu,
    actions: HashMap<MenuId, NativeMenuAction>,
    last_recent: Vec<String>,
}

impl NativeMenu {
    pub fn build(recent_files: &[String]) -> Result<Self, String> {
        let menu = Menu::new();
        let mut actions = HashMap::new();

        let file_menu = Submenu::new("File", true);

        let open_item = MenuItem::new(
            "Open...",
            true,
            Some(Accelerator::new(
                Some(CMD_OR_CTRL),
                muda::accelerator::Code::KeyO,
            )),
        );
        actions.insert(open_item.id().clone(), NativeMenuAction::Open);
        file_menu.append(&open_item).map_err(|e| e.to_string())?;

        let recent_submenu = Submenu::new("Recent", true);
        Self::populate_recent(&recent_submenu, recent_files, &mut actions)?;
        file_menu
            .append(&recent_submenu)
            .map_err(|e| e.to_string())?;

        file_menu
            .append(&PredefinedMenuItem::separator())
            .map_err(|e| e.to_string())?;

        let print_item = MenuItem::new(
            "Print...",
            true,
            Some(Accelerator::new(
                Some(CMD_OR_CTRL),
                muda::accelerator::Code::KeyP,
            )),
        );
        actions.insert(print_item.id().clone(), NativeMenuAction::Print);
        file_menu.append(&print_item).map_err(|e| e.to_string())?;

        let props_item = MenuItem::new(
            "Properties...",
            true,
            Some(Accelerator::new(
                Some(CMD_OR_CTRL),
                muda::accelerator::Code::KeyI,
            )),
        );
        actions.insert(props_item.id().clone(), NativeMenuAction::Properties);
        file_menu.append(&props_item).map_err(|e| e.to_string())?;

        let close_item = MenuItem::new(
            "Close Tab",
            true,
            Some(Accelerator::new(
                Some(CMD_OR_CTRL),
                muda::accelerator::Code::KeyW,
            )),
        );
        actions.insert(close_item.id().clone(), NativeMenuAction::CloseTab);
        file_menu.append(&close_item).map_err(|e| e.to_string())?;

        file_menu
            .append(&PredefinedMenuItem::separator())
            .map_err(|e| e.to_string())?;

        let quit_item = MenuItem::new(
            "Quit PdfMate",
            true,
            Some(Accelerator::new(
                Some(CMD_OR_CTRL),
                muda::accelerator::Code::KeyQ,
            )),
        );
        actions.insert(quit_item.id().clone(), NativeMenuAction::Quit);
        file_menu.append(&quit_item).map_err(|e| e.to_string())?;

        let view_menu = Submenu::new("View", true);
        let theme_menu = Submenu::new("Theme", true);
        let theme_system = CheckMenuItem::new("System", true, true, None);
        let theme_light = CheckMenuItem::new("Light", true, false, None);
        let theme_dark = CheckMenuItem::new("Dark", true, false, None);
        actions.insert(theme_system.id().clone(), NativeMenuAction::ThemeSystem);
        actions.insert(theme_light.id().clone(), NativeMenuAction::ThemeLight);
        actions.insert(theme_dark.id().clone(), NativeMenuAction::ThemeDark);
        theme_menu
            .append(&theme_system)
            .map_err(|e| e.to_string())?;
        theme_menu.append(&theme_light).map_err(|e| e.to_string())?;
        theme_menu.append(&theme_dark).map_err(|e| e.to_string())?;
        view_menu.append(&theme_menu).map_err(|e| e.to_string())?;

        menu.append(&file_menu).map_err(|e| e.to_string())?;
        menu.append(&view_menu).map_err(|e| e.to_string())?;

        menu.init_for_nsapp();
        Ok(Self {
            _menu: menu,
            recent_submenu,
            actions,
            last_recent: recent_files.to_vec(),
        })
    }

    fn populate_recent(
        submenu: &Submenu,
        recent_files: &[String],
        actions: &mut HashMap<MenuId, NativeMenuAction>,
    ) -> Result<(), String> {
        // remove existing items
        loop {
            let items = submenu.items();
            let Some(item) = items.first() else {
                break;
            };
            match item {
                MenuItemKind::MenuItem(i) => submenu.remove(i).map_err(|e| e.to_string())?,
                MenuItemKind::Submenu(i) => submenu.remove(i).map_err(|e| e.to_string())?,
                MenuItemKind::Predefined(i) => submenu.remove(i).map_err(|e| e.to_string())?,
                MenuItemKind::Check(i) => submenu.remove(i).map_err(|e| e.to_string())?,
                MenuItemKind::Icon(i) => submenu.remove(i).map_err(|e| e.to_string())?,
            };
        }

        if recent_files.is_empty() {
            let empty = MenuItem::new("No recent files", false, None);
            submenu.append(&empty).map_err(|e| e.to_string())?;
        } else {
            for path in recent_files {
                let label = std::path::Path::new(path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(path);
                let exists = std::path::Path::new(path).exists();
                let text = if exists {
                    label.to_string()
                } else {
                    format!("{label} (missing)")
                };
                let item = MenuItem::new(text, exists, None);
                actions.insert(
                    item.id().clone(),
                    NativeMenuAction::OpenRecent(path.clone()),
                );
                submenu.append(&item).map_err(|e| e.to_string())?;
            }
            submenu
                .append(&PredefinedMenuItem::separator())
                .map_err(|e| e.to_string())?;
            let remove_missing = MenuItem::new("Remove missing", true, None);
            actions.insert(
                remove_missing.id().clone(),
                NativeMenuAction::RemoveMissingRecent,
            );
            submenu.append(&remove_missing).map_err(|e| e.to_string())?;
            let clear = MenuItem::new("Clear recent", true, None);
            actions.insert(clear.id().clone(), NativeMenuAction::ClearRecent);
            submenu.append(&clear).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn update_recent(&mut self, recent_files: &[String]) -> Result<(), String> {
        if self.last_recent == recent_files {
            return Ok(());
        }
        self.actions.retain(|_, a| {
            !matches!(
                a,
                NativeMenuAction::OpenRecent(_)
                    | NativeMenuAction::ClearRecent
                    | NativeMenuAction::RemoveMissingRecent
            )
        });
        Self::populate_recent(&self.recent_submenu, recent_files, &mut self.actions)?;
        self.last_recent = recent_files.to_vec();
        Ok(())
    }

    pub fn poll_actions(&self) -> Vec<NativeMenuAction> {
        let mut out = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if let Some(action) = self.actions.get(event.id()) {
                out.push(action.clone());
            }
        }
        out
    }
}
