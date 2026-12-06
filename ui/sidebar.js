"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const PALETTE = ["#0b57d0", "#137333", "#b3261e", "#8a4b08", "#7b3fb2", "#00696b", "#a1364f", "#4a5568"];
const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const IS_MAC = navigator.userAgent.includes("Mac");
const $ = (id) => document.getElementById(id);

const list = $("accounts");
const dialog = $("dialog");
const form = $("form");
const fields = {
  title: $("dialog-title"), text: $("dialog-text"), presets: $("presets-section"), search: $("search"),
  presetList: $("presets"), name: $("name-field"), url: $("url-field"), color: $("color-field"),
  swatches: $("swatches"), error: $("error"), cancel: $("cancel"), confirm: $("confirm"),
  quiet: $("quiet-section"), quietEnabled: $("quiet-enabled"), quietStart: $("quiet-start"),
  quietEnd: $("quiet-end"), quietDays: $("quiet-days"),
};

const switcher = { section: $("switcher"), input: $("switch-search"), list: $("switch-list") };

let state = { accounts: [], active: null, focus: { on: false, label: "Focus" }, quietHours: null };
let mode = null;
let chosenColor = PALETTE[0];
let suppressClick = false;
let drag = null;
let switchIndex = 0;
let quietDays = 0;

function initials(name) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length > 1 && /^[\p{L}\p{N}]/u.test(words[1])) return (words[0][0] + words[1][0]).toUpperCase();
  return (words[0] || "?").slice(0, 1).toUpperCase();
}

function describe(account) {
  const parts = [account.name, account.host];
  if (account.unread) parts.push(account.unread === "dot" ? "unread" : `${account.unread} unread`);
  if (account.muted) parts.push("muted");
  if (account.soundMuted) parts.push("sound muted");
  if (account.focusAllowed) parts.push("allowed during Focus");
  if (account.keepAwake) parts.push("kept awake");
  if (!account.alive) parts.push("sleeping");
  return parts.join(", ");
}

function soundOffIcon() {
  const icon = document.createElement("span");
  icon.className = "sound-off";
  icon.append($("sound-off-icon").content.firstElementChild.cloneNode(true));
  return icon;
}

function tile(account) {
  const button = document.createElement("button");
  const selected = account.id === state.active;
  button.type = "button";
  button.className = "tile";
  button.setAttribute("role", "tab");
  button.setAttribute("aria-selected", String(selected));
  button.setAttribute("aria-label", describe(account));
  button.tabIndex = selected || (!state.active && account === state.accounts[0]) ? 0 : -1;
  button.title = `${account.name}\n${account.host}`;
  button.dataset.account = account.id;
  button.style.setProperty("--account", account.color);
  button.classList.toggle("sleeping", !account.alive);
  button.classList.toggle("muted", account.muted);

  const avatar = document.createElement("span");
  avatar.className = "avatar";
  avatar.textContent = initials(account.name);
  if (account.icon) {
    const icon = new Image();
    icon.className = "favicon";
    icon.alt = "";
    icon.referrerPolicy = "no-referrer";
    icon.onerror = () => icon.remove();
    icon.src = account.icon;
    avatar.append(icon);
  }
  if (account.soundMuted) avatar.append(soundOffIcon());
  button.append(avatar);

  if (account.unread) {
    const badge = document.createElement("span");
    badge.className = account.unread === "dot" ? "badge dot" : "badge";
    badge.textContent = account.unread === "dot" ? "" : account.unread > 99 ? "99+" : String(account.unread);
    badge.setAttribute("aria-hidden", "true");
    button.append(badge);
  }
  return button;
}

function render() {
  const focused = document.activeElement?.dataset?.account;
  list.replaceChildren(...state.accounts.map(tile));
  const moon = $("focus");
  moon.classList.toggle("on", Boolean(state.focus?.on));
  moon.title = state.focus?.label || "Focus";
  moon.setAttribute("aria-label", moon.title);
  if (focused) list.querySelector(`[data-account="${CSS.escape(focused)}"]`)?.focus();
  if (!state.accounts.length && !dialog.open) openDialog("add");
}

function announce(text) {
  $("status").textContent = text;
}

function showError(error) {
  announce(String(error));
  console.error(error);
}

async function refresh() {
  state = await invoke("get_state");
  render();
}

function tiles() {
  return [...list.querySelectorAll(".tile")];
}

function focusTile(index) {
  const all = tiles();
  if (!all.length) return;
  const target = all[(index + all.length) % all.length];
  all.forEach((t) => (t.tabIndex = t === target ? 0 : -1));
  target.focus();
}

async function reorder(ids) {
  const byId = new Map(state.accounts.map((a) => [a.id, a]));
  state.accounts = ids.map((id) => byId.get(id));
  render();
  try {
    await invoke("reorder_accounts", { ids });
  } catch (error) {
    showError(error);
    refresh();
  }
}

function move(id, step) {
  const ids = state.accounts.map((a) => a.id);
  const from = ids.indexOf(id);
  const to = from + step;
  if (from < 0 || to < 0 || to >= ids.length) return;
  ids.splice(to, 0, ids.splice(from, 1)[0]);
  reorder(ids).then(() => {
    list.querySelector(`[data-account="${CSS.escape(id)}"]`)?.focus();
    announce(`Moved to position ${to + 1} of ${ids.length}`);
  });
}

list.addEventListener("click", (event) => {
  const target = event.target.closest(".tile");
  if (!target || suppressClick) return;
  invoke("switch_account", { id: target.dataset.account }).catch(showError);
});

list.addEventListener("contextmenu", (event) => {
  const target = event.target.closest(".tile");
  event.preventDefault();
  if (target) invoke("account_menu", { id: target.dataset.account }).catch(showError);
});

list.addEventListener("keydown", (event) => {
  const target = event.target.closest(".tile");
  if (!target) return;
  const index = tiles().indexOf(target);
  const id = target.dataset.account;
  if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
    event.preventDefault();
    move(id, event.key === "ArrowUp" ? -1 : 1);
  } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    focusTile(index + (event.key === "ArrowDown" ? 1 : -1));
  } else if (event.key === "Home" || event.key === "End") {
    event.preventDefault();
    focusTile(event.key === "Home" ? 0 : -1);
  } else if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
    event.preventDefault();
    invoke("account_menu", { id }).catch(showError);
  }
});

document.addEventListener("keydown", (event) => {
  if (IS_MAC || dialog.open) return;
  if (event.ctrlKey && event.key.toLowerCase() === "t") {
    event.preventDefault();
    openDialog("switch");
  } else if (event.ctrlKey && event.key.toLowerCase() === "q") {
    event.preventDefault();
    invoke("quit").catch(showError);
  } else if (event.ctrlKey && /^[1-9]$/.test(event.key)) {
    event.preventDefault();
    const index = Number(event.key) - 1;
    const account = index === 8 ? state.accounts.at(-1) : state.accounts[index];
    if (account) invoke("switch_account", { id: account.id }).catch(showError);
  }
});

function endDrag(commit) {
  const current = drag;
  drag = null;
  if (!current?.active) return;
  current.tile.classList.remove("dragging");
  current.tile.style.transform = "";
  current.line.remove();
  suppressClick = true;
  setTimeout(() => (suppressClick = false), 0);
  if (!commit || current.index === undefined) return;
  const id = current.tile.dataset.account;
  const ids = state.accounts.map((a) => a.id).filter((other) => other !== id);
  ids.splice(current.index, 0, id);
  if (ids.join() !== state.accounts.map((a) => a.id).join()) reorder(ids);
}

list.addEventListener("pointerdown", (event) => {
  const target = event.target.closest(".tile");
  if (!target || event.button !== 0) return;
  drag = { tile: target, startY: event.clientY, pointerId: event.pointerId, active: false };
});

document.addEventListener("pointermove", (event) => {
  if (!drag) return;
  const dy = event.clientY - drag.startY;
  if (!drag.active) {
    if (Math.abs(dy) < 4) return;
    drag.active = true;
    drag.tile.setPointerCapture?.(drag.pointerId);
    drag.tile.classList.add("dragging");
    drag.line = document.createElement("div");
    drag.line.className = "drop-line";
    list.append(drag.line);
  }
  drag.tile.style.transform = `translateY(${dy}px)`;
  const others = tiles().filter((t) => t !== drag.tile);
  let index = others.length;
  for (let i = 0; i < others.length; i++) {
    const rect = others[i].getBoundingClientRect();
    if (event.clientY < rect.top + rect.height / 2) {
      index = i;
      break;
    }
  }
  drag.index = index;
  const listTop = list.getBoundingClientRect().top - list.scrollTop;
  const edge = index < others.length
    ? others[index].getBoundingClientRect().top
    : (others.at(-1)?.getBoundingClientRect().bottom ?? listTop);
  drag.line.style.top = `${edge - listTop - 1}px`;
});

document.addEventListener("pointerup", () => endDrag(true));
document.addEventListener("pointercancel", () => endDrag(false));
window.addEventListener("blur", () => endDrag(false));

function nextColor() {
  const used = new Set(state.accounts.map((a) => a.color));
  return PALETTE.find((c) => !used.has(c)) ?? PALETTE[state.accounts.length % PALETTE.length];
}

function uniqueName(name) {
  const names = new Set(state.accounts.map((a) => a.name));
  if (!names.has(name)) return name;
  let n = 2;
  while (names.has(`${name} ${n}`)) n++;
  return `${name} ${n}`;
}

function renderSwatches() {
  fields.swatches.replaceChildren(
    ...PALETTE.map((color) => {
      const swatch = document.createElement("button");
      swatch.type = "button";
      swatch.className = "swatch";
      swatch.style.setProperty("--swatch", color);
      swatch.setAttribute("aria-label", color);
      swatch.setAttribute("aria-pressed", String(color === chosenColor));
      swatch.onclick = () => {
        chosenColor = color;
        renderSwatches();
      };
      return swatch;
    }),
  );
  const custom = document.createElement("input");
  custom.type = "color";
  custom.className = "custom-color";
  custom.value = chosenColor;
  custom.setAttribute("aria-label", "Custom colour");
  custom.oninput = () => (chosenColor = custom.value);
  fields.swatches.append(custom);
}

function renderPresets(query = "") {
  const q = query.trim().toLowerCase();
  const groups = window.RIBOX_PRESETS.map(({ category, items }) => {
    const matches = items.filter(([name, url]) => !q || name.toLowerCase().includes(q) || url.includes(q));
    if (!matches.length) return null;
    const section = document.createElement("div");
    const heading = document.createElement("h2");
    heading.textContent = category;
    const grid = document.createElement("div");
    grid.className = "preset-grid";
    matches.forEach(([name, url], i) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "preset";
      button.setAttribute("aria-pressed", String($("url").value === url));
      const mini = document.createElement("span");
      mini.className = "mini";
      mini.style.setProperty("--swatch", PALETTE[(name.length + i) % PALETTE.length]);
      mini.textContent = initials(name);
      button.append(mini, name);
      button.onclick = () => {
        $("name").value = uniqueName(name);
        $("url").value = url;
        renderPresets(fields.search.value);
        $("name").focus();
      };
      grid.append(button);
    });
    section.append(heading, grid);
    return section;
  }).filter(Boolean);
  fields.presetList.replaceChildren(...groups);
}

fields.search.addEventListener("input", () => {
  const value = fields.search.value.trim();
  if (/^\S+\.\S+$/.test(value) && !value.includes(" ")) $("url").value = value;
  renderPresets(value);
});

// Unread accounts first when nothing is typed, then name prefix, name and host matches.
function switchMatches() {
  const q = switcher.input.value.trim().toLowerCase();
  const unread = (a) => (a.muted ? 0 : typeof a.unread === "number" ? 2 : a.unread ? 1 : 0);
  const score = (a) => {
    if (!q) return -unread(a);
    const name = a.name.toLowerCase();
    if (name.startsWith(q)) return 0;
    if (name.includes(q)) return 1;
    return a.host.toLowerCase().includes(q) ? 2 : null;
  };
  return state.accounts
    .map((account, order) => ({ account, order, score: score(account) }))
    .filter((match) => match.score !== null)
    .sort((x, y) => x.score - y.score || x.order - y.order)
    .map((match) => match.account);
}

function switchRow(account) {
  const row = document.createElement("li");
  row.className = "switch-row";
  row.setAttribute("role", "option");
  row.setAttribute("aria-label", describe(account));
  row.dataset.account = account.id;
  row.style.setProperty("--account", account.color);
  row.classList.toggle("sleeping", !account.alive);
  row.classList.toggle("muted", account.muted);
  const mini = document.createElement("span");
  mini.className = "mini";
  mini.textContent = initials(account.name);
  const text = document.createElement("span");
  text.className = "switch-name";
  const name = document.createElement("span");
  name.textContent = account.name;
  const host = document.createElement("span");
  host.className = "switch-host";
  host.textContent = account.host;
  text.append(name, host);
  row.append(mini, text);
  if (account.soundMuted) row.append(soundOffIcon());
  if (account.unread) {
    const count = document.createElement("span");
    count.className = account.unread === "dot" ? "count dot" : "count";
    count.textContent = account.unread === "dot" ? "" : account.unread > 99 ? "99+" : String(account.unread);
    row.append(count);
  }
  if (account.id === state.active || !account.alive) {
    const note = document.createElement("span");
    note.className = "note";
    note.textContent = account.id === state.active ? "Current" : "Sleeping";
    row.append(note);
  }
  return row;
}

function renderSwitcher() {
  const query = switcher.input.value.trim();
  const rows = switchMatches().map(switchRow);
  const add = document.createElement("li");
  add.className = "switch-row switch-add";
  add.setAttribute("role", "option");
  add.dataset.add = query;
  const plus = document.createElement("span");
  plus.className = "mini";
  plus.textContent = "+";
  const label = document.createElement("span");
  label.className = "switch-name";
  label.textContent = query ? `Add "${query}"…` : "Add an app…";
  add.append(plus, label);
  rows.push(add);
  switchIndex = Math.max(0, Math.min(switchIndex, rows.length - 1));
  rows.forEach((row, i) => {
    row.id = `switch-${i}`;
    row.setAttribute("aria-selected", String(i === switchIndex));
  });
  switcher.list.replaceChildren(...rows);
  switcher.input.setAttribute("aria-activedescendant", `switch-${switchIndex}`);
  rows[switchIndex].scrollIntoView({ block: "nearest" });
}

function chooseSwitch(index = switchIndex) {
  const row = switcher.list.children[index];
  if (!row) return;
  if (row.dataset.add !== undefined) {
    openDialog("add", null, row.dataset.add);
    return;
  }
  // Switch while the overlay still hides account pages, then closing it shows the new one.
  invoke("switch_account", { id: row.dataset.account })
    .then(() => dialog.close())
    .catch(showError);
}

switcher.input.addEventListener("input", () => {
  switchIndex = 0;
  renderSwitcher();
});

switcher.input.addEventListener("keydown", (event) => {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  event.preventDefault();
  const count = switcher.list.children.length;
  switchIndex = (switchIndex + (event.key === "ArrowDown" ? 1 : -1) + count) % count;
  renderSwitcher();
});

switcher.list.addEventListener("click", (event) => {
  const row = event.target.closest(".switch-row");
  if (row) chooseSwitch([...switcher.list.children].indexOf(row));
});

const toTime = (minutes) => `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;
const fromTime = (value) => {
  const [hours, minutes] = value.split(":").map(Number);
  return hours * 60 + minutes;
};

function renderDays() {
  fields.quietDays.replaceChildren(
    ...DAYS.map((day, i) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "day";
      button.textContent = day;
      const pressed = () => button.setAttribute("aria-pressed", String((quietDays & (1 << i)) !== 0));
      pressed();
      button.onclick = () => {
        quietDays ^= 1 << i;
        pressed();
      };
      return button;
    }),
  );
}

fields.quietEnabled.addEventListener("change", () => fields.quiet.classList.toggle("off", !fields.quietEnabled.checked));

async function openDialog(kind, id, detail = "") {
  const account = state.accounts.find((a) => a.id === id);
  if (kind !== "add" && kind !== "switch" && kind !== "quiet" && !account) return;
  mode = { kind, id };
  const first = !state.accounts.length;
  const show = (el, visible) => (el.hidden = !visible);
  show(switcher.section, kind === "switch");
  show($("actions"), kind !== "switch");
  show(fields.presets, kind === "add");
  show(fields.name, kind === "add" || kind === "rename");
  show(fields.url, kind === "add");
  show(fields.color, kind === "add" || kind === "color");
  show(fields.quiet, kind === "quiet");
  show(fields.cancel, !(kind === "add" && first));
  fields.cancel.textContent = kind === "mail" ? "Don't Use" : "Cancel";
  fields.error.textContent = "";
  fields.confirm.className = kind === "remove" ? "danger" : "primary";

  if (kind === "switch") {
    fields.title.textContent = "Switch account";
    fields.text.textContent = "";
    switcher.input.value = "";
    switchIndex = 0;
    renderSwitcher();
  } else if (kind === "add") {
    fields.title.textContent = first ? "Add your first app" : "Add an app";
    fields.text.textContent = "Pick a preset or paste any web address. Add the same app twice for a second account.";
    fields.confirm.textContent = "Add";
    $("name").value = "";
    $("url").value = "";
    fields.search.value = detail;
    chosenColor = nextColor();
    renderPresets(detail);
  } else if (kind === "rename") {
    fields.title.textContent = "Rename";
    fields.text.textContent = account.host;
    fields.confirm.textContent = "Save";
    $("name").value = account.name;
  } else if (kind === "color") {
    fields.title.textContent = "Change colour";
    fields.text.textContent = account.name;
    fields.confirm.textContent = "Save";
    chosenColor = account.color;
  } else if (kind === "remove") {
    fields.title.textContent = `Remove "${account.name}"?`;
    fields.text.textContent = "Its sign-in, cookies and site data are deleted. This cannot be undone.";
    fields.confirm.textContent = "Remove";
  } else if (kind === "quiet") {
    const quiet = state.quietHours ?? { enabled: false, start: 22 * 60, end: 7 * 60, days: 0x7f };
    fields.title.textContent = "Quiet hours";
    fields.text.textContent = "Focus turns on by itself at these times. Only accounts allowed during Focus can then notify you or play sound.";
    fields.confirm.textContent = "Save";
    fields.quietEnabled.checked = quiet.enabled;
    fields.quiet.classList.toggle("off", !quiet.enabled);
    fields.quietStart.value = toTime(quiet.start);
    fields.quietEnd.value = toTime(quiet.end);
    quietDays = quiet.days;
    renderDays();
  } else if (kind === "mail") {
    fields.title.textContent = `Use "${account.name}" for email links?`;
    fields.text.textContent = `Email links you click in Ribox will open a new message on ${detail}. You can change this in the account's menu.`;
    fields.confirm.textContent = "Use";
  }
  renderSwatches();

  await invoke("set_overlay", { open: true }).catch(showError);
  if (!dialog.open) dialog.showModal();
  const focusTarget = {
    switch: switcher.input, add: fields.search, rename: $("name"),
    color: fields.swatches.querySelector("[aria-pressed=true]"), remove: fields.cancel,
    quiet: fields.quietEnabled, mail: fields.confirm,
  }[kind];
  focusTarget?.focus();
}

dialog.addEventListener("cancel", (event) => {
  if (mode?.kind === "add" && !state.accounts.length) event.preventDefault();
});

// A mail question closed without Use or Don't Use drops the link that raised it.
function answerMail(answer) {
  const asked = mode;
  asked.answered = true;
  return invoke("answer_mail_links", { id: asked.id, answer }).catch((error) => {
    asked.answered = false;
    throw error;
  });
}

dialog.addEventListener("close", () => {
  if (mode?.kind === "mail" && !mode.answered) invoke("answer_mail_links", { id: mode.id, answer: null }).catch(showError);
  mode = null;
  invoke("set_overlay", { open: false }).catch(showError);
});

fields.cancel.addEventListener("click", () => {
  if (mode?.kind === "mail") answerMail(false).catch(showError);
  dialog.close();
});

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (!mode) return;
  const { kind, id } = mode;
  if (kind === "switch") {
    chooseSwitch();
    return;
  }
  fields.error.textContent = "";
  try {
    if (kind === "add") {
      const url = $("url").value.trim();
      let name = $("name").value.trim();
      if (!name && url) name = uniqueName(url.replace(/^https?:\/\//, "").split(/[/?#]/)[0]);
      await invoke("add_account", { name, url, color: chosenColor });
    } else if (kind === "rename") {
      await invoke("update_account", { id, patch: { name: $("name").value } });
    } else if (kind === "color") {
      await invoke("update_account", { id, patch: { color: chosenColor } });
    } else if (kind === "remove") {
      dialog.close();
      await invoke("remove_account", { id });
      return;
    } else if (kind === "quiet") {
      const start = fields.quietStart.value;
      const end = fields.quietEnd.value;
      if (!start || !end) throw "pick a start and an end time";
      const quiet = { enabled: fields.quietEnabled.checked, start: fromTime(start), end: fromTime(end), days: quietDays };
      await invoke("set_quiet_hours", { quiet });
    } else if (kind === "mail") {
      await answerMail(true);
    }
    dialog.close();
  } catch (error) {
    if (dialog.open) fields.error.textContent = String(error);
    else showError(error);
  }
});

$("add").addEventListener("click", () => openDialog("add"));
$("focus").addEventListener("click", () => invoke("focus_menu").catch(showError));
$("find").addEventListener("click", () => openDialog("switch"));
$("find").title = IS_MAC ? "Switch account (⌘T)" : "Switch account (Ctrl+T)";

listen("state", (event) => {
  state = event.payload;
  render();
  if (mode?.kind === "switch") renderSwitcher();
});
listen("dialog", ({ payload }) => {
  if (payload.kind === "mail") {
    // Ribox asks again in case the first question was missed.
    if (mode?.kind === "mail" && mode.id === payload.id) return;
    // A page can follow a mail link at any moment; a dialog in use keeps its input.
    if (dialog.open || !state.accounts.some((a) => a.id === payload.id)) {
      invoke("answer_mail_links", { id: payload.id, answer: null }).catch(showError);
      return;
    }
  }
  openDialog(payload.kind, payload.id, payload.host ?? "");
});
refresh().catch(showError);
