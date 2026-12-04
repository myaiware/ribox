#[cfg(target_os = "macos")]
const SAFARI_PLIST: &str = "/Applications/Safari.app/Contents/Info.plist";

// WKWebView's default UA has no "Version/x Safari/y" token, which some sign-in pages treat as an embedded browser.
#[cfg(target_os = "macos")]
pub fn default() -> Option<&'static str> {
    static UA: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    UA.get_or_init(|| {
        let plist = std::fs::read_to_string(SAFARI_PLIST).ok()?;
        safari_version(&plist).map(safari_user_agent)
    })
    .as_deref()
}

#[cfg(not(target_os = "macos"))]
pub fn default() -> Option<&'static str> {
    None
}

#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
fn safari_version(plist: &str) -> Option<&str> {
    let version = plist
        .split("<key>CFBundleShortVersionString</key>")
        .nth(1)?
        .split("<string>")
        .nth(1)?
        .split("</string>")
        .next()?
        .trim();
    let valid = !version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.');
    valid.then_some(version)
}

#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
fn safari_user_agent(version: &str) -> String {
    format!(
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/{version} Safari/605.1.15"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_short_version_from_info_plist() {
        let plist = "<dict>\n\t<key>CFBundleShortVersionString</key>\n\t<string>27.2</string>\n\t<key>CFBundleVersion</key>\n\t<string>21623.2.7</string>\n</dict>";
        assert_eq!(safari_version(plist), Some("27.2"));
    }

    #[test]
    fn rejects_missing_or_odd_versions() {
        assert_eq!(safari_version("<dict></dict>"), None);
        let odd = "<key>CFBundleShortVersionString</key><string>27.2 (beta)</string>";
        assert_eq!(safari_version(odd), None);
    }

    #[test]
    fn builds_safari_like_user_agent() {
        assert!(safari_user_agent("27.2").ends_with("Version/27.2 Safari/605.1.15"));
    }
}
