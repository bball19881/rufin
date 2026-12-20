// Controls: the host's keys, read for this browser's platform, answer here as in GTK,
// and the Preferences page sets them: click a row, press the keys, and it's saved.
import { api } from "./connection.js";
import { currentPosition, seek, stepVolume } from "./player.js";
import { opened, removeEntries, selection, shown } from "./library.js";
import { queueMedia } from "./drag.js";
import { openMetadata } from "./metadata.js";
import { openCommandCenter } from "./command.js";
import { openPreferences, set } from "./preferences.js";
import { selectNextSource, selectSourceAt, toggleOffline } from "./sources.js";
import { editingTracks } from "./playlist-edit.js";
import { $, closeFullscreen, icon, notice, openFullscreen, run, tr } from "./ui.js";

// An element with attributes and children, text or nodes.
function el(tag, attributes = {}, ...children) {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) node.setAttribute(name, value);
  node.append(...children.filter((child) => child !== ""));
  return node;
}

const mac = /Mac|iPhone|iPad/.test(navigator.platform);
const PRIMARY = 1, CONTROL = 2, ALT = 4, SHIFT = 8, SUPER = 16;
// GTK seeks by ten seconds with its keys.
const SEEK_MILLIS = 10000;

let view = null;
// The row listening for keys, while one does.
let listening = null;

// The page's track list, as the actions on a selection take it.
const selected = () => opened && selection.count() ? { page: opened, ranges: selection.ranges } : null;
const click = (id) => () => {
  const node = $(id);
  if (node && !node.hidden && !node.disabled) node.click();
};
const transition = (mode) => () => set("/playback/transition_mode", mode);

// What each action does here; one this controller has no part for isn't listed on its page.
const ACTIONS = {
  "play-pause": click("play-pause"),
  "next-track": click("next"),
  "previous-track": click("previous"),
  "seek-forward": () => seek(currentPosition() + SEEK_MILLIS),
  "seek-backward": () => seek(Math.max(0, currentPosition() - SEEK_MILLIS)),
  "volume-up": () => stepVolume(1),
  "volume-down": () => stepVolume(-1),
  mute: click("mute"),
  "toggle-shuffle": click("shuffle"),
  "cycle-repeat": click("repeat"),
  "toggle-favorite": click("current-favorite"),
  "toggle-auto-dj": click("auto-dj"),
  "crossfade-off": transition("Off"),
  "crossfade-fixed": transition("Fixed"),
  "crossfade-adaptive": transition("Adaptive"),
  "selection-play-next": () => selected() && queueMedia(selected(), "next"),
  "selection-play-later": () => selected() && queueMedia(selected(), "append"),
  "selection-edit-metadata": () => selected() && openMetadata(selected()),
  "selection-download": () => selected() && api("/downloads", "POST", selected()),
  "selection-remove": () => {
    const media = selected();
    if (media && shown.writable === "true" && !editingTracks() && opened.route?.PlaylistDetail) return removeEntries(opened.route.PlaylistDetail, shown.name, media);
  },
  "clear-queue": click("clear-queue"),
  "playlist-move-up": () => moveEdited("up"),
  "playlist-move-down": () => moveEdited("down"),
  "playlist-move-start": () => moveEdited("start"),
  "playlist-move-end": () => moveEdited("end"),
  "navigate-search": () => openCommandCenter(),
  "focus-search": () => {
    const search = $("search");
    if (search.closest("form")?.hidden) return;
    search.focus();
    search.select();
  },
  "go-back": click("back"),
  "go-forward": click("forward"),
  "refresh-library": click("refresh"),
  "next-source": () => selectNextSource(),
  "new-playlist": click("new-playlist"),
  "new-smart-playlist": click("new-smart-playlist"),
  "import-playlist": click("import-playlist"),
  "toggle-left-sidebar": click("sidebar-toggle"),
  "toggle-queue": click("toggle-right"),
  "toggle-fullscreen-player": () => ($("fullscreen-player").hidden ? openFullscreen() : closeFullscreen()),
  "toggle-fullscreen": click("toggle-fullscreen"),
  "toggle-private-mode": click("private-mode"),
  "toggle-offline": () => run(toggleOffline),
  preferences: () => openPreferences(),
  troubleshooting: click("open-logs"),
};

function moveEdited(to) {
  const button = document.querySelector(`#edit-bar.shown [data-move="${to}"]`);
  if (button && !button.disabled) button.click();
}

// Keys the browser keeps for itself: a page never sees them.
const browserKeeps = (modifiers, key) =>
  (modifiers === PRIMARY && ["n", "t", "w", "q", "Tab"].includes(key)) ||
  (modifiers === (PRIMARY | SHIFT) && ["n", "t", "w", "Tab"].includes(key));
const digitsKept = (modifiers) => modifiers === PRIMARY || (!mac && modifiers === ALT);

// A press as the catalog writes it, with core's names for symbols and keys.
function pressed(event) {
  let modifiers = 0;
  if (mac) {
    if (event.metaKey) modifiers |= PRIMARY;
    if (event.ctrlKey) modifiers |= CONTROL;
  } else {
    if (event.ctrlKey) modifiers |= PRIMARY;
    if (event.metaKey) modifiers |= SUPER;
  }
  if (event.altKey) modifiers |= ALT;
  if (event.shiftKey) modifiers |= SHIFT;
  let key = event.key;
  // Option on a Mac types another letter: the key is the one pressed.
  if ((key.length !== 1 || key.charCodeAt(0) > 127) && /^(Key[A-Z]|Digit\d)$/.test(event.code)) key = event.code.slice(-1);
  if (key.length === 1) {
    if (/\p{L}/u.test(key)) key = key.toLowerCase();
    else if (!/\d/.test(key)) {
      modifiers &= ~SHIFT;
      key = view.symbols.find(([symbol]) => symbol === key)?.[1] || key;
    }
  } else {
    key = view.aliases.find(([alias]) => alias === key)?.[1] || key;
    if (view.symbols.some(([, name, shifted]) => shifted && name === key)) modifiers &= ~SHIFT;
  }
  return { modifiers, key };
}

const isModifier = (key) => ["Shift", "Control", "Alt", "Meta", "AltGraph", "CapsLock", "OS", "Super", "Hyper"].includes(key);
const typing = (target) => target.closest?.("input, textarea, select, [contenteditable]:not([contenteditable=false])");

function onKey(event) {
  if (!view || event.defaultPrevented || listening || isModifier(event.key)) return;
  if (document.querySelector("dialog[open]") || $("command-center")?.hidden === false) return;
  const press = pressed(event);
  const plain = (press.modifiers & ~SHIFT) === 0;
  // Without a modifier a key is the page's only while nothing is typed into, as in GTK.
  if (plain && (typing(event.target) || event.target.closest?.("button, summary, a, [role=button]"))) return;
  const row = view.rows.find((row) => row.key === press.key && row.modifiers === press.modifiers);
  if (row && ACTIONS[row.action]) {
    event.preventDefault();
    run(async () => ACTIONS[row.action]());
    return;
  }
  // A digit with a row's modifiers picks that sidebar item or library; 0 is the tenth.
  const digits = view.digits.find((digits) => digits.modifiers === press.modifiers);
  if (digits && /^\d$/.test(press.key)) {
    const index = (Number(press.key) + 9) % 10;
    event.preventDefault();
    if (digits.row === "libraries") run(() => selectSourceAt(index));
    else document.querySelectorAll("#navigation nav a[data-route]:not([hidden])")[index]?.click();
    return;
  }
  // Type to search: a letter with nothing focused starts the page's search with it.
  if (plain && view.type_to_search && event.key.length === 1 && event.key.trim() && !typing(event.target)) {
    const search = $("search");
    if (search.closest("form")?.hidden) return;
    event.preventDefault();
    search.focus();
    search.value += event.key;
    search.dispatchEvent(new Event("input", { bubbles: true }));
  }
}

// What a double-click on a track (or a middle-click on an item) does, as Controls sets it:
// the queue mode it plays in, or none.
function trackClick(middle) {
  const choice = middle ? view?.track_middle_click : (view?.track_activation ?? "play");
  return { play: "replace", play_next: "next", play_later: "append" }[choice] || null;
}

function showView(next) {
  view = next;
  const search = view.rows.find((row) => row.action === "navigate-search");
  $("search-shortcut").replaceChildren(...keycaps(search?.caps || []));
  $("search-shortcut").hidden = !search?.caps.length;
  const names = search?.key ? [[PRIMARY, mac ? "Meta" : "Control"], [CONTROL, "Control"], [ALT, "Alt"], [SHIFT, "Shift"], [SUPER, "Meta"]]
    .filter(([bit]) => search.modifiers & bit).map(([, name]) => name).concat(search.key.length === 1 ? search.key.toUpperCase() : search.key) : [];
  if (names.length) $("command-open").setAttribute("aria-keyshortcuts", names.join("+"));
  else $("command-open").removeAttribute("aria-keyshortcuts");
  if (!$("pref-keyboard").hidden || listening) renderPage();
}

const load = () => api(`/shortcuts?mac=${mac}`).then(showView);

function keycaps(caps) {
  const nodes = [];
  caps.forEach((cap, index) => {
    if (index && !mac) nodes.push("+");
    nodes.push(el("kbd", {}, cap));
  });
  return nodes;
}

// A row's key as text, as GTK's rows show it.
const keyText = (caps) => caps.join(mac ? "" : "+");

// Rows are kept and updated, so the clear button slides as GTK's does.
function renderPage() {
  for (const host of document.querySelectorAll("[data-shortcut-group]")) {
    const rows = view.rows.filter((row) => row.group === host.dataset.shortcutGroup && ACTIONS[row.action]);
    const built = [...host.querySelectorAll(".shortcut-row")].map((node) => node.dataset.action);
    if (built.join() !== rows.map((row) => row.action).join()) {
      host.replaceChildren(...rows.map(renderRow));
      if (host.dataset.shortcutGroup === "navigation") host.append(...view.digits.map(renderDigits));
    } else if (host.dataset.shortcutGroup === "navigation") {
      host.querySelectorAll(".digit-row").forEach((node) => node.remove());
      host.append(...view.digits.map(renderDigits));
    }
    for (const row of rows) showRow(host.querySelector(`.shortcut-row[data-action="${row.action}"]`), row);
  }
}

function showRow(node, row) {
  const isListening = listening === row.action;
  const text = node.querySelector(".shortcut-text");
  text.textContent = isListening ? tr("Press keys") : row.caps.length ? keyText(row.caps) : tr("Disabled");
  text.classList.toggle("listening", isListening);
  node.querySelector(".shortcut-kept").hidden = isListening || !row.caps.length || !browserKeeps(row.modifiers, row.key);
  node.querySelector(".shortcut-clear").classList.toggle("shown", !isListening && row.caps.length > 0);
  node.querySelector(".shortcut-clear button").tabIndex = !isListening && row.caps.length ? 0 : -1;
}

function renderRow(row) {
  const clear = el("button", { type: "button", class: "icon-button", title: tr("Remove Shortcut"), "aria-label": tr("Remove Shortcut") }, icon("rufin-edit-clear-symbolic"));
  clear.addEventListener("click", (event) => {
    event.stopPropagation();
    run(() => save(row.action, null));
  });
  const node = el("div", { class: "pref-row shortcut-row", role: "button", tabindex: "0", "data-action": row.action },
    el("span", { class: "pref-label" }, el("span", {}, row.title)),
    el("span", { class: "shortcut-kept" }, tr("Browser keeps this")),
    el("span", { class: "shortcut-text" }),
    el("span", { class: "shortcut-clear" }, clear),
    icon("rufin-document-edit-symbolic"));
  node.addEventListener("click", () => listen(listening === row.action ? null : row.action));
  node.addEventListener("keydown", (event) => {
    if (!listening && event.target === node && (event.key === "Enter" || event.key === " ")) {
      event.preventDefault();
      listen(row.action);
    }
  });
  node.addEventListener("focusout", (event) => {
    if (listening === row.action && !node.contains(event.relatedTarget)) listen(null);
  });
  return node;
}

function renderDigits(digits) {
  const select = el("select", { "aria-label": digits.title },
    ...digits.choices.map((choice) => el("option", { value: choice.keys }, choice.title)));
  select.value = digits.keys;
  select.addEventListener("change", () =>
    run(async () => showView(await api("/shortcuts", "POST", { operation: "digits", row: digits.row, keys: select.value, mac }))));
  const node = el("label", { class: "pref-row digit-row" }, el("span", { class: "pref-label" }, el("span", {}, digits.title)));
  if (digitsKept(digits.modifiers)) node.append(el("span", { class: "shortcut-kept" }, tr("Browser keeps this")));
  node.append(select);
  return node;
}

function listen(action) {
  listening = action;
  renderPage();
}

async function save(action, press) {
  listening = null;
  const answer = await api("/shortcuts", "POST", { operation: "set", action, mac, ...(press || { key: null }) });
  showView(answer);
  if (answer.edit?.moved) notice(answer.edit.moved);
}

// While a row listens, the first complete press is its key; modifiers alone and the keys that
// move through the page keep it listening.
function onListeningKey(event) {
  if (!listening || !view) return;
  event.preventDefault();
  event.stopPropagation();
  if (isModifier(event.key)) return;
  const press = pressed(event);
  if (press.modifiers === 0 && press.key === "Escape") return listen(null);
  if (press.modifiers === 0 && press.key === "BackSpace") return run(() => save(listening, null));
  if ((press.modifiers & ~SHIFT) === 0 && view.moves_focus.includes(press.key)) return;
  run(() => save(listening, press));
}

function init() {
  document.addEventListener("keydown", onListeningKey, { capture: true });
  document.addEventListener("keydown", onKey);
  run(load);
}

export { init, load as loadShortcuts, renderPage as showShortcutsPage, trackClick };
