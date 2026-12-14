//! Windows display names and AppUserModelIDs. A few optional source groups
//! retain the aliases of the original presets. All other names match exactly.

/// Common web browsers.
pub const BROWSERS: &str = "@browsers";
/// WeCom display names and Windows application IDs.
pub const WECOM: &str = "@wecom";
/// WeChat display names and Windows application IDs.
pub const WECHAT: &str = "@wechat";
/// Both Outlook clients.
pub const OUTLOOK: &str = "@outlook";

/// The lifecycle bridge and the toast listener must never claim the same event.
#[must_use]
pub fn is_codex(id: &str, name: &str) -> bool {
    let id = id.trim().to_ascii_lowercase();
    let name = name.trim().to_ascii_lowercase();
    let keys = ["codex", "openai.codex", "chatgpt", "openai.chatgpt"];
    keys.contains(&id.as_str())
        || keys.contains(&name.as_str())
        || id.starts_with("openai.codex_")
        || id.starts_with("openai.chatgpt_")
}

/// Match a single registered identity, or a preset group. A title or a
/// substring of another application's name can never authorize a source.
#[must_use]
pub fn matches_app(app: &str, id: &str, name: &str) -> bool {
    let app = app.trim();
    if app.is_empty() {
        return false;
    }
    let id = id.trim().to_lowercase();
    let name = name.trim().to_lowercase();
    let any = |values: &[&str]| values.contains(&id.as_str()) || values.contains(&name.as_str());
    match app {
        WECOM => {
            any(&[
                "企业微信",
                "企業微信",
                "wecom",
                "wxwork",
                "wechat work",
                "com.tencent.wxwork",
            ]) || id.ends_with(r"\wxwork\wxwork.exe")
                || id.starts_with("tencent.wxwork")
        }
        WECHAT => {
            any(&["微信", "wechat", "weixin", "com.tencent.wechat"])
                || id.starts_with("tencent.wechat")
        }
        OUTLOOK => {
            any(&[
                "outlook",
                "outlook (classic)",
                "outlook (new)",
                "microsoft outlook",
                "microsoft.office.outlook.exe.15",
            ]) || id.starts_with("microsoft.outlookforwindows_")
        }
        BROWSERS => {
            any(&[
                "chrome",
                "google chrome",
                "msedge",
                "microsoft edge",
                "firefox",
                "mozilla firefox",
                "brave",
                "brave browser",
                "vivaldi",
                "opera",
                "opera gx",
                "arc",
                "zen browser",
            ]) || id.starts_with("microsoft.microsoftedge_")
                || id.starts_with("mozillafirefox_")
        }
        _ => any(&[&app.to_lowercase()]),
    }
}
