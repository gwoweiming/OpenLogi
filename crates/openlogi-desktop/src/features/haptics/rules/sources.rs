//! Discover Windows toast identities, not foreground processes or message text.
//! A registry entry may be stale or missing. Manual input is always available.
use super::app_name;
use gpui::SharedString;
use openlogi_core::config::notification_haptics::SourceBook;
use windows::ApplicationModel::AppInfo;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

#[derive(Clone)]
pub(super) struct Source {
    pub(super) id: String,
    pub(super) name: String,
}

impl Source {
    pub(super) fn title(&self) -> SharedString {
        if self.name.is_empty() {
            self.id.clone().into()
        } else {
            self.name.clone().into()
        }
    }
    pub(super) fn matches(&self, query: &str) -> bool {
        let q = query.to_lowercase();
        self.id.to_lowercase().contains(&q) || self.title().to_lowercase().contains(&q)
    }
}

pub(super) fn choices(
    book: &SourceBook,
    selected: &str,
    mut registered: Vec<Source>,
) -> Vec<Source> {
    let mut options = book
        .groups
        .iter()
        .map(|group| Source {
            id: group.id.clone(),
            name: app_name(&group.id, book).to_string(),
        })
        .collect::<Vec<_>>();
    registered.retain(|s| !book.is_alias(&s.id, &s.name));
    for profile in book.hooks.values() {
        let id = &profile.windows_app;
        if !id.is_empty() && !options.iter().chain(&registered).any(|s| s.id == *id) {
            options.push(Source {
                id: id.clone(),
                name: id.clone(),
            });
        }
    }
    if !selected.is_empty() && !options.iter().chain(&registered).any(|s| s.id == selected) {
        options.push(Source {
            id: selected.to_owned(),
            name: String::new(),
        });
    }
    options.append(&mut registered);
    options
}

/// Run on the background executor, only when the Settings form is opened.
/// No permission prompt and no read access to the notification center.
pub(super) fn registered() -> Vec<Source> {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
    let Ok(catalog) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(KEY) else {
        return Vec::new();
    };
    let mut apps: Vec<_> = catalog
        .enum_keys()
        .flatten()
        .filter_map(|id| {
            if id.is_empty() || id.starts_with("Windows.SystemToast.") {
                return None;
            }
            let name = AppInfo::GetFromAppUserModelId(&id.as_str().into())
                .and_then(|app| app.DisplayInfo())
                .and_then(|info| info.DisplayName())
                .map_or_default(|value| value.to_string_lossy());
            Some(Source { id, name })
        })
        .collect();
    apps.sort_by_cached_key(|s| {
        if s.name.is_empty() {
            s.id.to_lowercase()
        } else {
            s.name.to_lowercase()
        }
    });
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_accepts_display_name_or_id_and_keeps_missing_apps() {
        let apps = choices(
            SourceBook::bundled(),
            "old-id",
            vec![Source {
                id: "pkg!Example".into(),
                name: "Example Chat".into(),
            }],
        );
        assert!(apps.iter().any(|app| app.id == "old-id"));
        let app = apps.last().unwrap();
        assert!(app.matches("EXAMPLE chat"));
        assert!(app.matches("PKG!"));
        assert_eq!(app.id, "pkg!Example");
        assert!(!app.matches("unknown"));
    }
}
