// The queue panel's Queues tab: the queues to bring back.
import { api, session } from "./connection.js";
import { setQueueTab } from "./queue.js";
import { $, button, cover, el, icon, notice, run, tr } from "./ui.js";

// The tab's reads and covers, while it shows.
let shown = null;

function close() {
  shown?.abort();
  shown = null;
}

// A queue brought back plays in Up next.
async function restore(id) {
  await api("/queue/history/restore", "POST", id);
  setQueueTab("upnext");
}

function text(title, subtitle) {
  const node = el("span", "history-text");
  node.append(el("strong", "", title), el("small", "", subtitle));
  return node;
}

// A past queue, or another device's: the cover of the song it stopped at on a small pile.
function queueRow(row, signal) {
  const node = el("button", "history-row");
  node.type = "button";
  const picture = el("span", "cover");
  picture.append(icon("rufin-symbolic"));
  if (row.track) void cover(picture, row.track.uri, signal, row.track.artwork_previews?.[0]).catch(() => {});
  const pile = el("span", "history-pile");
  pile.append(picture);
  node.append(pile, text(row.title, row.subtitle), el("span", "history-when", row.when));
  node.addEventListener("click", () => run(() => restore(row.id)));
  return node;
}

// A server that keeps a queue: what it keeps, and the two things done with it.
function serverRow(row, group, signal) {
  const node = el("div", "history-row server");
  const picture = el("span", "history-server");
  picture.append(row.image ? Object.assign(el("img", "source-icon"), { alt: "", src: row.image }) : icon(row.icon));
  const open = button(
    tr("Restore queue from server"),
    () => restore({ kind: "server", source: row.source }),
    "rufin-import-symbolic",
  );
  open.disabled = !row.restore;
  const save = button(
    tr("Save queue to server"),
    async () => {
      save.disabled = true;
      try {
        const { note } = await api("/queue/history/save", "POST", { source: row.source });
        if (note) notice(note);
      } finally {
        save.disabled = false;
      }
      showServers(group, await api("/queue/history/servers", "GET", undefined, signal), signal);
    },
    "rufin-document-send-symbolic",
  );
  save.disabled = !row.save;
  if (!row.save && row.refusal) save.title = row.refusal;
  node.append(picture, text(row.name, row.subtitle), open, save);
  return node;
}

function showServers(group, rows, signal) {
  group.replaceChildren(...rows.map((row) => serverRow(row, group, signal)));
}

async function open() {
  const page = new AbortController();
  const signal = AbortSignal.any([session.signal, page.signal]);
  close();
  shown = page;
  const history = await api("/queue/history", "GET", undefined, signal);
  // A session that ends takes its history with it.
  session.signal.addEventListener("abort", close, { once: true, signal: page.signal });
  const group = (rows) => {
    const node = el("div", "history-group");
    node.append(...rows.map((row) => queueRow(row, signal)));
    return node;
  };
  const servers = el("div", "history-group");
  showServers(servers, history.servers, signal);
  const sections = [
    [tr("On other devices"), group(history.devices)],
    [tr("On servers"), servers],
    [tr("This device"), group(history.queues)],
  ].flatMap(([caption, rows]) => (rows.childElementCount ? [el("h3", "history-caption", caption), rows] : []));
  if (!sections.length) {
    const empty = el("div", "empty");
    empty.append(
      icon("rufin-history-symbolic"),
      el("h2", "", tr("No earlier queues")),
      el("p", "", tr("A queue you replace or clear is kept here.")),
    );
    sections.push(empty);
  }
  $("queue-history-list").replaceChildren(...sections);
  $("queue-history-list").scrollTop = 0;
  // A server's row says what the server keeps once it answered.
  if (history.servers.length)
    showServers(servers, await api("/queue/history/servers", "GET", undefined, signal), signal);
}

function init() {
  $("queue-panel").addEventListener("queuetab", (event) => {
    if (event.detail === "queues") run(open);
    else close();
  });
}

export { init };
