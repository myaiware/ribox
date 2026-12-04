# Presets: what was checked

The preset list in `ui/presets.js` was compiled from each service's own public URL. No third-party app catalog was used and no vendor logo is bundled: a tile shows initials plus the favicon the page declares at runtime.

## Verified by running (2026-12-05)

`RIBOX_PROBE=presets cargo run --features probe` opens every preset, signed out, in one incognito WKWebView on macOS 27.2 with the Safari UA (`... Version/27.2 Safari/605.1.15`), waits 8 s and logs the final URL, the title and any "browser not supported" style text.

- All 43 presets loaded; none showed a "not supported" / "update your browser" / "use Chrome" message; `Notification` was a function on every page
- Signed-out landing pages:

| Preset | Lands on |
|---|---|
| Messenger, Facebook, Instagram, X, LinkedIn, Threads, Reddit | their own login or home page |
| Telegram (`/a/`) | "Telegram Air" web client |
| WhatsApp | "WhatsApp Web" (QR login page) |
| Zalo | `id.zalo.me/account` login |
| Discord | `discord.com/login` |
| Slack | `app.slack.com/workspace-signin` |
| Microsoft Teams, Outlook (work) | `login.microsoftonline.com` sign-in |
| Gmail (`mail.google.com/mail/u/0/`), Google Chat (`/u/0/`), Keep, Docs, YouTube Studio | Google sign-in |
| Google Calendar, Drive, Tasks | Google sign-in, through `accounts.google.com/ServiceLogin?...&continue=<app>`; their plain app URLs land on Workspace marketing pages |
| Outlook (`outlook.live.com/mail/`) | Microsoft marketing page with a Sign in button; `/mail/0/`, `/owa/?nlp=1` and `outlook.com` do the same. `login.live.com/login.srf?wa=wsignin1.0&wreply=...` shows a sign-in form but was not kept: whether `wreply` returns to Outlook needs a real sign-in |
| Yahoo Mail | `login.yahoo.com/?.done=<mail>` sign-in; plain `mail.yahoo.com` is a marketing page |
| Proton Mail, iCloud Mail, Todoist, Asana, ClickUp, Evernote, Figma, Atlassian | their sign-in page |
| TickTick, Trello, Notion, Linear | sign-in page through their `/signin` or `/login` URL; the root URLs are marketing pages |
| Microsoft To Do, ChatGPT, Claude, Gemini, Perplexity, Copilot, GitHub | their app or home page |

## Not verified

- What any service does once signed in, including Google's embedded browser check (see the morning test in `HANDOFF.md`)
- Unread title patterns and notifications per service
- Calls (WebRTC) in WKWebView, WebView2 and WebKitGTK
- Windows and Linux engines

## Task management inside Ribox

The owner asked for task management features. Proposals from the research, ranked by value for cost in a small app (not verified, nothing here needs a server):

1. Quick switcher across accounts (done, on Cmd/Ctrl+T rather than Cmd+K, which Slack, Discord, Linear, Notion and GitHub use)
2. Hibernate idle accounts: drop the webview, keep the profile (done: automatic above 5 alive, from the context menu, and "Keep Awake for Notifications" to exempt an account)
3. Unread badge per account from the page title (done)
4. One list of unread accounts (done: the switcher lists unread accounts first)
5. Mute per account (done), then a do-not-disturb schedule
6. Pin, reorder (done) and group accounts
7. Zoom and user agent per account
8. Snooze all notifications for an hour
