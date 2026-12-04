Research notes, 2026-12-05. Marks: [C] confirmed from a source the researcher opened, [U] unconfirmed. What was verified by running Ribox is in HANDOFF.md

# Ribox sidebar rail and shell: design spec research

Confirmation key: [C] = confirmed from a page I opened (see Sources). [U] = unconfirmed, drawn from general knowledge of the patterns. Apple HIG, WCAG and the APG pages returned 403 or empty, so everything attributed to them is [U].

## 1. Rail geometry and states
- Width: 64 px rail (current). Windows NavigationView LeftCompact is an icon-only pane [C], but its exact pixel width was not in the text I read [U, commonly 48]. Slack/Discord-style rails sit at about 64-72 px [U]. Keep 64.
- Item: 40 px avatar/tile, radius 12 px (rounded square). Alternative: full circle for the idle state and rounded square when active (Discord pattern [U]). Use one shape and skip the morph (cheaper).
- Hit target: full-width 64 x 52 px row (>= 44 px; WCAG 2.2 SC 2.5.8 minimum is 24 x 24 CSS px [U, page 403]).
- Spacing: 8 px side padding, 8 px gap between items, 12 px top padding, 12 px bottom.
- Active indicator: 3 x 20 px bar on the left edge, radius 0 3px 3px 0, accent colour, plus a tile with a 2 px inner ring. The bar is 8 px tall on hover for non-active items, 0 when idle [U, Slack/Discord pattern]. Use a transform/opacity transition only.
- Hover: bg overlay rgba(128,128,128,.16), no scale. Focus-visible: 2 px outline in the accent colour, 2 px offset, never removed.
- Tooltip: custom, two lines, name (600) then email/URL host (muted). Show after 500 ms hover or on focus. Absolutely positioned inside the rail webview, so it is clipped to 64 px. Use a native `title` attribute fallback or a short overlay that lives in the content webview (recommended: render the tooltip as a small second overlay only if clipping is a problem). [U on clipping workaround]
- Groups: 1 px separator, 24 px wide, between service groups or "pinned" vs "other". Optional; start with a flat list plus the "+" at the bottom.
- libadwaita: `.navigation-sidebar` gives rounded padded rows, a neutral (not accent) selected colour, no list bg [C]. That supports using a neutral selected tile fill plus an accent bar.

## 2. Two accounts of one service
- Tile = initial letter (1-2 chars) on the account colour, white text, 16-18 px/700, system font.
- Service favicon as a 16 px overlay at the bottom-right with a 2 px rail-colour ring; this is the only way to tell "Mail A" from "Mail B" at a glance, with the colour doing the account part.
- Colour ring: 2 px ring in the account colour around a neutral tile (alternative if no favicon). Pick: filled colour tile plus favicon overlay.
- Fetch favicon lazily from the page, cache on disk, fall back to the initial only. No network call from the rail itself.
- Labels under icons: no. The 64 px rail has no room; use the tooltip. Optional "expanded" 220 px mode later [U].

## 3. Unread badges
- Count pill top-right, min 16 px high, 5 px h-padding, 11 px/700 text, tabular-nums, radius 999px, 2 px ring in the rail colour. Max "99+". Dot (8 px) when the page only signals unread without a count. Muted account: grey pill (or dot only), never red.
- Colours: light bg #d93025 fg #fff (contrast ~4.9:1 [U, computed by hand, verify]); dark bg #ff6b60 fg #1a1a1a. Muted: light #6b7280/#fff, dark #8b93a1/#111.
- Placement: top-right of the tile, offset -4px/-4px so it overlaps the favicon corner (favicon is bottom-right).
- Source of count: parse `(3)` in document.title or navigator.setAppBadge; unconfirmed whether WebKitGTK supports setAppBadge [U].

## 4. Add account flow
- "+" tile at the bottom, dashed 1.5 px border, same size as an account tile.
- Dialog via `<dialog>` (native, no library): fields Name (required), URL (required, https default, validate with `new URL`), Colour (8 swatches + custom `<input type=color>`). Buttons Cancel / Add. Esc closes, focus goes to Name.
- URL field gets `placeholder="https://example.com"`; below it three generic example chips: `https://example.com/mail`, `https://example.org/chat`, `https://example.net/board` (no vendor catalog). [design choice]
- Auto-pick the next colour from the palette. Duplicate URL is allowed (same service, two accounts is the point).

## 5. Context menu and reorder
- Menu (right-click or Shift+F10/ContextMenu key): Reload, Mute notifications (toggle, check mark), Rename..., Change colour..., Remove... Remove = separator above, destructive red text, then a confirm `<dialog>` ("Remove "Name" and delete its data? This cannot be undone." Cancel / Remove, default focus on Cancel).
- Reorder: pointer-based drag (pointerdown + 4 px threshold), dragged tile follows the pointer at 0.9 opacity, a 2 px insertion line shows the drop slot, other tiles shift via transform. Cursor grab/grabbing. Keyboard alternative: Alt+Up/Down on a focused tab moves it (announce via aria-live). HTML5 DnD in WKWebView has been flaky inside Tauri webviews [U], so prefer pointer events.
- Persist order in the app config; the rail never re-renders the whole list on each move.

## 6. Keyboard
- Cmd/Ctrl+1..8 = nth account, Cmd/Ctrl+9 = last (browser/Slack convention [U]).
- Ctrl+Tab / Ctrl+Shift+Tab cycle in order (MRU order is an option; keep it simple, plain order).
- Cmd/Ctrl+K quick switcher: worth it once there are over ~6 accounts; small `<dialog>` with a filter input, up/down, Enter. Cheap (~60 lines). Ship it as phase 2.
- Shortcuts must be registered at the app/window level (Rust side or menu accelerators), because the focused web content webview eats key events. [U: the exact Tauri mechanism, e.g. menu accelerators or the global-shortcut plugin, not verified.]

## 7. Dark mode, motion, a11y
- `@media (prefers-color-scheme: dark)` swaps the tokens in one block. Set `color-scheme: light dark`.
- `@media (prefers-reduced-motion: reduce)` [C, MDN: values no-preference/reduce]: set all transition-duration to 0s and drop the tooltip delay animation.
- ARIA (WAI-ARIA APG tabs pattern [U, page 403 but standard]): container `role="tablist" aria-orientation="vertical"`; each account `role="tab" aria-selected aria-label="Name, email, 3 unread"`; roving tabindex (0 on the selected tab, -1 on the others), Up/Down/Home/End move focus. The content webview cannot be an aria-controls target (separate document), so omit aria-controls. "+" is a plain `<button>`; the context menu uses role="menu"/"menuitem".
- Visible focus ring always; badge text must not be the only unread signal (it is in aria-label).
- Hit target >= 44 px high; WCAG 2.5.8 minimum 24 px [U].

## 8. Native translucency in Tauri 2.13
- Window `effects` exist: `tauri::window::EffectsBuilder` with `effect`, `effects`, `state` (macOS), `radius` (macOS), `color` (Windows), `interactive` (macOS 27+) [C, docs.rs/tauri/2.13.0/tauri/window/struct.EffectsBuilder.html]. `WindowBuilder::effects` is desktop only, "Requires the window to be transparent", unsupported on Linux [C, WindowBuilder page]. The config-file struct page (WindowEffectsConfig) 404ed at that URL; the config key name `windowEffects` is [U] from memory (v2.tauri.app/reference/config lists WindowEffectsConfig in its TOC [C]).
- `Effect` variants [C, docs.rs/tauri/2.13.0/tauri/window/enum.Effect.html]: macOS `Sidebar` (10.11+), `UnderWindowBackground`, `HeaderView`, `Menu`, `Popover`, `WindowBackground`, `ContentBackground`, `LiquidGlassRegular`/`LiquidGlassClear` (macOS 26+); Windows `Mica`/`MicaDark`/`MicaLight`, `Tabbed*` (Windows 11 only), `Acrylic` (slow on Win10 1903+ and Win11 build 22000), `Blur` (laggy on resize on build 22621). No Linux variants.
- macOS: use `Effect::Sidebar`, state `FollowsWindowActiveState`, then the left rail webview needs `background: transparent` and the window `transparent: true`. `macOSPrivateApi` is a no-op since 2.12.1, transparency APIs are always enabled [C, v2.tauri.app/reference/config]. The window-vibrancy crate (0.8.1) offers `apply_vibrancy`, `apply_mica`, `apply_acrylic`, `apply_tabbed`; no Linux [C, docs.rs/window-vibrancy/latest]. The Tauri `effects` API is a wrapper over it [U].
- Windows: Mica is opaque, samples the wallpaper once (cheap), falls back to solid when transparency is off, Battery Saver is on, or the window is inactive; needs build >= 22000 [C, learn.microsoft.com Mica]. MS says do not apply backdrop more than once and keep all layers above transparent. A solid fallback colour is needed on Windows 10.
- Cost / risks: the rail webview must be transparent while the account webviews stay opaque (child webviews are separate views; whether the transparent rail webview composes over the vibrancy view correctly with the multiwebview feature is [U], must be spiked). WKWebView transparent background needs `drawsBackground`-style handling [U]. GPU compositing cost of vibrancy is small on macOS; Acrylic/Blur have resize jank [C]. Linux: no effect, so use a solid CSS background there.
- Recommendation: phase 2. Ship an opaque CSS rail first (identical on all OSes), then add macOS Sidebar and Windows Mica behind a feature flag after a spike. Always keep the CSS fallback tokens.
- Apple macOS 26 Liquid Glass guidance: HIG sidebars page returned no content; [U] on exact design language. `LiquidGlassRegular` exists in Tauri [C] but only on 26+.

## 9. Token list (plain CSS, system fonts)
```css
:root {
  color-scheme: light dark;
  --rail-w: 64px; --tile: 40px; --tile-r: 12px; --gap: 8px; --pad: 8px;
  --bar-w: 3px; --bar-h: 20px; --bar-h-hover: 8px;
  --badge-h: 16px; --dot: 8px; --ring: 2px;
  --dur-fast: 120ms; --dur: 180ms; --ease: cubic-bezier(.2,.8,.2,1);
  --font: system-ui, -apple-system, "Segoe UI", "Cantarell", sans-serif;
  --rail-bg: #f1f2f4; --rail-sep: rgba(0,0,0,.10);
  --hover: rgba(0,0,0,.07); --selected: rgba(0,0,0,.10);
  --fg: #1f2328; --fg-muted: #656d76; --focus: #0a64d6;
  --badge-bg: #d93025; --badge-fg: #fff; --badge-muted-bg: #6b7280;
  --danger: #c5221f;
}
@media (prefers-color-scheme: dark) { :root {
  --rail-bg: #1e1f22; --rail-sep: rgba(255,255,255,.10);
  --hover: rgba(255,255,255,.08); --selected: rgba(255,255,255,.14);
  --fg: #e6e8eb; --fg-muted: #9aa1ab; --focus: #5aa2ff;
  --badge-bg: #ff6b60; --badge-fg: #1a1a1a; --badge-muted-bg: #8b93a1;
  --danger: #ff8a80;
}}
@media (prefers-reduced-motion: reduce) { * { transition-duration: 0s !important; animation: none !important; } }
```
Account palette (8, work in both themes as tile fill with white text, each >= 4.5:1 on white text [U, verify]): #0b57d0 #137333 #b3261e #8a4b08 #7b3fb2 #00696b #a1364f #4a5568.
When using vibrancy, set `--rail-bg: transparent` and keep the hover/selected overlays.

## Recommended spec for Ribox
1. Rail 64 px, tiles 40 px / radius 12, 8 px gaps, left 3 px accent bar for active, neutral selected fill.
2. Account tile: initial on account colour + 16 px favicon overlay bottom-right; count badge top-right (99+, dot variant, grey when muted); no labels; two-line tooltip (name, email).
3. "+" dashed tile at the bottom opens a native `<dialog>` (Name, URL, colour swatches, 3 generic placeholder chips).
4. Right-click menu: Reload, Mute, Rename, Change colour, Remove (confirm dialog, default Cancel). Pointer-event drag reorder with insertion line, Alt+Up/Down keyboard reorder.
5. Shortcuts Cmd/Ctrl+1..9, Ctrl+Tab / Ctrl+Shift+Tab, Cmd/Ctrl+K switcher in phase 2; register at window/menu level.
6. a11y: vertical tablist/tab, roving tabindex, aria-label "Name, email, N unread", 2 px focus ring, 44 px rows, reduced-motion block, dark tokens via prefers-color-scheme.
7. Vibrancy/Mica: phase 2 spike, opaque CSS fallback is the default; Linux always opaque.

## Sources (opened)
- https://docs.rs/tauri/2.13.0/tauri/window/struct.EffectsBuilder.html
- https://docs.rs/tauri/2.13.0/tauri/window/enum.Effect.html
- https://docs.rs/tauri/2.13.0/tauri/window/struct.WindowBuilder.html
- https://docs.rs/window-vibrancy/latest/window_vibrancy/
- https://v2.tauri.app/reference/config/ (macOSPrivateApi note; windowEffects section not reached)
- https://learn.microsoft.com/en-us/windows/apps/design/style/mica
- https://learn.microsoft.com/en-us/windows/apps/design/controls/navigationview (LeftCompact only; no pixel widths read)
- https://gnome.pages.gitlab.gnome.org/libadwaita/doc/main/style-classes.html
- https://developer.mozilla.org/en-US/docs/Web/CSS/Reference/At-rules/@media/prefers-reduced-motion
Failed or empty (claims from them are unconfirmed): developer.apple.com HIG sidebars (no content), w3.org APG tabs (403), WCAG target-size (403), docs.rs WindowEffectsConfig (404).
Not studied (no source opened): Slack, Discord, Arc, Zen, Edge, Teams, Ferdium specifics; those patterns are from general knowledge [U].
