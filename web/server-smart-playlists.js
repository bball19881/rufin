// The editor of a server's smart playlist, as GTK's: the smart playlist dialog showing the rules in
// the server's own fields, groups, sorts and limit. Save writes them to the server with the name,
// Public and the picture, as the playlist's other edits are; the server picks the tracks.
import { api, session } from "./connection.js";
import { $, button, el, run, tr } from "./ui.js";
import { pictureEditor } from "./picture-edit.js";
import { ratingRow } from "./menus.js";

// The playlist edited, or the source a new one is made on, and what its editor offers.
let editing = null;
let catalog = null;
let rules = null;
let saved = null;
let picture = null;
let lifetime = null;

const copy = (value) => (value == null ? null : structuredClone(value));
const fieldOf = (key) => catalog.fields.find((field) => field.key === key);
const operatorOf = (field, key) => field?.operators.find((operator) => operator.key === key);
const SERVERS = { Navidrome: "Navidrome", Plex: "Plex" };
const PERIODS = [
  ["Days", "days"],
  ["Weeks", "weeks"],
  ["Months", "months"],
  ["Years", "years"],
];

// The value a rule of `kind` starts with, as core's RuleValue::first.
function firstValue(kind) {
  switch (kind) {
    case "Text": return { Text: "" };
    case "Number": return { Number: 0 };
    case "Days": return { Number: 30 };
    case "NumberRange": return { NumberRange: { min: 0, max: 0 } };
    case "Date": return { Date: "" };
    case "DateRange": return { DateRange: { start: "", end: "" } };
    case "Bool": return { Bool: true };
    case "Period": return { Period: { count: 30, unit: "Days" } };
    case "Choice": return { Choice: "" };
    default: return "None";
  }
}

// A rule on `key` with its first operator, as Add rule makes it.
function ruleOn(key) {
  const operator = fieldOf(key).operators[0];
  return { Rule: { field: key, operator: operator.key, value: firstValue(operator.value) } };
}
const firstRule = () => ruleOn(catalog.fields[0].key);

// Opens Edit for the server smart playlist `smart` of the playlist `id`, or without `id`, New
// Smart Playlist on the server `source`.
async function openServerSmart({ id = null, source = null, name, visible = null, smart }) {
  editing = { id, source, name, visible };
  catalog = smart.catalog;
  rules = copy(smart.rules);
  saved = copy(smart.rules);
  lifetime = new AbortController();
  const cover = $("server-smart-cover");
  cover.querySelector(".detail-cover-edit")?.remove();
  picture = id == null
    ? null
    : pictureEditor({
        node: cover.querySelector(".cover"),
        path: `/playlists/picture?id=${id}`,
        pictures: await api(`/playlists/picture?id=${id}`),
        signal: () => AbortSignal.any([session.signal, lifetime.signal]),
      });
  if (picture) cover.append(picture.controls);
  cover.hidden = id == null;
  $("server-smart-dialog").classList.toggle("editing", id != null);
  $("server-smart-title").textContent = id == null ? tr("New Smart Playlist") : tr("Edit Smart Playlist");
  $("server-smart-save").textContent = id == null ? tr("Create") : tr("Save");
  $("server-smart-server").textContent = smart.editable ? SERVERS[smart.server] : tr("The server reads these rules from a file");
  $("server-smart-name").value = name;
  for (const part of ["server-smart-rules-section", "server-smart-order"])
    $(part).inert = !smart.editable;
  $("server-smart-limit").value = rules.limit ? Object.values(rules.limit)[0] : "";
  $("server-smart-limit-unit").hidden = !catalog.limits_by_percent;
  $("server-smart-limit-unit").value = rules.limit?.Percent != null ? "Percent" : "Tracks";
  $("server-smart-public-row").hidden = visible == null;
  $("server-smart-public").checked = !!visible;
  showRules();
  showSorts();
  validate();
  $("server-smart-dialog").showModal();
  $("server-smart-name").focus();
}

// The limit as the rules hold it: null for none, undefined when it does not save.
function limitValue() {
  const text = $("server-smart-limit").value.trim();
  if (!text) return null;
  if (!/^\d+$/.test(text) || Number(text) < 1) return undefined;
  const percent = !$("server-smart-limit-unit").hidden && $("server-smart-limit-unit").value === "Percent";
  if (percent) return Number(text) <= 100 ? { Percent: Number(text) } : undefined;
  return { Tracks: Number(text) };
}

function validate() {
  const limit = limitValue();
  $("server-smart-limit").setAttribute("aria-invalid", String(limit === undefined));
  $("server-smart-save").disabled = !$("server-smart-name").value.trim() || limit === undefined;
}

// The list's match reads "Match all of these rules", a group's "All of these", as on GTK.
function matchSelect(group, titles) {
  const select = el("select", "smart-matching");
  select.setAttribute("aria-label", tr("Match"));
  select.append(new Option(titles[0], "all"), new Option(titles[1], "any"));
  select.value = group.any ? "any" : "all";
  select.addEventListener("change", () => (group.any = select.value === "any"));
  return select;
}

function labeled(label, action) {
  const node = button(label, action, "rufin-list-add-symbolic", "smart-add");
  node.append(document.createTextNode(label));
  return node;
}

function showRules() {
  $("server-smart-match").replaceChildren(
    el("span", "", tr("Match")),
    matchSelect(rules.root, [tr("all"), tr("any")]),
    el("span", "", tr("of these rules")),
  );
  const host = $("server-smart-rules");
  host.replaceChildren(...rules.root.members.map((member, index) => memberRow(rules.root, index, member)));
  host.hidden = !host.childElementCount;
}

function memberRow(parent, index, member) {
  if (member.Rule) return ruleRow(member.Rule, (rule) => {
    if (rule) parent.members[index] = { Rule: rule };
    else parent.members.splice(index, 1);
  });
  const group = member.Group;
  const box = el("div", "smart-group");
  const head = el("div", "smart-group-head");
  head.append(
    matchSelect(group, [tr("All"), tr("Any")]),
    el("span", "", tr("of these")),
    button(tr("Remove group"), () => {
      parent.members.splice(index, 1);
      showRules();
    }, "rufin-list-remove-symbolic"),
  );
  const members = el("div", "smart-rules");
  members.append(...group.members.map((inner, at) => memberRow(group, at, inner)));
  const adds = el("div", "smart-adds");
  adds.append(
    labeled(tr("Add rule"), () => {
      group.members.push(firstRule());
      showRules();
    }),
    labeled(tr("Add group"), () => {
      group.members.push({ Group: { any: false, members: [firstRule()] } });
      showRules();
    }),
  );
  box.append(head, members, adds);
  return box;
}

// A rule's field, operator, value and remove; `replace` takes the changed rule, or none to
// remove it.
function ruleRow(rule, replace) {
  const row = el("div", "smart-rule");
  const field = fieldOf(rule.field);
  const fields = el("select", "smart-field");
  fields.setAttribute("aria-label", tr("Field"));
  let section = null;
  for (const choice of catalog.fields) {
    if (!choice.section) {
      fields.append(new Option(choice.title, choice.key));
      continue;
    }
    if (choice.section !== section?.label) {
      section = el("optgroup");
      section.label = choice.section;
      fields.append(section);
    }
    section.append(new Option(choice.title, choice.key));
  }
  fields.value = rule.field;
  fields.addEventListener("change", () => {
    replace(ruleOn(fields.value).Rule);
    showRules();
  });
  const operators = el("select", "smart-operator");
  operators.setAttribute("aria-label", tr("Condition"));
  operators.append(...(field?.operators ?? []).map((operator) => new Option(operator.title, operator.key)));
  operators.value = rule.operator;
  const operator = operatorOf(field, rule.operator);
  operators.addEventListener("change", () => {
    const next = operatorOf(field, operators.value);
    const kept = operator?.value === next.value;
    replace({ ...rule, operator: next.key, value: kept ? rule.value : firstValue(next.value) });
    showRules();
  });
  const value = el("div", "smart-value");
  value.append(...valueControls(rule, field, operator?.value ?? "None"));
  row.append(fields, operators, value, button(tr("Remove rule"), () => {
    replace(null);
    showRules();
  }, "rufin-list-remove-symbolic"));
  return row;
}

// Stars for a rating, whose value counts `units` to a star.
const stars = (value, units, set) =>
  ratingRow({ rating: Math.round((value * 2) / units), half: units >= 2, set: (half) => set((half * units) / 2) });

// The value's entries for its kind. Edits change the rule in place; the row stays.
function valueControls(rule, field, kind) {
  const set = (value) => (rule.value = value);
  const input = (initial, label, store, type = "text") => {
    const node = el("input");
    node.type = type;
    node.value = initial;
    if (type === "date") node.placeholder = "YYYY-MM-DD";
    node.setAttribute("aria-label", label);
    node.addEventListener("input", () => store(type === "number" ? node.valueAsNumber : node.value));
    return node;
  };
  const number = (initial, label, store) => input(String(initial), label, (entered) => Number.isFinite(entered) && store(entered), "number");
  const units = field?.star_units;
  switch (kind) {
    case "Text":
      return [input(rule.value.Text, field.title, (text) => set({ Text: text }))];
    case "Number":
    case "Days": {
      const control = units
        ? stars(rule.value.Number, units, (count) => set({ Number: count }))
        : number(rule.value.Number, field.title, (count) => set({ Number: count }));
      return kind === "Days" ? [control, el("span", "smart-unit", tr("days"))] : [control];
    }
    case "NumberRange": {
      const range = () => rule.value.NumberRange;
      const end = (key) => (count) => set({ NumberRange: { ...range(), [key]: count } });
      return units
        ? [stars(range().min, units, end("min")), el("span", "smart-unit", tr("to")), stars(range().max, units, end("max"))]
        : [number(range().min, tr("Minimum"), end("min")), el("span", "smart-unit", tr("to")), number(range().max, tr("Maximum"), end("max"))];
    }
    case "Date":
      return [input(rule.value.Date, field.title, (date) => set({ Date: date }), "date")];
    case "DateRange": {
      const range = () => rule.value.DateRange;
      return [
        input(range().start, tr("Minimum"), (start) => set({ DateRange: { ...range(), start } }), "date"),
        el("span", "smart-unit", tr("to")),
        input(range().end, tr("Maximum"), (end) => set({ DateRange: { ...range(), end } }), "date"),
      ];
    }
    case "Bool": {
      const select = el("select");
      select.setAttribute("aria-label", field.title);
      select.append(new Option(tr("Yes"), "true"), new Option(tr("No"), "false"));
      select.value = String(rule.value.Bool);
      select.addEventListener("change", () => set({ Bool: select.value === "true" }));
      return [select];
    }
    case "Period": {
      const period = () => rule.value.Period;
      const unit = el("select");
      unit.setAttribute("aria-label", tr("Unit"));
      unit.append(...PERIODS.map(([value, title]) => new Option(tr(title), value)));
      unit.value = period().unit;
      unit.addEventListener("change", () => set({ Period: { ...period(), unit: unit.value } }));
      return [number(period().count, field.title, (count) => set({ Period: { ...period(), count: Math.max(1, Math.round(count)) } })), unit];
    }
    case "Choice": {
      // The server's values of a tag, or its playlists; a rule with none yet takes the first.
      const select = el("select");
      select.setAttribute("aria-label", field.title);
      select.append(...field.choices.map((choice) => new Option(choice.title, choice.key)));
      if (rule.value.Choice && !field.choices.some((choice) => choice.key === rule.value.Choice))
        select.append(new Option(rule.value.Choice, rule.value.Choice));
      if (!rule.value.Choice && field.choices.length) set({ Choice: field.choices[0].key });
      select.value = rule.value.Choice;
      select.addEventListener("change", () => set({ Choice: select.value }));
      return [select];
    }
    default:
      return [];
  }
}

// The sort rows: Sort by, then Then by, each with its direction and remove.
function showSorts() {
  $("server-smart-sorts").replaceChildren(...rules.sort.map((sort, index) => {
    const row = el("div", "pref-row");
    const select = el("select");
    select.setAttribute("aria-label", index ? tr("Then by") : tr("Sort by"));
    select.append(...catalog.sorts.map((choice) => new Option(choice.title, choice.key)));
    select.value = sort.field;
    select.addEventListener("change", () => {
      sort.field = select.value;
      showSorts();
    });
    const direction = button(tr("Change sort order"), () => {
      sort.descending = !sort.descending;
      showSorts();
    }, sort.descending ? "rufin-sort-name-descending-symbolic" : "rufin-sort-name-symbolic");
    direction.setAttribute("aria-pressed", String(sort.descending));
    direction.disabled = sort.field === "random";
    row.append(
      el("span", "pref-label", index ? tr("Then by") : tr("Sort by")),
      select,
      direction,
      button(tr("Remove sort"), () => {
        rules.sort.splice(index, 1);
        showSorts();
      }, "rufin-list-remove-symbolic"),
    );
    return row;
  }));
}

function init() {
  $("server-smart-name").addEventListener("input", validate);
  $("server-smart-limit").addEventListener("input", validate);
  $("server-smart-limit-unit").addEventListener("change", validate);
  $("server-smart-add-rule").addEventListener("click", () => {
    rules.root.members.push(firstRule());
    showRules();
  });
  $("server-smart-add-group").addEventListener("click", () => {
    rules.root.members.push({ Group: { any: false, members: [firstRule()] } });
    showRules();
  });
  $("server-smart-add-sort").addEventListener("click", () => {
    rules.sort.push({ field: catalog.sorts[0].key, descending: false });
    showSorts();
  });
  $("server-smart-dialog").addEventListener("close", () => {
    lifetime?.abort();
    picture?.restore();
  });
  $("server-smart-form").addEventListener("submit", (event) => {
    event.preventDefault();
    run(async () => {
      if ($("server-smart-save").disabled) return;
      $("server-smart-save").disabled = true;
      try {
        const name = $("server-smart-name").value.trim();
        const edited = { ...rules, limit: limitValue() };
        const visible = $("server-smart-public-row").hidden ? null : $("server-smart-public").checked;
        if (editing.id == null) {
          await api("/playlists", "POST", { name, source: editing.source, public: visible, rules: edited, uris: [] });
        } else {
          const changedRules = JSON.stringify(edited) !== JSON.stringify(saved);
          await api("/playlists", "PATCH", {
            id: editing.id,
            name: name !== editing.name ? name : null,
            public: visible != null && visible !== editing.visible ? visible : null,
            picture: await picture?.change(),
            rules: changedRules ? edited : null,
          });
        }
        $("server-smart-dialog").close();
      } finally {
        validate();
      }
    });
  });
}

export { openServerSmart, init };
