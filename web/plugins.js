// Preferences, Plugins, as GTK's page: the sources, the plugins installed and offered, and each
// plugin's own page. What every row says is the core's; a plugin's own text is set as text.
import { api } from "./connection.js";
import { openPreferences, sizeText } from "./preferences.js";
import { chooseFile, chooseFolder } from "./sources.js";
import { $, el, icon, notice, run, tr } from "./ui.js";

let page = { allowed: false, waiting: 0, allow: null, update_automatically: true, sources: [], plugins: [], offered: [], tags: [] };
// The plugin whose own page is open, by id.
let opened = null;
// The tag whose chip is chosen: the list shows the plugins it tags.
let chosenTag = null;

const matches = (query, ...words) => !query.trim() || words.some((word) => word.toLowerCase().includes(query.trim().toLowerCase()));

// A plugin's own page is a popup over the list, as GTK's is.
function pluginOpen() {
  return $("plugin-dialog").open;
}

function closePlugin() {
  if (pluginOpen()) $("plugin-dialog").close();
}

// Opens the page of the plugin `id`.
function openPlugin(id) {
  opened = id;
  show();
  if (opened && !pluginOpen()) $("plugin-dialog").showModal();
}

// A tag beside a name: the source a plugin came from.
function tag(text) {
  return el("span", "plugin-tag", text);
}

// The tags of a plugin's row or of an offer's.
function tags(plugin) {
  return plugin.tag ? [tag(plugin.tag)] : [];
}

// What a plugin is tagged with, as chips that lead nowhere.
function tagChips(host, plugin) {
  host.replaceChildren(...plugin.tags.map((tagged) => el("span", "plugin-tag-chip", tagged.name)));
  host.hidden = !plugin.tags.length;
}

// Whether a row shows for what was typed and the chip chosen: its tags' names match too.
function shown(plugin, query) {
  return (!chosenTag || plugin.tags.some((tagged) => tagged.id === chosenTag))
    && matches(query, plugin.name, plugin.summary, ...plugin.tags.map((tagged) => tagged.name));
}

// A chip for each tag the listed plugins have; one chosen keeps the list to its plugins.
function tagRow() {
  if (!page.tags.some((tagged) => tagged.id === chosenTag)) chosenTag = null;
  $("plugins-tags").replaceChildren(...page.tags.map((tagged) => {
    const chip = el("button", "plugin-tag-chip", tagged.name);
    chip.type = "button";
    chip.ariaPressed = String(tagged.id === chosenTag);
    chip.addEventListener("click", () => {
      chosenTag = chosenTag === tagged.id ? null : tagged.id;
      showList();
    });
    return chip;
  }));
  $("plugins-tags").hidden = !page.tags.length;
}

// A plugin's name, with where it is from and its version beside it.
function titleLine(plugin) {
  const line = el("span", "plugin-title");
  line.append(el("span", "plugin-name", plugin.name), ...tags(plugin), el("small", "plugin-version", plugin.version));
  return line;
}

function lineRows(host, lines) {
  host.replaceChildren(...lines.map((line) => {
    const row = el("div", "pref-row");
    const label = el("span", "pref-label");
    label.append(el("span", "", line));
    row.append(label);
    return row;
  }));
}

// Sends a change and shows the page as it is afterwards.
async function change(operation, values = {}) {
  try {
    page = await api("/plugins", "POST", { operation, ...values });
  } catch (error) {
    page = await api("/plugins");
    show();
    throw error;
  }
  show();
}

// Does `then` now when plugins are allowed on this device, and after the person allows them
// when they are not.
function whenAllowed(then) {
  if (page.allowed) return then();
  return askAllow(then);
}

// The dialog that allows plugins here: Allow cannot be pressed until the box is ticked.
function askAllow(then = () => {}) {
  $("plugins-allow-title").textContent = page.allow.heading;
  $("plugins-allow-text").replaceChildren(...page.allow.paragraphs.map((paragraph) => el("p", "", paragraph)));
  $("plugins-understood-label").textContent = page.allow.understood;
  $("plugins-understood").checked = false;
  $("plugins-allow-confirm").disabled = true;
  $("plugins-allow-form").onsubmit = () => run(async () => {
    await change("allow", { allowed: true });
    // What the sources offer is read once plugins are allowed.
    await readSources();
    await then();
  });
  $("plugins-allow-dialog").showModal();
}

// Asks with a heading, a line and a list of lines, as the install and update prompts do.
function ask({ heading, text, lines, cancel, confirm }, then) {
  $("plugins-ask-title").textContent = heading;
  $("plugins-ask-text").textContent = text;
  lineRows($("plugins-ask-lines"), lines);
  $("plugins-ask-lines").hidden = !lines.length;
  $("plugins-ask-cancel").textContent = cancel;
  $("plugins-ask-confirm").textContent = confirm;
  $("plugins-ask-form").onsubmit = () => run(then);
  $("plugins-ask-dialog").showModal();
}

function sourceRow(source) {
  const row = el("div", "pref-row");
  const label = el("span", "pref-label");
  const subtitle = el("small", "", source.failure || source.subtitle || "");
  subtitle.classList.toggle("plugin-attention", Boolean(source.failure));
  label.append(el("span", "", source.name), subtitle);
  row.append(label);
  if (source.added) {
    const remove = el("button", "icon-button");
    remove.type = "button";
    remove.title = remove.ariaLabel = tr("Remove Source");
    remove.append(icon("rufin-user-trash-symbolic"));
    remove.addEventListener("click", () => run(() => change("remove_source", { source: source.id })));
    row.append(remove);
  } else return row;
  const on = el("input");
  on.type = "checkbox";
  on.role = "switch";
  on.checked = source.on;
  on.ariaLabel = source.name;
  on.addEventListener("change", () => run(() => change("source", { source: source.id, on: on.checked })));
  row.append(on);
  return row;
}

function pluginRow(plugin) {
  const row = el("div", "pref-row plugin-row");
  row.tabIndex = 0;
  row.role = "button";
  row.classList.toggle("plugin-off", !plugin.on || !plugin.allowed);
  const label = el("span", "pref-label");
  const subtitle = el("small", "", plugin.attention || plugin.notice || plugin.summary);
  subtitle.classList.toggle("plugin-attention", Boolean(plugin.attention));
  label.append(titleLine(plugin), subtitle);
  const on = el("input");
  on.type = "checkbox";
  on.role = "switch";
  on.checked = plugin.on;
  // One that waits to be fetched has no switch to press yet.
  on.disabled = !plugin.here;
  on.ariaLabel = plugin.name;
  on.addEventListener("click", (event) => {
    event.stopPropagation();
    // Switched on before plugins are allowed here: that is asked first, and it stays off until then.
    if (on.checked && !page.allowed) {
      event.preventDefault();
      run(() => whenAllowed(() => change("set", { id: plugin.id, on: true })));
    }
  });
  on.addEventListener("change", () => run(() => change("set", { id: plugin.id, on: on.checked })));
  row.append(label, on);
  const open = () => openPlugin(plugin.id);
  row.addEventListener("click", open);
  row.addEventListener("keydown", (event) => {
    if (event.target === row && (event.key === "Enter" || event.key === " ")) open();
  });
  return row;
}

function showList() {
  $("plugins-waiting").hidden = !(page.waiting > 0 && !page.allowed);
  $("plugins-source-rows").replaceChildren(...page.sources.map(sourceRow));
  $("plugins-auto-update").checked = page.update_automatically;
  // The installed plugins, the ones that are on first, then what the sources offer.
  const query = $("plugins-search").value;
  tagRow();
  const rows = [
    ...page.plugins.filter((plugin) => shown(plugin, query)).map(pluginRow),
    ...page.offered.filter((offer) => shown(offer, query)).map(offerRow),
  ];
  $("plugins-rows").replaceChildren(...rows);
  $("plugins-rows").hidden = !rows.length;
  $("plugins-none").textContent = query.trim() || chosenTag ? tr("No results") : tr("No plugins offered");
  $("plugins-none").hidden = Boolean(rows.length);
}

// What a plugin needs from the person: plugins allowed here, to be started again, or its
// update. One that is only waiting to be fetched says so and has nothing to press.
function needed(plugin) {
  if (!plugin.allowed) return { text: plugin.attention || "", lines: [], action: tr("Allow Plugins..."), act: () => askAllow() };
  if (!plugin.here) return { text: plugin.attention || "", lines: [], action: "", act: () => {} };
  if (plugin.stopped !== null) return { text: plugin.attention || "", lines: [], action: tr("Restart"), act: () => change("restart", { id: plugin.id }) };
  const update = plugin.update;
  // What its source says of it, with nothing to press.
  if (!update) return plugin.notice ? { text: plugin.notice, lines: [], action: "", act: () => {} } : null;
  if (!update.asks.length)
    return { text: tr("Version {version} is available", { version: update.version }), lines: [], action: tr("Update"), act: () => change("update", { id: plugin.id }) };
  return {
    text: tr("Version {version} asks for more access", { version: update.version }),
    lines: update.asks,
    action: tr("Allow and Update"),
    act: () => ask({
      heading: tr("{name} {version} asks for more", { name: plugin.name, version: update.version }),
      text: tr("It keeps working as it is until you decide."),
      lines: update.asks,
      cancel: tr("Not Now"),
      confirm: tr("Allow and Update"),
    }, () => change("update", { id: plugin.id })),
  };
}

// One of a plugin's settings fields, as the row of its kind. Its words are the plugin's own.
// A field as the row of its kind. `send` takes what it is set to: a setting is kept at once,
// a form's value waits for the form.
function fieldRow(plugin, field, send = (value) => run(() => change("value", { id: plugin.id, key: field.key, value }))) {
  const label = el("span", "pref-label");
  label.append(el("span", "", field.label));
  if (field.description) label.append(el("small", "", field.description));
  const row = (tag = "label") => {
    const node = el(tag, "pref-row");
    node.append(label);
    return node;
  };
  const input = (type, value) => {
    const node = el("input");
    node.type = type;
    node.value = value;
    node.autocomplete = "off";
    node.addEventListener("change", () => send(type === "number" || type === "range" ? Number(node.value) : node.value));
    return node;
  };
  if (field.kind === "toggle") {
    const on = el("input");
    on.type = "checkbox";
    on.role = "switch";
    on.checked = field.value;
    on.addEventListener("change", () => send(on.checked));
    const node = row();
    node.append(on);
    return node;
  }
  if (field.kind === "choice" && field.segments) {
    const group = el("div", "segmented");
    group.role = "radiogroup";
    group.ariaLabel = field.label;
    for (const choice of field.choices) {
      const option = el("label");
      const radio = el("input");
      radio.type = "radio";
      radio.name = `plugin-field-${field.key}`;
      radio.checked = choice.value === field.value;
      radio.addEventListener("change", () => send(choice.value));
      option.append(radio, el("span", "", choice.label));
      group.append(option);
    }
    const node = row("div");
    node.append(group);
    return node;
  }
  if (field.kind === "choice") {
    const select = el("select");
    for (const choice of field.choices) {
      const option = el("option", "", choice.label);
      option.value = choice.value;
      select.append(option);
    }
    select.value = field.value;
    select.addEventListener("change", () => send(select.value));
    const node = row();
    node.append(select);
    return node;
  }
  if (field.kind === "text" && field.lines) {
    const area = el("textarea");
    area.value = field.value;
    area.rows = 4;
    area.ariaLabel = field.label;
    area.addEventListener("change", () => send(area.value));
    const node = row("div");
    node.classList.add("plugin-lines");
    node.append(area);
    return node;
  }
  if (field.kind === "text" || field.kind === "server-address") {
    const entry = input(field.kind === "text" ? "text" : "url", field.value);
    entry.placeholder = field.placeholder || "";
    const node = row();
    node.append(entry);
    return node;
  }
  if (field.kind === "secret") {
    const entry = input("password", "");
    // It is never shown back: that one is kept, and the way to forget it.
    entry.placeholder = field.set ? tr("Set") : "";
    const node = row();
    node.append(entry);
    if (field.set) {
      const forget = el("button", "icon-button");
      forget.type = "button";
      forget.title = forget.ariaLabel = tr("Forget");
      forget.append(icon("rufin-user-trash-symbolic"));
      forget.addEventListener("click", (event) => {
        event.preventDefault();
        send("");
      });
      node.append(forget);
    }
    return node;
  }
  if (field.kind === "folder") {
    // The folder is picked on the Rufin machine, as a local source's folders are.
    const choose = el("button", "", tr("Choose..."));
    choose.type = "button";
    choose.addEventListener("click", () => chooseFolder(field.value, send));
    if (field.shown) label.append(el("small", "plugin-folder", field.shown));
    const node = row("div");
    node.append(choose);
    return node;
  }
  if (field.kind === "file") {
    const choose = el("button", "", tr("Choose..."));
    choose.type = "button";
    choose.addEventListener("click", () => chooseFile(field.value, send));
    if (field.shown) label.append(el("small", "plugin-folder", field.shown));
    const node = row("div");
    node.append(choose);
    return node;
  }
  if (field.kind === "several") {
    // The label, then a row to tick for each choice.
    const group = el("div", "pref-rows plugin-several");
    group.role = "group";
    group.ariaLabel = field.label;
    group.append(row("div"));
    for (const choice of field.choices) {
      const line = el("label", "pref-row");
      const tick = el("input");
      tick.type = "checkbox";
      tick.checked = field.value.includes(choice.value);
      tick.addEventListener("change", () =>
        send([...group.querySelectorAll("input")].flatMap((box, at) => (box.checked ? [field.choices[at].value] : []))),
      );
      line.append(el("span", "pref-label", choice.label), tick);
      group.append(line);
    }
    return group;
  }
  if (field.kind === "duration") {
    // Hours, minutes and seconds; hours only where the length may reach one.
    const parts = el("span", "plugin-duration");
    const units = [[3600, tr("h")], [60, tr("min")], [1, tr("s")]].filter(([size]) => size !== 3600 || field.max >= 3600);
    let left = Math.round(field.value);
    const entries = units.map(([size, unit]) => {
      const entry = el("input");
      entry.type = "number";
      entry.min = 0;
      entry.value = Math.floor(left / size);
      entry.ariaLabel = `${field.label} (${unit})`;
      left %= size;
      entry.addEventListener("change", () =>
        send(entries.reduce((total, part, at) => total + (Number(part.value) || 0) * units[at][0], 0)),
      );
      parts.append(entry, el("span", "", unit));
      return entry;
    });
    const node = row("div");
    node.append(parts);
    return node;
  }
  if (field.kind === "time") {
    const entry = input("time", field.value);
    const node = row();
    node.append(entry);
    return node;
  }
  if (field.kind === "list") {
    // The entries in the person's order: each moves up or down, and has a switch where the
    // plugin gave it one.
    const group = el("div", "pref-rows plugin-list");
    group.role = "group";
    group.ariaLabel = field.label;
    group.append(row("div"));
    const moved = (from, to) => {
      const entries = field.value.map(({ value, on }) => ({ value, on }));
      entries.splice(to, 0, ...entries.splice(from, 1));
      send(entries);
    };
    field.value.forEach((entry, at) => {
      const line = el("div", "pref-row");
      line.append(el("span", "pref-label", entry.label));
      for (const [step, name, title] of [[-1, "rufin-go-up-symbolic", tr("Move Up")], [1, "rufin-go-down-symbolic", tr("Move Down")]]) {
        const move = el("button", "icon-button");
        move.type = "button";
        move.title = move.ariaLabel = `${title}: ${entry.label}`;
        move.disabled = at + step < 0 || at + step >= field.value.length;
        move.append(icon(name));
        move.addEventListener("click", () => moved(at, at + step));
        line.append(move);
      }
      if (field.switches) {
        const on = el("input");
        on.type = "checkbox";
        on.role = "switch";
        on.checked = entry.on;
        on.ariaLabel = entry.label;
        on.addEventListener("change", () =>
          send(field.value.map(({ value, on: was }, other) => ({ value, on: other === at ? on.checked : was }))),
        );
        line.append(on);
      }
      group.append(line);
    });
    return group;
  }
  if (field.kind === "pairs") {
    // A line for each pair, and an empty one that adds the next.
    const group = el("div", "pref-rows plugin-pairs");
    group.role = "group";
    group.ariaLabel = field.label;
    group.append(row("div"));
    const read = () =>
      [...group.querySelectorAll(".plugin-pair")]
        .map((line) => ({ name: line.children[0].value.trim(), value: line.children[1].value }))
        .filter((pair) => pair.name);
    for (const pair of [...field.value, { name: "", value: "" }]) {
      const line = el("div", "pref-row plugin-pair");
      for (const [text, title] of [[pair.name, field.name_label || tr("Name")], [pair.value, field.value_label || tr("Value")]]) {
        const entry = el("input");
        entry.type = "text";
        entry.value = text;
        entry.placeholder = entry.ariaLabel = title;
        entry.autocomplete = "off";
        entry.addEventListener("change", () => send(read()));
        line.append(entry);
      }
      if (pair.name) {
        const remove = el("button", "icon-button");
        remove.type = "button";
        remove.title = remove.ariaLabel = `${tr("Remove")}: ${pair.name}`;
        remove.append(icon("rufin-user-trash-symbolic"));
        remove.addEventListener("click", () => {
          line.remove();
          send(read());
        });
        line.append(remove);
      }
      group.append(line);
    }
    return group;
  }
  if (field.kind === "label") {
    const node = row("div");
    node.append(el("span", "plugin-value", field.value));
    return node;
  }
  if (field.kind === "job") {
    // The plugin's running jobs, each with how far it is and a way to stop it.
    const group = el("div", "pref-rows plugin-jobs");
    for (const job of field.jobs) {
      const line = el("div", "pref-row");
      const text = el("span", "pref-label");
      text.append(el("span", "", job.title));
      if (job.detail) text.append(el("small", "", job.detail));
      const bar = el("progress");
      if (job.fraction !== null) bar.value = job.fraction;
      bar.ariaLabel = job.title;
      const stop = el("button", "", tr("Stop"));
      stop.type = "button";
      stop.disabled = job.stopping;
      stop.addEventListener("click", () => run(() => change("stop_job", { id: plugin.id, job: job.id })));
      line.append(text, bar, stop);
      group.append(line);
    }
    return group;
  }
  if (field.kind === "number" && field.slider) {
    const entry = input("range", field.value);
    entry.min = field.min;
    entry.max = field.max;
    entry.step = field.step;
    entry.ariaLabel = field.label;
    const shown = el("span", "plugin-value", String(field.value));
    entry.addEventListener("input", () => (shown.textContent = entry.value));
    const node = row();
    node.append(entry, shown);
    return node;
  }
  if (field.kind === "number") {
    const entry = input("number", field.value);
    entry.min = field.min;
    entry.max = field.max;
    entry.step = field.step;
    const node = row();
    node.append(entry);
    return node;
  }
  if (field.kind === "button") {
    const press = el("button", "pref-row pref-action", field.label);
    press.type = "button";
    press.addEventListener("click", () => run(async () => {
      await change("press", { id: plugin.id, key: field.key });
      // What the action answers is for the person to read.
      showAnswer(page);
    }));
    return press;
  }
  const link = el("a", "pref-row pref-link");
  link.href = field.url;
  link.target = "_blank";
  link.rel = "noopener noreferrer";
  link.append(label, icon("rufin-external-link-symbolic"));
  return link;
}

function showPlugin(plugin) {
  $("plugin-name").textContent = plugin.name;
  $("plugin-tag").textContent = plugin.tag || "";
  $("plugin-tag").hidden = !plugin.tag;
  $("plugin-version").textContent = plugin.version;
  $("plugin-from").textContent = plugin.from;
  $("plugin-summary").textContent = plugin.summary;
  tagChips($("plugin-tags"), plugin);
  $("plugin-description").textContent = plugin.description;
  $("plugin-description").hidden = !plugin.description;
  $("plugin-on").checked = plugin.on;
  $("plugin-on").disabled = !plugin.here;
  $("plugin-on").onclick = (event) => {
    if (!$("plugin-on").checked || page.allowed) return;
    event.preventDefault();
    run(() => whenAllowed(() => change("set", { id: plugin.id, on: true })));
  };
  $("plugin-on").onchange = () => run(() => change("set", { id: plugin.id, on: $("plugin-on").checked }));
  const needs = needed(plugin);
  $("plugin-notice").hidden = !needs;
  if (needs) {
    $("plugin-notice-text").textContent = needs.text;
    $("plugin-notice-lines").textContent = needs.lines.join("\n");
    $("plugin-notice-lines").hidden = !needs.lines.length;
    $("plugin-notice-action").textContent = needs.action;
    $("plugin-notice-action").hidden = !needs.action;
    $("plugin-notice-action").onclick = () => run(needs.act);
  }
  $("plugin-settings").replaceChildren(...accountRows(plugin), ...plugin.settings.flatMap((group) => {
    const rows = el("div", "pref-group");
    rows.append(...group.fields.map((field) => fieldRow(plugin, field)));
    return group.title ? [el("h4", "", group.title), rows] : [rows];
  }));
  $("plugin-adds").hidden = !plugin.adds.length;
  lineRows($("plugin-adds-rows"), plugin.adds);
  lineRows($("plugin-access-rows"), plugin.access.length ? plugin.access : [tr("Nothing outside Rufin")]);
  for (const key of ["homepage", "repository"]) {
    $(`plugin-${key}`).hidden = !plugin[key];
    if (plugin[key]) $(`plugin-${key}`).href = plugin[key];
    $(`plugin-${key}-address`).textContent = plugin[key] || "";
  }
  $("plugin-submit").hidden = !plugin.submits;
  $("plugin-submit").onclick = () => run(() => openSubmission(plugin));
  $("plugin-remove").onclick = () => {
    if (confirm(tr("Remove {name}?", { name: plugin.name }))) run(() => change("remove", { id: plugin.id }));
  };
}

// What Submit shows for a plugin from a folder source: Open opens Rufin's plugin repository at
// its entry, and an entry to put in a listed one shows to copy.
async function openSubmission(plugin) {
  const submission = await api(`/plugins/submission?id=${encodeURIComponent(plugin.id)}`);
  $("plugins-submit-title").textContent = submission.heading;
  $("plugins-submit-text").replaceChildren(...submission.paragraphs.map((paragraph) => el("p", "", paragraph)));
  $("plugins-submit-entry").textContent = submission.entry || "";
  $("plugins-submit-entry").hidden = !submission.entry;
  $("plugins-submit-copy").hidden = !submission.entry;
  $("plugins-submit-copy").onclick = () => void navigator.clipboard?.writeText(submission.entry);
  $("plugins-submit-open").hidden = !submission.link;
  $("plugins-submit-form").onsubmit = () => window.open(submission.link, "_blank", "noopener,noreferrer");
  $("plugins-submit-dialog").showModal();
}

// A plugin a source offers: what it is, how to use it, where it is from, what it adds and may
// reach, and its links. Install there is what installing asks.
let offered = null;

function openOffer(offer) {
  offered = offer;
  $("plugins-offer-name").textContent = offer.name;
  $("plugins-offer-tag").textContent = offer.tag || "";
  $("plugins-offer-tag").hidden = !offer.tag;
  $("plugins-offer-version").textContent = offer.version;
  $("plugins-offer-from").textContent = offer.from;
  $("plugins-offer-summary").textContent = offer.summary;
  $("plugins-offer-summary").hidden = !offer.summary;
  tagChips($("plugins-offer-tags"), offer);
  // One for a newer Rufin says so in place of what it adds and may reach, and has no Install.
  $("plugins-offer-needs").textContent = offer.needs || "";
  $("plugins-offer-needs").hidden = !offer.needs;
  $("plugins-offer-install").hidden = Boolean(offer.needs);
  $("plugins-offer-reach").hidden = Boolean(offer.needs);
  $("plugins-offer-description").textContent = offer.description;
  $("plugins-offer-description").hidden = !offer.description;
  $("plugins-offer-adds").hidden = !offer.adds.length;
  lineRows($("plugins-offer-adds-rows"), offer.adds);
  lineRows($("plugins-offer-access-rows"), offer.access.length ? offer.access : [tr("Nothing outside Rufin")]);
  for (const key of ["homepage", "repository"]) {
    $(`plugins-offer-${key}`).hidden = !offer[key];
    if (offer[key]) $(`plugins-offer-${key}`).href = offer[key];
    $(`plugins-offer-${key}-address`).textContent = offer[key] || "";
  }
  $("plugins-offer-links").hidden = !offer.homepage && !offer.repository;
  $("plugins-offer-dialog").showModal();
}

// A plugin a source offers, after the installed ones: switching it on opens it, to install it,
// once plugins are allowed here. Until then it shows as off, as every row does.
function offerRow(offer) {
  const row = el("div", "pref-row plugin-row");
  row.tabIndex = 0;
  row.role = "button";
  row.classList.toggle("plugin-off", !page.allowed);
  const opens = () => run(() => whenAllowed(() => openOffer(offer)));
  const label = el("span", "pref-label");
  label.append(titleLine(offer), el("small", "", offer.needs || offer.summary));
  const on = el("input");
  on.type = "checkbox";
  on.role = "switch";
  on.ariaLabel = offer.name;
  // One written for a newer Rufin cannot be installed here.
  on.disabled = Boolean(offer.needs);
  on.addEventListener("click", (event) => {
    event.preventDefault();
    event.stopPropagation();
    opens();
  });
  row.append(label, on);
  row.addEventListener("click", opens);
  row.addEventListener("keydown", (event) => {
    if (event.target === row && (event.key === "Enter" || event.key === " ")) opens();
  });
  return row;
}

// Draws the list, and the page of the plugin that is open over it.
function show() {
  showList();
  const plugin = opened && page.plugins.find((item) => item.id === opened);
  if (plugin) showPlugin(plugin);
  // The page of a plugin that is gone closes.
  else if (opened) closePlugin();
}

// Reads the sources, as the button by Sources does: what they offer is listed with the plugins.
async function readSources() {
  $("plugins-checking").hidden = false;
  try {
    await change("refresh");
  } finally {
    $("plugins-checking").hidden = true;
  }
}

// The page as the core has it now.
async function reloadPage() {
  page = await api("/plugins");
  show();
}

// The page, and what the sources offer read anew each time it shows, also before plugins are
// allowed here.
async function loadPlugins() {
  await reloadPage();
  await readSources();
}

// Opens Preferences at a plugin's own page, from wherever the plugin shows.
async function openPluginPage(id) {
  openPreferences("plugins");
  await reloadPage();
  openPlugin(id);
}

function init() {
  // Closed however it is, the page is no longer open.
  $("plugin-dialog").addEventListener("close", () => {
    opened = null;
  });
  $("plugins-allow").addEventListener("click", () => askAllow());
  $("plugins-understood").addEventListener("change", () => {
    $("plugins-allow-confirm").disabled = !$("plugins-understood").checked;
  });
  $("plugins-check").addEventListener("click", () => run(readSources));
  $("plugins-add-source").addEventListener("click", () => {
    whenAllowed(() => {
      $("plugins-source-address").value = "";
      $("plugins-source-dialog").showModal();
    });
  });
  // A folder of the Rufin machine is picked rather than typed.
  $("plugins-source-folder").append(icon("rufin-document-open-symbolic"));
  $("plugins-source-folder").addEventListener("click", () =>
    chooseFolder($("plugins-source-address").value, (path) => { $("plugins-source-address").value = path; }));
  for (const key of ["homepage", "repository"]) $(`plugins-offer-${key}`).append(icon("rufin-external-link-symbolic"));
  $("plugins-offer-form").addEventListener("submit", () => {
    const offer = offered;
    if (offer) whenAllowed(() => change("install", { source: offer.source, id: offer.id }));
  });
  $("plugins-source-form").addEventListener("submit", () => run(() => change("add_source", { address: $("plugins-source-address").value })));
  $("plugins-auto-update").addEventListener("change", () => run(() => change("update_automatically", { on: $("plugins-auto-update").checked })));
  $("plugins-search").addEventListener("input", showList);
}

export { closePlugin, init, loadPlugins, openPluginPage };

// A plugin's account: who is signed in, and Sign in or Disconnect.
function accountRows(plugin) {
  if (!plugin.account) return [];
  const row = el("div", "pref-row");
  const label = el("span", "pref-label");
  label.append(el("span", "", tr("Account")));
  if (plugin.account.signed_in) label.append(el("small", "", plugin.account.signed_in));
  row.append(label);
  if (plugin.account.signed_in && plugin.account.sign_out) {
    const out = el("button", "", tr("Disconnect"));
    out.type = "button";
    out.addEventListener("click", () => run(() => change("sign_out", { id: plugin.id })));
    row.append(out);
  } else if (!plugin.account.signed_in) {
    const sign = el("button", "primary", tr("Sign in"));
    sign.type = "button";
    sign.addEventListener("click", () => run(() => signIn(plugin)));
    row.append(sign);
  }
  const group = el("div", "pref-group");
  group.append(row);
  return [group];
}

// Follows a plugin's sign-in in its dialog: each step the script asks for shows as it comes.
async function signIn(plugin) {
  const dialog = $("plugin-sign-in-dialog");
  const stop = () => api("/plugins", "POST", { operation: "sign_in_cancel", id: plugin.id }).catch(() => {});
  let values = {};
  let opened = null;
  $("plugin-sign-in-cancel").onclick = () => {
    void stop();
    dialog.close();
  };
  dialog.oncancel = () => void stop();
  $("plugin-sign-in-form").onsubmit = (event) => {
    event.preventDefault();
    run(() => api("/plugins", "POST", { operation: "sign_in_answer", id: plugin.id, values }));
  };
  const show = (step) => {
    const part = (id, shown) => ($(id).hidden = !shown);
    $("plugin-sign-in-title").textContent = step.title || plugin.name;
    $("plugin-sign-in-text").textContent = step.text || "";
    part("plugin-sign-in-text", step.text);
    part("plugin-sign-in-busy", step.step !== "form");
    part("plugin-sign-in-fields", step.step === "form");
    part("plugin-sign-in-continue", step.step === "form");
    part("plugin-sign-in-code", step.step === "code");
    part("plugin-sign-in-copy", step.step === "code");
    part("plugin-sign-in-open", step.url);
    $("plugin-sign-in-code").textContent = step.code || "";
    $("plugin-sign-in-copy").onclick = () => void navigator.clipboard?.writeText(step.code);
    $("plugin-sign-in-open").onclick = () => window.open(step.url, "_blank", "noopener");
    if (step.step === "form") {
      values = {};
      $("plugin-sign-in-fields").replaceChildren(
        ...step.fields.map((field) => {
          const row = fieldRow(plugin, field, (value) => (values[field.key] = value));
          const wrong = step.errors[field.key];
          if (wrong) (row.querySelector(".pref-label") || row).append(el("small", "plugin-field-error", wrong));
          return row;
        }),
      );
    }
    // The browser opens once for a step that asks for it.
    if (step.step === "browser" && opened !== step.url) {
      opened = step.url;
      window.open(step.url, "_blank", "noopener");
    }
  };
  await api("/plugins", "POST", { operation: "sign_in", id: plugin.id });
  show({ step: "working" });
  dialog.showModal();
  for (;;) {
    const step = await api(`/plugins/sign-in?${new URLSearchParams({ id: plugin.id })}`);
    if (step.step === "done") {
      if (dialog.open) dialog.close();
      if (step.error) notice(step.error);
      break;
    }
    if (!dialog.open) break;
    show(step);
  }
  await reloadPage();
}

// The page shows something new that no press here made: a job's progress, a list its script
// answered. A field being typed in is left alone until it is done.
export function pluginsChanged() {
  if (!$("preferences-dialog")?.open || !page) return;
  run(async () => {
    page = await api("/plugins");
    const typing = document.activeElement?.closest?.("#plugin-settings") && document.activeElement.matches("input:not([type=checkbox]):not([type=range]), textarea");
    if (!typing) show();
  });
}

// What a plugin's action answered, done here: its words as a notice, an address opened, text
// copied.
export function showAnswer(answer) {
  if (answer.notice) notice(answer.notice);
  if (answer.open) window.open(answer.open, "_blank", "noopener");
  if (answer.copy) void navigator.clipboard?.writeText(answer.copy);
}
