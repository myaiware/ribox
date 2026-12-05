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
- `ui/`: plain HTML/CSS/JS sidebar, no Node and no framework (`index.html`, `sidebar.css`, `sidebar.js`, `presets.js`). Dialogs need more than 64 px, so the sidebar webview grows to the full window (`set_overlay`) and the active account is hidden while one is open
- `src-tauri/src/accounts.rs`: accounts in `<app data dir>/accounts.json` (atomic write, a corrupt file is moved aside), validation of name, http(s) URL and colour
- `src-tauri/src/shell.rs`: one child webview per account, hidden when inactive, the least recently used closed above `MAX_ALIVE = 5` (shown as sleeping), favicon read from the page after load, labels `acc-<n>` per session so pages never see the account id. Accounts marked "Keep Awake for Notifications" (context menu) never sleep, do not count against the limit and load in the background at startup
- Quick switcher: Cmd+T on macOS (Accounts menu, works from any page), Ctrl+T on Windows and Linux while the sidebar has focus (they have no menu bar, so not from a page), or the search tile in the rail. Unread accounts first, then name and host matches; the last row adds an app with the typed text as the preset search. Cmd+T because browsers reserve it, so web apps leave it free (Slack, Discord, Linear, Notion and GitHub all use Cmd+K)
- Closing the window keeps Ribox running (`src-tauri/src/background.rs`), so accounts keep delivering notifications. macOS hides the window: the Dock icon brings it back, Cmd+Q quits. Windows hides it behind a tray icon: a click brings it back, the tray menu quits. Linux minimizes it, because a tray needs libayatana-appindicator and stock GNOME does not show one. On Windows and Linux, Ctrl+Q (sidebar focused) and "Quit Ribox" at the end of the account menu also quit. Verified on macOS (`RIBOX_PROBE=background`): a close request hides the window while Ribox keeps running, `show` brings it back focused, the `quit` menu id exits with code 0. Not verified: the Dock click and Cmd+Q by hand, Windows and Linux
- `src-tauri/src/commands.rs`: async commands for the sidebar (switch, add, update, reorder, reload, remove with profile deletion, native context menu, overlay)
- `src-tauri/src/profiles.rs`: deletes an account's profile, retrying for 10 s because a webview that just closed can still hold it. At startup it also deletes profiles that belong to no account, but only when `accounts.json` was read (never on a first run or after a corrupt file was moved aside). Verified on macOS: the sweep deleted the five profiles earlier probes had left and kept the account's; removing an account seconds after it woke up now deletes its profile (it failed with 3 s of retries)
- `src-tauri/src/menu.rs`: native context menu per account (reload, hibernate, mute, rename, colour, remove); on macOS an Accounts menu with Cmd+1..9, Ctrl+Tab, Ctrl+Shift+Tab, Cmd+N, Cmd+R
- `src-tauri/src/links.rs`: a new window stays in Ribox (a Tauri window on the same profile) when it has a size, is blank, or goes to a sign-in host; other links, `mailto:` and `tel:` open in the system browser; other schemes are dropped. A blank popup that then loads a normal page is handed to the browser and closed. Popups relay `window.close()` through their title, because wry has no `webViewDidClose`
- `src-tauri/src/badges.rs`: unread count from `on_document_title_changed`: a leading `(3)` or `[3]`, Gmail's `Inbox (3)`, or a leading `•`/`*` as a dot. Sidebar badge per account (grey when muted); app badge is the sum over unmuted accounts (`set_badge_label` on macOS, `set_badge_count` on Linux, a red dot `set_overlay_icon` on Windows)
- `src-tauri/src/notify.rs` and `notify.js`: a script in every frame of an account page replaces `Notification` (permission `granted`), `ServiceWorkerRegistration.showNotification` and the `notifications` permission query. Frames forward to the top frame, Ribox drains its queue every 2 s with `eval_with_callback` (newest 3 per account per poll), drops muted accounts and shows a native notification: macOS `UNUserNotificationCenter` (app bundle only, one Notification Center stack per account through `threadIdentifier`), Windows and Linux `notify-rust` (on Linux through libdbus, which tao already links, not zbus). A click switches to the account, focuses the window and fires the page's `click` handler. Without a bundle (`cargo run` on macOS) notifications are printed to stdout
- Camera and microphone: `on_permission_request` keeps the engine's default (WebKit's prompt on macOS, WebView2's on Windows, deny on Linux) and denies native notifications, which the shim replaces. Usage strings in `src-tauri/Info.plist`, entitlements in `src-tauri/Entitlements.plist`
- `src-tauri/src/probe.rs` (`--features probe`): `RIBOX_PROBE=isolation`, `flows` (scripted add, rename, reorder, remove through the real IPC; it keeps one of its two Gmail accounts to check that only the removed one loses its profile), `presets`, `popups`, `badges`, `notifications`, `switcher`, `background` (closes the window, brings it back, quits through the menu handler), `native` (inside an app bundle) or watch mode. `popups`, `badges`, `notifications` and `switcher` load the pages in `src-tauri/probe-pages`, so serve them first: `python3 -m http.server 8765 --bind 127.0.0.1 --directory src-tauri/probe-pages`
- Verified: `cargo check`, `cargo clippy -- -D warnings` and `cargo fmt --check` pass on macOS arm64 (tauri 2.13.0, wry 0.58.2, tao 0.38.0); release binary 3.9 MB (binary only, not a bundle)
- Windows and Linux: `scripts/cross-check.sh` runs `cargo clippy -- -D warnings` for both targets from macOS, with and without `probe`, and passes. Nothing was linked or run on those systems

## Step 1 results (2026-12-05, macOS 27.2 arm64, unbundled debug binary)

Verified by running `RIBOX_PROBE=isolation cargo run --features probe` (code in `src-tauri/src/probe.rs`):

- Two account webviews load the Google sign-in page side by side
- Isolation holds: `localStorage`, a JS cookie and a native cookie written in account A are invisible in account B; each account gets its own `NID` and `__Host-GAPS` cookies; on disk each account has its own `~/Library/WebKit/ribox/WebsiteDataStore/<uuid>` (folder named after the binary; where a bundled `.app` writes is not verified)
- WKWebView's default UA is `Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko)`, with no Safari token. Account webviews now send the installed Safari version instead (`... Version/27.2 Safari/605.1.15`, read from `/Applications/Safari.app/Contents/Info.plist`)
- Remote pages get `window.__TAURI_INTERNALS__` (including the webview label) and `window.__TAURI__`, but `invoke('switch_account')` from accounts.google.com is rejected: `switch_account not allowed. Plugin not found`
- In an account webview: `Notification` is a function (permission `default`), `navigator.serviceWorker` exists, `PushManager` and `navigator.setAppBadge` are undefined, `navigator.mediaDevices.getUserMedia` exists

Not verified: a real sign-in, so whether Google blocks it ("This browser or app may not be secure") is still open. To check, with the owner's two accounts:

1. `cd src-tauri && cargo run --features probe` (watch mode: every 10 s it logs each account's URL, title with emails masked, and short hashes of the `SID` cookies, never values)
2. Add Gmail twice from the presets (the + tile, or Cmd+N), then sign into account 1 in the first tile and account 2 in the second
3. Pass: both reach Gmail and the log shows two different `SID#...` hashes. If Google blocks, rerun with `RIBOX_UA='<another UA>'` and note which UA worked

## Popups and links (verified 2026-12-05, macOS, `RIBOX_PROBE=popups`)

- A sized `window.open` opens a Ribox popup window that shares the account's cookies and `window.opener`; its `window.close()` closes it
- Blank popup then a normal URL, `target=_blank`, unsized `window.open` and `mailto:` go to the system browser; the page stays where it was
- WKWebView keeps its popup blocker (a user gesture is needed). The probe turns `javaScriptCanOpenWindowsAutomatically` on for its own run only, through `with_webview`
- Not verified: Windows and Linux popups, a real OAuth sign-in through a popup

## Unread badges (verified 2026-12-05, macOS, `RIBOX_PROBE=badges`)

- `on_document_title_changed` fires for account webviews; titles `(3) Test`, `• Test`, `(120) Test` give sidebar unread 3, dot, 120 and a dock label `3`, `•`, `99+` (read back from `NSApp.dockTile.badgeLabel`)
- A muted account keeps its sidebar count but leaves the dock badge; removing the account clears it
- Not verified: real titles of Gmail, WhatsApp, Messenger and the others once signed in; Linux and Windows badges

## Notifications (verified 2026-12-05, macOS, `RIBOX_PROBE=notifications`)

- In an account page: `Notification.permission` is `granted` and `navigator.permissions.query({name: 'notifications'})` resolves `granted`
- Delivered with the account name: `new Notification` in the top frame, in a cross-origin frame (localhost inside 127.0.0.1), and `registration.showNotification` on a real service worker registration
- A hidden account (`visibilityState` hidden) still delivers: a 60 s timer fired 188 ms late and reached Ribox 98 ms later. With the window minimized: 132 ms late, 1.3 s later. The screen was locked during the run
- Ten notifications at once: the newest three are shown. A muted account: drained and dropped
- Click (the click handler called directly, not a real OS click): the account becomes active, the page's `onclick` runs, a frame's notification gets its click back, an account put to sleep wakes up
- A debug build registers the macOS delegate class, so objc2 checked its selectors against `UNUserNotificationCenterDelegate`
- Outside an app bundle `UNUserNotificationCenter.current()` aborts with `bundleProxyForCurrentProcess is nil` (checked with a Swift test), hence the bundle check
- In a hand-made `Ribox.app` (ad hoc signed, started with `open`, `RIBOX_PROBE=native`): the center loads, but `requestAuthorization` answers "Notifications are not allowed for this application" without a prompt and the status stays "not determined". To check with a signed build in `/Applications`, screen unlocked
- The bundled app keeps profiles in `~/Library/WebKit/io.github.myaiware.ribox/WebsiteDataStore/<uuid>`, `cargo run` in `~/Library/WebKit/ribox/...`: sign-ins do not carry over between the two
- `cargo build` embeds `src-tauri/Info.plist` into the binary (`launchctl plist __TEXT,__info_plist target/debug/ribox` shows the usage strings) and adds no `CFBundleIdentifier`, so dev profiles stay where they are
- Not verified: `getUserMedia` stayed pending and the permission handler was never called (screen locked, WebKit may wait for a visible page); real notifications from signed-in services; native delivery and clicks on any OS; Windows and Linux
- Not supported: notifications raised inside a service worker (push), which init scripts cannot reach; accounts asleep (above 5 alive) get none

## Switcher and keep awake (verified 2026-12-05, macOS, `RIBOX_PROBE=switcher`)

- The switcher opens over the full window, lists the account with 3 unread first, filters `gam` to "Gamma Mail" plus `Add "gam"…`, moves with the arrow keys, and Enter on the add row opens the add dialog with `gam` in the preset search
- Enter on a match switches to it and closes the overlay (sidebar back to 64 px)
- Keep awake, set through the real menu handler: after visiting six more accounts the kept account is still loaded while the oldest others sleep (five stay loaded besides it). Turning it on for a sleeping account loads it in the background, hidden, at the content position, without switching to it
- Not verified: the Cmd+T accelerator and the context menu by hand (the screen was locked), Windows and Linux

## Windows and Linux from macOS (checked 2026-12-05)

- `scripts/cross-check.sh` lints `x86_64-pc-windows-msvc` and `x86_64-unknown-linux-gnu`. tauri-build compiles a Windows resource file, so a stub `windres` (through `RC`) answers; the GTK, WebKitGTK, libsoup and D-Bus libraries are stub `.pc` files. It checks Ribox against the real crate APIs, not against the system libraries
- tauri-build on Windows needs `src-tauri/icons/icon.ico` (the app icon resource, also the window and tray icon there)
- Docker (OrbStack) did not answer: `docker version` timed out while `orb status` said Running. It was left alone because other projects use it, so the real Linux build is the CI job (item 8)
- notify-rust on Linux uses its `d` feature (libdbus, already linked by tao) instead of zbus: 12 fewer crates (250 to 238)
- Windows toasts: the page's title, the account name as the second line, the system sound unless the page asked for `silent` (a toast is silent unless a sound is named). Linux: `account: title` as the summary, the `suppress-sound` hint for `silent`

## App icon (2026-12-05)

- Sources, paths only and no fonts: `src-tauri/icons/app-icon.svg` (Windows, Linux and every PNG: a 944 px tile on the 1024 canvas) and `src-tauri/icons/app-icon-macos.svg` (Apple's grid: an 824 px tile at 100 px with a soft shadow)
- To regenerate: run `npx @tauri-apps/cli@2.13.0 icon src-tauri/icons/app-icon.svg -o <tmp>` and copy `32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.png` and `icon.ico`; run it again on `app-icon-macos.svg` and copy only `icon.icns`. The Android, iOS and Store logos it also writes have no target here
- The first PNG in `bundle.icon` becomes the Linux window icon, embedded as raw RGBA (tauri-codegen 2.8.0): 128 px (64 KiB) rather than 32 px, for HiDPI screens. Windows takes its window and tray icon from the `.ico` resource (largest entry)
- Verified on macOS 27.2 with the Dark icon style (`AppleIconAppearanceTheme = RegularDark`): `NSWorkspace` draws the bundled `Ribox.app` icon as designed, teal tile included, inside the system's squircle. Test icons with a flat mid teal tile came back on a black tile there, so keep the tile dark. The Default, Clear and Tinted styles were not tried (system settings)
- Not done: an Icon Composer icon with its own dark and tinted variants; whether Tauri's bundler can ship one was not checked

## CI and releases (written 2026-12-05, never run on GitHub)

- `.github/workflows/ci.yml`, on pushes to `main`, pull requests and by hand: `cargo fmt --check` (Linux only, formatting does not depend on the platform), clippy with and without `probe` (`-D warnings`, `--locked`) and `cargo test` on `macos-latest`, `windows-latest` and `ubuntu-22.04`
- `.github/workflows/release.yml`: a tag `v<version>` (it must match `version` in `src-tauri/tauri.conf.json`) creates one draft GitHub release and uploads the installers to it; a manual run keeps them as workflow artifacts instead. Builds: macOS Apple Silicon and Intel (`.dmg`, both on `macos-latest`), Windows x64 (`.msi` and NSIS `.exe`), Linux x64 on `ubuntu-22.04` (`.deb`, `.rpm`, `.AppImage`). To release: bump the version, tag, push the tag, then publish the draft
- The draft is created once before the builds: given only a tag, each tauri-action job lists releases and creates a draft when it finds none, so jobs finishing together could make two
- Tauri CLI pinned to 2.13.0 (without a `package.json` tauri-action installs the newest 2.x). Unsigned: macOS bundles are signed ad hoc (`signingIdentity: "-"`), so macOS asks once to allow the app; Windows shows SmartScreen. Developer ID signing, notarization and Windows signing are the owner's: the bundler reads `APPLE_CERTIFICATE` and `APPLE_CERTIFICATE_PASSWORD` for the certificate, and `APPLE_ID`, `APPLE_PASSWORD` and `APPLE_TEAM_ID` (or an App Store Connect API key) for notarization, so they go from secrets into the tauri-action step's `env`
- Built locally on macOS 27.2 arm64 with the same CLI (`CI=true npx @tauri-apps/cli@2.13.0 build --target <target>` from the repo root): Apple Silicon `Ribox.app` 4.13 MiB and `.dmg` 1.74 MiB, Intel 4.73 MiB and 1.96 MiB. Both pass `codesign --verify --deep --strict` (ad hoc, hardened runtime, camera and microphone entitlements) and `hdiutil verify`; Gatekeeper (`spctl`) rejects them, as expected without notarization. The Apple Silicon app starts; the Intel one was not run (no Rosetta here)
- Action versions and inputs were read from each action's `action.yml` and tauri-action's source (checkout v7, setup-node v7, rust-cache v2, rust-toolchain, tauri-action v1), the Linux packages from the Tauri docs. `actionlint` 1.7.12 (with shellcheck) reports no errors. Not verified: any run on GitHub, which needs a push

## Facts checked in the tauri 2.13.0 docs and source

- No `notify-rust` (nor `tauri-plugin-notification`, which uses it) on macOS: mac-notification-sys 0.6.15 swaps `-[NSBundle bundleIdentifier]` for the main bundle in the whole process (`com.apple.Terminal` by default), and WebKit names the profile folder after that identifier (see above). The plugin also injects its own `window.Notification` into every webview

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

## Plan from 2026-12-04 (done overnight, see the checklist)

1. Two Google accounts: isolation verified, the real sign-in is still open (first step below)
2. Persist accounts: done with a JSON file instead of `rusqlite`, and no `keyring` (see the decisions)
3. Popups and `target=_blank`: done
4. Unread badges: done from page titles, without exposing IPC to pages
5. `Notification`, camera and microphone: done on macOS, see "Notifications"
6. Sidebar: done
7. CI: written, never run

## Next steps

1. The Google sign-in test in "Step 1 results": it decides whether Gmail works in Ribox at all
2. A signed bundle in `/Applications` (the owner's Developer ID): native notifications and a real click, Cmd+T and the context menu by hand, and a camera or microphone prompt with the screen unlocked
3. Push `feat/overnight` (nothing was pushed) so CI runs the first real Windows and Linux builds, then run `release.yml` by hand (or push a tag) and try the installers there: isolation (on Linux through `data_directory`), popups, badges, notifications and their clicks, the tray on Windows
4. An Icon Composer icon for macOS 26 and later, if Tauri's bundler learns to ship one (see "App icon")
5. Developer ID signing and notarization for macOS, code signing for Windows, which are the owner's
6. The task management list in `docs/research/presets.md`: a do-not-disturb schedule, groups, zoom and user agent per account, snooze

## Overnight checklist (2026-12-05)

The owner asked for the remaining steps to run unattended, with every open question defaulted to the best recommendation. One local commit per item on `feat/overnight`, nothing pushed.

- [x] 1. Step 1 checks above, Safari UA on macOS, probe behind `--features probe`
- [x] 2. Bundle identifier (webview labels move to item 3, which rewrites that code)
- [x] 3. Persist accounts (next step 2) and the sidebar (next step 6), styled from `docs/research/ui.md`
- [x] 3b. Presets the owner asked for (messaging, tasks, mail, ...): check each URL in WKWebView, notes in `docs/research/presets.md`
- [x] 3c. Task management helpers from that research that fit a small app (quick switcher first)
- [x] 4. Popups and links (next step 3)
- [x] 5. Unread badges (next step 4)
- [x] 6. Notifications per account, camera and microphone (next step 5), from `docs/research/notifications.md`
- [x] 6b. Delete profiles a failed removal left behind (seen in the notifications probe: removing an account seconds after it woke up still failed after 3 s of retries)
- [x] 7. Linux build in Docker, Windows `cargo check`: both linted from macOS instead (Docker did not answer), the Linux build moves to CI
- [x] 8. CI workflow (next step 7), checked with actionlint
- [x] 9. Fold the decisions below into this file, final report

## Decisions taken overnight (owner to confirm)

- Git identity: `ifyoulike94@gmail.com` in the local repo config (owner's choice)
- Account webviews on macOS send a Safari user agent built from the installed Safari version
- Accounts live in one JSON file, not `rusqlite`: a few dozen rows need no database, and it adds no binary size. Revisit if history or search arrives
- No `keyring` yet: Ribox stores no secret; sessions stay in each webview profile
- Presets are a list compiled from each service's own URL (no third-party catalog, no bundled logos); the tile shows initials and the favicon the page declares
- Bundle identifier `io.github.myaiware.ribox`: reverse DNS of a namespace the owner controls (the GitHub org), the form Flathub accepts without a domain. Switch to `com.myaiware.ribox` only if `myaiware.com` is the owner's, and only before the first release, because it names the data folders
- Platforms: macOS first (everything above was run there), then Windows, then Linux as best effort. Linux has no `profile_identifier`, so each account gets its own `data_directory` (never run), and camera and microphone are denied there (wry's default, read in its source)
- Notifications: own backends instead of `tauri-plugin-notification`, which replaces `window.Notification` in every webview and, on macOS, changes the bundle identifier that names WebKit's profile folders. Native notifications on macOS need a signed app bundle
- Ribox reads pages from outside (title changes, `eval_with_callback` every 2 s) and grants no `remote` capability, so a web page can call no command
- At most 5 accounts stay loaded, the others sleep and get no notifications. "Keep Awake for Notifications" exempts an account and costs one webview's memory
- "Task management" was read as task app presets plus helpers for a small app (switcher, sleep and keep awake, unread first, mute); the ranked list is in `docs/research/presets.md`. Not built: a "Task Manager" showing memory or CPU per account, the other reading of the request
- Linux in CI rather than Docker: OrbStack did not answer and was not restarted, because other projects use it
- Installers come from `release.yml` only (a tag gives a draft release, a manual run gives artifacts), unsigned, macOS signed ad hoc; Linux and Windows x64 only, no arm64 builds for them
- Closing the window hides Ribox on macOS and Windows (tray icon on Windows only) and minimizes it on Linux
- App icon: a cream lowercase r whose arm ends in an orange dot (an account or an unread badge) on a deep teal tile, picked from three concepts (a sidebar window, this monogram, separate tiles); see "App icon"
