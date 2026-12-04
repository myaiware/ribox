"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const PALETTE = ["#0b57d0", "#137333", "#b3261e", "#8a4b08", "#7b3fb2", "#00696b", "#a1364f", "#4a5568"];
const IS_MAC = navigator.userAgent.includes("Mac");
const $ = (id) => document.getElementById(id);

const list = $("accounts");
const dialog = $("dialog");
const form = $("form");
const fields = {
  title: $("dialog-title"), text: $("dialog-text"), presets: $("presets-section"), search: $("search"),
  presetList: $("presets"), name: $("name-field"), url: $("url-field"), color: $("color-field"),
  swatches: $("swatches"), error: $("error"), cancel: $("cancel"), confirm: $("confirm"),
};

let state = { accounts: [], active: null };
let mode = null;
let chosenColor = PALETTE[0];
let suppressClick = false;
let drag = null;

function initials(name) {
  const words = name.trim().split(/\s+/).filter(Boolean);
  if (words.length > 1 && /^[\p{L}\p{N}]/u.test(words[1])) return (words[0][0] + words[1][0]).toUpperCase();
  return (words[0] || "?").slice(0, 1).toUpperCase();
}

function describe(account) {
  const parts = [account.name, account.host];
  if (account.unread) parts.push(account.unread === "dot" ? "unread" : `${account.unread} unread`);
  if (account.muted) parts.push("muted");
  if (!account.alive) parts.push("sleeping");
  return parts.join(", ");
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
  if (event.ctrlKey && /^[1-9]$/.test(event.key)) {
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

async function openDialog(kind, id) {
  const account = state.accounts.find((a) => a.id === id);
  if (kind !== "add" && !account) return;
  mode = { kind, id };
  const first = !state.accounts.length;
  const show = (el, visible) => (el.hidden = !visible);
  show(fields.presets, kind === "add");
  show(fields.name, kind === "add" || kind === "rename");
  show(fields.url, kind === "add");
  show(fields.color, kind === "add" || kind === "color");
  show(fields.cancel, !(kind === "add" && first));
  fields.error.textContent = "";
  fields.confirm.className = kind === "remove" ? "danger" : "primary";

  if (kind === "add") {
    fields.title.textContent = first ? "Add your first app" : "Add an app";
    fields.text.textContent = "Pick a preset or paste any web address. Add the same app twice for a second account.";
    fields.confirm.textContent = "Add";
    $("name").value = "";
    $("url").value = "";
    fields.search.value = "";
    chosenColor = nextColor();
    renderPresets();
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
  }
  renderSwatches();

  await invoke("set_overlay", { open: true }).catch(showError);
  if (!dialog.open) dialog.showModal();
  const focusTarget = { add: fields.search, rename: $("name"), color: fields.swatches.querySelector("[aria-pressed=true]"), remove: fields.cancel }[kind];
  focusTarget?.focus();
}

dialog.addEventListener("cancel", (event) => {
  if (mode?.kind === "add" && !state.accounts.length) event.preventDefault();
});

dialog.addEventListener("close", () => {
  mode = null;
  invoke("set_overlay", { open: false }).catch(showError);
});

fields.cancel.addEventListener("click", () => dialog.close());

form.addEventListener("submit", async (event) => {
  event.preventDefault();
  if (!mode) return;
  const { kind, id } = mode;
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
    }
    dialog.close();
  } catch (error) {
    if (dialog.open) fields.error.textContent = String(error);
    else showError(error);
  }
});

$("add").addEventListener("click", () => openDialog("add"));

listen("state", (event) => {
  state = event.payload;
  render();
});
listen("dialog", (event) => openDialog(event.payload.kind, event.payload.id));
refresh().catch(showError);
