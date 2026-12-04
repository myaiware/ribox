# Handoff

Start of the port, from a session on 2026-12-04. Read this first, then delete or fold it into `AGENTS.md` once the decisions below are settled.

## Goal

A desktop app with Singlebox-like features (many web apps and accounts in one window), written in Rust, for macOS, Windows and Linux, as light and fast as possible.

## Ground rules

- Clean room: Singlebox (WebCatalog Ltd) is closed source. Never extract, read or port its `app.asar`, and never reuse its name, icons or service catalog
- The only legal reference is [webcatalog/neutron](https://github.com/webcatalog/neutron) (MPL 2.0, archived 2022). A file derived from it stays MPL 2.0
- rust-anything cannot port this app: its whole-app flow covers CLIs, HTTP servers and libraries, UI units stay `keep`, and there is no source to record. Use it only if a pure logic unit ever needs porting

## Current state

- Stack: Tauri `=2.13.0` (pinned: `unstable` APIs are outside semver, `tauri 3.0.0-alpha` exists on crates.io), system webviews (WKWebView, WebView2, WebKitGTK)
- `ui/index.html`: plain HTML sidebar, no Node, calls `switch_account` through `window.__TAURI__.core.invoke`
- `src-tauri/src/lib.rs`: one main window, a sidebar child webview, one child webview per account (`Window::add_child`), hidden when inactive, the least recently used closed above `MAX_ALIVE = 5`, relayout on resize
- Verified: `cargo check`, `cargo clippy -- -D warnings` and `cargo fmt --check` pass on macOS arm64 (tauri 2.13.0, wry 0.58.2, tao 0.38.0); release binary 3.9 MB (binary only, not a bundle)
- Not verified: the app has never been run; the Linux and Windows `cfg` branches were never compiled; account isolation was never tested at runtime

## Facts checked in the tauri 2.13.0 docs and source

- `WebviewBuilder::profile_identifier([u8; 16])` isolates cookies, storage and cache. macOS and iOS: `WKWebsiteDataStore`, macOS 14+ only. Windows: WebView2 profile, runtime 101+. Linux and Android: unsupported
- `data_store_identifier` is deprecated since 2.13.0 in favour of `profile_identifier`; `AppHandle::fetch_profile_identifiers` and `remove_profile` manage profiles
- `data_directory(PathBuf)` has no platform notes; it is the Linux path to isolation here, untested
- `WebviewBuilder` and `Window::add_child` need the `unstable` feature, desktop only
- Creating a window or webview deadlocks on Windows in a synchronous command or event handler (wry#583): use `async` commands
- `initialization_script` runs in the main frame only, except on Windows where it also runs in subframes
- `background_throttling`: macOS 14+ only
- Badges: `Window::set_badge_count(Option<i64>)` (unsupported on Windows), `set_overlay_icon` (Windows only), `set_badge_label` (macOS only)
- `Webview`: `hide`, `show`, `close`, `set_position`, `set_size`, `set_bounds`, `set_zoom`, `reparent`
- `bundle.macOS.minimumSystemVersion` is set to `14.0` because isolation needs it

## Next steps

1. Run the app (`cd src-tauri && cargo run`) and sign into two Google accounts in two child webviews: checks isolation and whether Google blocks sign-in in an embedded webview (`user_agent` is the lever)
2. Persist accounts: `rusqlite` with `bundled`, secrets in `keyring`
3. Popups and `target=_blank`: `on_new_window`, OAuth popups on the same profile, other links to the system browser
4. Unread badges from an init script, then the badge APIs above; exposing IPC to remote pages (`remote` capability) is unverified and widens the attack surface
5. Check `Notification`, camera and microphone in each system webview; macOS usage strings go in `bundle.macOS.infoPlist`
6. Sidebar: add, remove and reorder accounts, favicons
7. CI: `tauri-apps/tauri-action` on macOS, Windows and Ubuntu; signing and notarization are the owner's

## Open questions for the owner

- Git identity for this repo: the GitHub commits use a personal address, the local default is the work email
- Bundle identifier: `com.myaiware.ribox` is a placeholder; it fixes the data folder, so settle it before the first release
- Platform priority, and whether WebKitGTK limits on Linux (WebRTC apps) are acceptable
