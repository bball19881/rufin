// Integrations, as GTK's page: the list of services beside the open one's page on wide
// windows; narrow windows open each page from the list, with Back.
import { api, browserHeaders } from "./connection.js";
import { openPluginPage } from "./plugins.js";
import { listRows, openPreferences, set } from "./preferences.js";
import { chooseFolder, connectionKind, openSource } from "./sources.js";
import { $, el, icon, run, tr } from "./ui.js";

let values = {};
let providers = {};
let scrobbling = null;
let folders = [];
let folderStatus = {};
// The drive plugins, which get Remote folders pages beside WebDAV and SMB.
let drives = [];
let savedRelay = null;
let selected = "lastfm";
// The server whose page is open.
let server = null;

const page = (id) => document.querySelector(`[data-integration-page="${id}"]`);
const hero = (id) => page(id).querySelector(".integration-hero");
const narrow = () => getComputedStyle(document.querySelector(".integrations")).getPropertyValue("--narrow").trim() === "1";

function integrationOpen() {
  return $("preferences-dialog").classList.contains("integration-open");
}

function closeIntegration() {
  if (!integrationOpen()) return;
  $("preferences-dialog").classList.remove("integration-open");
  $("preferences-page-title").textContent = tr("Integrations");
}

function rowOf(id) {
  return document.querySelector(`.integration-row[data-integration="${CSS.escape(id)}"]`);
}

function open(id) {
  selected = id;
  server = scrobbling?.servers.find((item) => item.id === id) || null;
  const shownPage = server ? "server" : id;
  for (const node of document.querySelectorAll("[data-integration-page]")) node.hidden = node.dataset.integrationPage !== shownPage;
  for (const row of document.querySelectorAll(".integration-row"))
    row.setAttribute("aria-current", String(row.dataset.integration === id));
  if (server) showServer();
  if (narrow()) {
    $("preferences-dialog").classList.add("integration-open");
    $("preferences-page-title").textContent = rowOf(id).querySelector(".pref-label > span").textContent;
  }
}

// A service's row, in the list and in the first run's dialog.
function showRow(id, status, active) {
  for (const row of document.querySelectorAll(`[data-integration="${CSS.escape(id)}"]`)) {
    row.querySelector("[data-integration-status]").textContent = status;
    row.querySelector(".integration-active").hidden = !active;
  }
}

const accountStatus = (connected, username) =>
  !connected ? tr("Not connected") : username.trim() ? username.trim() : tr("Connected");
const connectionSubtitle = (connected, username) =>
  !connected ? tr("Not connected") : username.trim() ? tr("Connected as {username}", { username: username.trim() }) : tr("Connected");
const protocolTitle = (protocol) => (protocol === "audioscrobbler" ? tr("Audioscrobbler API") : tr("ListenBrainz API"));

// An account's hero: Connect is the primary action until it is connected.
function showAccount(node, connected, status) {
  const action = node.querySelector("[data-hero-action]");
  if (action.disabled) return;
  node.querySelector("[data-hero-status]").textContent = status;
  action.textContent = connected ? tr("Reconnect") : tr("Connect");
  action.classList.toggle("primary", !connected);
}

function showSwitches(container, account) {
  for (const input of container.querySelectorAll("[data-scrobbling-switch]"))
    input.checked = input.dataset.scrobblingSwitch === "enabled" ? account.enabled : account.now_playing;
}

// Every row's status and the pages that read saved state.
function showStatus() {
  if (scrobbling) {
    for (const id of ["lastfm", "listenbrainz", "librefm"]) {
      const account = scrobbling[id];
      showAccount(hero(id), account.connected, connectionSubtitle(account.connected, account.username));
      showRow(id, accountStatus(account.connected, account.username), account.connected && account.enabled);
      showSwitches(page(id), account);
      page(id).querySelector("[data-disconnect]").hidden = !account.saved;
    }
    showServers();
    showPluginScrobblers();
  }
  showRow("add_server", tr("ListenBrainz or Audioscrobbler API"), false);
  const metadata = values["/external_metadata_enabled"] !== false;
  showRow("metadata", metadata ? tr("Covers, artist images, tags") : tr("Off"), metadata);
  const lyrics = values["/external_lyrics_enabled"] !== false;
  const lyricsProviders = (values["/external_lyrics_providers"] || [])
    .map((key) => providers["/external_lyrics_providers"]?.find((provider) => provider.key === key)?.title)
    .filter(Boolean);
  showRow("lyrics", lyrics ? lyricsProviders.join(", ") : tr("Off"), lyrics);
  const presence = values["/discord_presence_enabled"] === true;
  showRow("discord", presence ? tr("Rich Presence on") : tr("Off"), presence);
  const links = values["/external_site_links/enabled"] !== false;
  const services = [["/external_site_links/lastfm", "Last.fm"], ["/external_site_links/musicbrainz", "MusicBrainz"], ["/external_site_links/server", tr("Server")]]
    .filter(([path]) => values[path]).map(([, name]) => name);
  showRow("links", links ? services.join(", ") : tr("Off"), links);
  showNowPlayingFiles();
  for (const kind of ["webdav", "smb"])
    showRow(kind, folderStatus[kind] || "", folders.some((item) => item.kind === kind));
  for (const entry of driveKinds())
    showRow(entry.kind, folderStatus.drives?.[entry.plugin] || "", folders.some((item) => connectionKind(item) === entry.kind));
}

// Now playing files, as GTK's page: the folder, one row a text file and the cover's name.
function showNowPlayingFiles() {
  const enabled = values["/now_playing_files/enabled"] === true;
  const folder = values["/now_playing_files/folder"] || "";
  showRow("now_playing_files", !enabled ? tr("Off") : folder || tr("Choose a folder"), enabled);
  $("now-playing-folder").textContent = folder || tr("None chosen");
  const name = $("now-playing-cover-name");
  if (document.activeElement !== name) name.value = values["/now_playing_files/cover_name"] || "";
  const texts = values["/now_playing_files/texts"] || [];
  $("now-playing-texts").replaceChildren(...texts.map((text, index) => {
    const row = el("div", "pref-row");
    const label = el("span", "pref-label");
    label.append(el("span", "", text.name), el("small", "", text.template));
    row.append(label);
    for (const [name, title, action] of [
      ["rufin-document-edit-symbolic", tr("Edit"), () => editText(index)],
      ["rufin-user-trash-symbolic", tr("Remove"), () => set("/now_playing_files/texts", texts.filter((_, at) => at !== index))],
    ]) {
      const button = el("button", "icon-button");
      button.type = "button";
      button.title = title;
      button.setAttribute("aria-label", `${title}: ${text.name}`);
      button.append(icon(name));
      button.addEventListener("click", action);
      row.append(button);
    }
    return row;
  }));
}

// The text file being edited in its dialog: its index, or null for a new one.
let editing = null;

// What the template holds for what plays now, and the fields to insert the first time.
async function previewText() {
  const answer = await api("/now-playing-files", "POST", { template: $("now-playing-text-template").value });
  const fields = $("now-playing-text-fields");
  if (!fields.childElementCount)
    fields.replaceChildren(...answer.fields.map(({ field, title }) => {
      const button = el("button", "", title);
      button.type = "button";
      button.addEventListener("click", () => {
        const input = $("now-playing-text-template");
        const at = input.selectionStart ?? input.value.length;
        input.setRangeText(`{${field}}`, at, input.selectionEnd ?? at, "end");
        input.focus();
        run(previewText);
      });
      return button;
    }));
  const preview = $("now-playing-text-preview");
  preview.classList.toggle("empty", answer.text == null);
  preview.textContent = answer.text ?? tr("Nothing plays now");
}

function editText(index) {
  editing = index;
  const text = index == null ? { name: "", template: "" } : values["/now_playing_files/texts"][index];
  $("now-playing-text-name").value = text.name;
  $("now-playing-text-template").value = text.template;
  $("now-playing-text-dialog").showModal();
  $("now-playing-text-name").focus();
  run(previewText);
}

function initNowPlayingFiles() {
  $("now-playing-folder-choose").addEventListener("click", () =>
    chooseFolder(values["/now_playing_files/folder"], (path) => set("/now_playing_files/folder", path)));
  $("now-playing-add-text").addEventListener("click", () => editText(null));
  const name = $("now-playing-cover-name");
  name.addEventListener("change", () => {
    if (name.value.trim()) set("/now_playing_files/cover_name", name.value.trim());
    else name.value = values["/now_playing_files/cover_name"] || "";
  });
  $("now-playing-text-template").addEventListener("input", () => run(previewText));
  $("now-playing-text-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const text = { name: $("now-playing-text-name").value.trim(), template: $("now-playing-text-template").value };
    if (!text.name) return;
    const texts = [...(values["/now_playing_files/texts"] || [])];
    if (editing == null) texts.push(text);
    else texts[editing] = text;
    $("now-playing-text-dialog").close();
    set("/now_playing_files/texts", texts);
  });
}

// One row per scrobbler a plugin adds, before Add server. It opens the plugin's own page,
// where its settings and its switch are.
function showPluginScrobblers() {
  const list = $("integrations-scrobbling");
  const plugins = scrobbling.plugins;
  for (const row of list.querySelectorAll("[data-plugin]")) if (!plugins.some((item) => item.id === row.dataset.integration)) row.remove();
  for (const item of plugins) {
    let row = rowOf(item.id);
    if (!row) {
      row = rowOf("add_server").cloneNode(true);
      row.dataset.integration = item.id;
      row.dataset.plugin = "";
      row.addEventListener("click", () => run(() => openPluginPage(item.id)));
      list.insertBefore(row, rowOf("add_server"));
    }
    row.querySelector(".pref-label > span").textContent = item.name;
    showRow(item.id, item.status, item.sending);
  }
}

// One row per added server, before Add server.
function showServers() {
  const list = $("integrations-scrobbling");
  for (const row of list.querySelectorAll("[data-server]")) if (!scrobbling.servers.some((item) => item.id === row.dataset.integration)) row.remove();
  for (const item of scrobbling.servers) {
    let row = rowOf(item.id);
    if (!row) {
      row = rowOf("add_server").cloneNode(true);
      row.dataset.integration = item.id;
      row.dataset.server = "";
      row.addEventListener("click", () => open(item.id));
      list.insertBefore(row, rowOf("add_server"));
    }
    row.querySelector(".pref-label > span").textContent = item.name;
    showRow(item.id, `${accountStatus(item.connected, item.username)} · ${protocolTitle(item.protocol)}`, item.connected && item.enabled);
  }
  // A removed server's page gives way to Last.fm's.
  if (server) {
    server = scrobbling.servers.find((item) => item.id === server.id) || null;
    if (server) showServer();
    else open("lastfm");
  }
}

function showServer() {
  const node = page("server");
  node.dataset.account = server.id;
  node.querySelector("[data-hero-name]").textContent = server.name;
  const action = hero("server").querySelector("[data-hero-action]");
  showAccount(hero("server"), server.connected, `${connectionSubtitle(server.connected, server.username)} · ${protocolTitle(server.protocol)}`);
  $("server-protocol").textContent = protocolTitle(server.protocol);
  $("scrobbling-server-url").textContent = server.url;
  $("server-token-row").hidden = server.protocol !== "listenbrainz";
  // An Audioscrobbler server signs in again with its username and password once its session stops working.
  const audioscrobbler = server.protocol === "audioscrobbler";
  if (audioscrobbler && !action.disabled) {
    action.textContent = tr("Sign in again");
    action.hidden = server.connected;
  } else action.hidden = false;
  for (const row of node.querySelectorAll("[data-sign-in]")) row.hidden = !audioscrobbler || server.connected;
  if (document.activeElement !== $("server-username")) $("server-username").value = server.username;
  showSwitches(node, server);
}

// The providers of an ordered list: the shown ones in their order, then the hidden ones.
function showProviders() {
  for (const host of document.querySelectorAll("[data-providers]")) {
    const path = host.dataset.providers;
    const all = providers[path] || [];
    const shown = (values[path] || []).filter((key) => all.some((provider) => provider.key === key));
    const rows = [...shown.map((key) => all.find((provider) => provider.key === key)), ...all.filter((provider) => !shown.includes(provider.key))];
    const write = (next) => set(path, next);
    listRows(host, rows.map((provider, index) => {
      const visible = index < shown.length;
      return { ...provider, visible, movable: visible, up: visible && index > 0, down: visible && index + 1 < shown.length };
    }), (entry, change) => {
      const next = shown.filter((key) => key !== (change.source || entry.key));
      if ("visible" in change) write(change.visible ? [...next, entry.key] : next);
      else if (change.delta) {
        const index = shown.indexOf(entry.key);
        if (index < 0) return;
        next.splice(Math.min(Math.max(index + change.delta, 0), shown.length - 1), 0, entry.key);
        write(next);
      } else if (shown.includes(change.source) && shown.includes(entry.key)) {
        next.splice(next.indexOf(entry.key) + (change.after ? 1 : 0), 0, change.source);
        write(next);
      }
    });
    const sensitive = values[host.dataset.enabledBy] !== false;
    for (const row of host.children) {
      row.classList.toggle("insensitive", !sensitive);
      for (const input of row.querySelectorAll("input, button")) if (!sensitive) input.disabled = true;
      row.draggable = sensitive;
    }
  }
}

// The drive kinds: each drive plugin, and the plugin of a saved drive connection that is
// no longer installed, named by its id.
function driveKinds() {
  const kinds = drives.map((drive) => ({ kind: `plugin:${drive.plugin}`, plugin: drive.plugin, title: drive.title, installed: true }));
  for (const item of folders)
    if (item.kind === "plugin" && !kinds.some((entry) => entry.plugin === item.plugin))
      kinds.push({ kind: connectionKind(item), plugin: item.plugin, title: item.plugin, installed: false });
  return kinds;
}

// A row and a page for each drive kind, after SMB's, made as SMB's are.
function showDrives() {
  const kinds = driveKinds();
  for (const row of document.querySelectorAll(".integration-row[data-drive]"))
    if (!kinds.some((entry) => entry.kind === row.dataset.integration)) {
      page(row.dataset.integration)?.remove();
      row.remove();
      if (selected === row.dataset.integration) open("lastfm");
    }
  let after = [rowOf("smb"), page("smb")];
  for (const entry of kinds) {
    let row = rowOf(entry.kind);
    if (!row) {
      row = rowOf("smb").cloneNode(true);
      row.dataset.integration = entry.kind;
      row.dataset.drive = "";
      row.setAttribute("aria-current", "false");
      row.addEventListener("click", () => open(entry.kind));
      const shown = page("smb").cloneNode(true);
      shown.dataset.integrationPage = entry.kind;
      shown.hidden = true;
      shown.querySelector("[data-folders]").dataset.folders = entry.kind;
      const add = shown.querySelector("[data-file-connection]");
      add.dataset.fileConnection = entry.kind;
      add.addEventListener("click", () => openSource(null, { kind: entry.kind, saved: () => run(loadFolders) }));
      after[1].after(shown);
    }
    after[0].after(row);
    after = [row, page(entry.kind)];
    row.querySelector(".pref-label > span").textContent = entry.title;
    const shown = page(entry.kind);
    shown.querySelector("[data-hero-name]").textContent = entry.title;
    shown.querySelector("[data-hero-status]").textContent = tr("Remote folders on {name}", { name: entry.title });
    const add = shown.querySelector("[data-file-connection]");
    add.hidden = !entry.installed;
    add.querySelector(".pref-label > span").textContent = tr("Add {name} folder", { name: entry.title });
  }
}

function showFolders() {
  for (const host of document.querySelectorAll("[data-folders]")) {
    const kind = host.dataset.folders;
    host.replaceChildren(...folders.filter((item) => connectionKind(item) === kind).map((item) => {
      const row = el("button", "pref-row pref-link");
      row.type = "button";
      const label = el("span", "pref-label");
      label.append(el("span", "", item.name));
      row.append(label);
      const reload = () => run(loadFolders);
      row.addEventListener("click", () => openSource(item, { kind: item.kind, saved: reload, removed: reload }));
      return row;
    }));
  }
}

async function loadFolders() {
  [folders, folderStatus, drives] = await Promise.all([api("/integrations/files"), api("/integrations/files/status"), api("/sources/drives")]);
  showDrives();
  showFolders();
  showStatus();
}

async function loadScrobbling() {
  showScrobbling(await api("/scrobbling"));
}

// Reads the accounts and connections the rows show.
function loadIntegrations() {
  run(loadScrobbling);
  run(loadFolders);
}

function showScrobbling(preferences) {
  const first = !scrobbling;
  scrobbling = preferences;
  // Saved keys fill the fields; typed ones stay until they are saved.
  for (const [id, value] of [["lastfm-api-key", preferences.lastfm.api_key], ["lastfm-api-secret", preferences.lastfm.api_secret], ["listenbrainz-token", preferences.listenbrainz.user_token]])
    if (first || document.activeElement !== $(id)) $(id).value = value;
  showStatus();
}

function showRelay(relay) {
  if (savedRelay?.mode === relay.mode && savedRelay?.url === relay.url) return;
  savedRelay = relay;
  $("integration-relay-mode").value = relay.mode;
  $("integration-relay-address").value = relay.url || "";
  $("integration-relay-address-row").hidden = relay.mode !== "custom";
  showRow("iroh_relay", relay.mode === "custom" ? tr("Custom URL") : relay.mode === "public" ? tr("Public relays") : tr("Off"), relay.mode !== "off");
}

// Saves the relay Rufin's devices and rooms reach each other through.
async function saveRelay(choice) {
  await api("/integrations/iroh-relay", "POST", choice);
  showRelay(choice);
}

// Opens Preferences at a service's page.
function openIntegrationPage(id) {
  openPreferences("integrations");
  open(id);
}

// The Preferences values reached the page: what Integrations shows from them.
function showIntegrations(preferences) {
  showRelay(preferences.iroh_relay);
  values = preferences.values;
  providers = preferences.providers;
  showProviders();
  showStatus();
}

const scrobblingEdit = (edit) => api("/scrobbling", "POST", edit).then(showScrobbling);

// Reads the sign-in events: the page to open, then the account or why it failed.
async function connectionEvents(body, receive) {
  const response = await fetch("/api/scrobbling/connect", {
    method: "POST",
    headers: { ...browserHeaders(), "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!response.ok) throw new Error((await response.json()).error || tr("Request failed ({status})", { status: response.status }));
  const reader = response.body.getReader(), decoder = new TextDecoder();
  let buffer = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return;
    buffer += decoder.decode(value, { stream: true });
    let end;
    while ((end = buffer.indexOf("\n\n")) >= 0) {
      const data = buffer.slice(0, end).split("\n").find((line) => line.startsWith("data:"));
      buffer = buffer.slice(end + 2);
      if (data) receive(JSON.parse(data.slice(5)));
    }
  }
}

// The account opens its sign-in page in a new tab and waits for it. The tab opens with the
// click, so the browser allows it, and takes the page once the server names it.
async function connectBrowser(node, body, opening) {
  const action = node.querySelector("[data-hero-action]");
  const status = node.querySelector("[data-hero-status]");
  const tab = window.open("", "_blank");
  if (tab) tab.opener = null;
  action.disabled = true;
  status.textContent = opening;
  let connected = false;
  try {
    await connectionEvents(body, (event) => {
      if (event.open) {
        if (tab) tab.location = event.open;
        else status.textContent = tr("Couldn't open the sign-in page: {error}", { error: event.open });
      } else if (event.connected !== undefined) {
        connected = true;
      } else if (event.error) {
        tab?.close();
        status.textContent = event.error;
      }
    });
  } catch (error) {
    tab?.close();
    status.textContent = error.message;
  } finally {
    action.disabled = false;
  }
  // A failure stays on the hero until the next attempt.
  if (connected) await loadScrobbling();
}

async function connectListenbrainz(node, token) {
  const action = node.querySelector("[data-hero-action]");
  const status = node.querySelector("[data-hero-status]");
  if (!token.trim()) {
    status.textContent = tr("Enter your user token first");
    return;
  }
  action.disabled = true;
  status.textContent = tr("Checking the user token...");
  try {
    await scrobblingEdit({ operation: "connect_listenbrainz", user_token: token.trim() });
    action.disabled = false;
    showStatus();
  } catch (error) {
    status.textContent = error.message;
  } finally {
    action.disabled = false;
  }
}

// An added server signs in again: with its user token, or its username and password.
async function signInServer() {
  const node = hero("server");
  const action = node.querySelector("[data-hero-action]");
  const status = node.querySelector("[data-hero-status]");
  const listenbrainz = server.protocol === "listenbrainz";
  const request = {
    operation: "sign_in_server",
    id: server.id,
    username: listenbrainz ? "" : $("server-username").value.trim(),
    secret: listenbrainz ? $("server-token").value.trim() : $("server-password").value,
  };
  action.disabled = true;
  status.textContent = tr("Signing in...");
  try {
    await scrobblingEdit(request);
  } catch (error) {
    status.textContent = error.message;
  } finally {
    action.disabled = false;
    $("server-password").value = "";
  }
  if (server) showServer();
}

function showProtocol() {
  const protocol = document.querySelector('[name="add-server-protocol"]:checked').value;
  for (const node of page("add_server").querySelectorAll("[data-protocol]")) node.hidden = node.dataset.protocol !== protocol;
}

async function addServer() {
  const node = hero("add_server");
  const status = node.querySelector("[data-hero-status]");
  const action = $("add-server-connect");
  const protocol = document.querySelector('[name="add-server-protocol"]:checked').value;
  const request = {
    operation: "add_server",
    protocol,
    name: $("add-server-name").value.trim(),
    url: $("add-server-url").value.trim(),
    username: protocol === "listenbrainz" ? "" : $("add-server-username").value.trim(),
    secret: protocol === "listenbrainz" ? $("add-server-token").value.trim() : $("add-server-password").value,
  };
  if (!request.name || !request.url) {
    status.textContent = tr("Enter a name and URL.");
    return;
  }
  action.disabled = true;
  status.textContent = tr("Signing in...");
  try {
    await scrobblingEdit(request);
  } catch (error) {
    status.textContent = error.message;
    return;
  } finally {
    action.disabled = false;
    $("add-server-password").value = "";
  }
  status.textContent = tr("Self-hosted scrobbling");
  for (const id of ["add-server-name", "add-server-url", "add-server-token", "add-server-username"]) $(id).value = "";
  const added = scrobbling.servers.at(-1);
  if (added) open(added.id);
}

function init() {
  // Off and the public relays are saved as they are chosen; a custom relay once its address
  // is saved.
  const mode = $("integration-relay-mode");
  mode.addEventListener("change", () => {
    $("integration-relay-address-row").hidden = mode.value !== "custom";
    if (mode.value !== "custom") run(() => saveRelay({ mode: mode.value }));
  });
  $("integration-relay-save").addEventListener("click", (event) => {
    event.preventDefault();
    run(() => saveRelay({ mode: "custom", url: $("integration-relay-address").value.trim() }));
  });
  for (const row of document.querySelectorAll(".integration-row")) row.addEventListener("click", () => open(row.dataset.integration));
  for (const input of document.querySelectorAll("[data-scrobbling-switch]"))
    input.addEventListener("change", () => run(() => scrobblingEdit({
      operation: "switch",
      account: input.closest("[data-account]").dataset.account,
      switch: input.dataset.scrobblingSwitch,
      value: input.checked,
    })));
  for (const [id, field] of [["lastfm-api-key", "api_key"], ["lastfm-api-secret", "api_secret"]])
    $(id).addEventListener("change", () => run(() => scrobblingEdit({ operation: "credential", [field]: $(id).value.trim() })));
  hero("lastfm").querySelector("[data-hero-action]").addEventListener("click", () => {
    const api_key = $("lastfm-api-key").value.trim(), api_secret = $("lastfm-api-secret").value.trim();
    run(() => connectBrowser(hero("lastfm"), { service: "lastfm", api_key, api_secret }, tr("Opening Last.fm authorization...")));
  });
  hero("librefm").querySelector("[data-hero-action]").addEventListener("click", () =>
    run(() => connectBrowser(hero("librefm"), { service: "librefm" }, tr("Opening Libre.fm authorization..."))));
  const listenbrainz = () => run(() => connectListenbrainz(hero("listenbrainz"), $("listenbrainz-token").value));
  hero("listenbrainz").querySelector("[data-hero-action]").addEventListener("click", listenbrainz);
  $("listenbrainz-token").addEventListener("keydown", (event) => event.key === "Enter" && listenbrainz());
  const connectServer = () => server && run(signInServer);
  hero("server").querySelector("[data-hero-action]").addEventListener("click", connectServer);
  for (const id of ["server-token", "server-password"]) $(id).addEventListener("keydown", (event) => event.key === "Enter" && connectServer());
  for (const account of ["lastfm", "listenbrainz", "librefm"])
    page(account).querySelector("[data-disconnect] button").addEventListener("click", (event) => {
      const button = event.currentTarget;
      button.disabled = true;
      run(async () => {
        try {
          await scrobblingEdit({ operation: "disconnect", account });
        } finally {
          button.disabled = false;
        }
      });
    });
  $("server-remove").addEventListener("click", (event) => {
    const button = event.currentTarget;
    button.disabled = true;
    run(async () => {
      try {
        await scrobblingEdit({ operation: "remove_server", id: server.id });
      } finally {
        button.disabled = false;
      }
    });
  });
  $("add-server-connect").addEventListener("click", () => run(addServer));
  for (const input of document.querySelectorAll('[name="add-server-protocol"]')) input.addEventListener("change", showProtocol);
  for (const node of document.querySelectorAll("[data-file-connection]"))
    node.addEventListener("click", () => openSource(null, { kind: node.dataset.fileConnection, saved: () => run(loadFolders) }));
  initNowPlayingFiles();
  document.querySelector('.pref-tab[data-page="integrations"]').addEventListener("click", () => {
    open(selected);
    closeIntegration();
  });
}

export { closeIntegration, init, integrationOpen, loadIntegrations, openIntegrationPage, saveRelay, showIntegrations };
