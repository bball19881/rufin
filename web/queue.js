import { tr } from "./ui.js";
import { api, state } from "./connection.js";

import { openLinks, removeEntries, rowMenu } from "./library.js";

import { openName, showMenu, showPlaylistPicker } from "./menus.js";

import { $, button, calm, el, icon, run, time } from "./ui.js";
import { decorate } from "./rooms.js";
import {
  bindDrag,
  acceptsMedia,
  draggedMedia,
  mediaSelection,
  queueMedia,
} from "./drag.js";

let queueSelection = null;

let latestQueue;
let rendered = "";

const savedQueueLimit = Number(localStorage.getItem("rufin-queue-limit"));

// Up next's two modes: Search lists the whole queue's rows that hold what is typed, as GTK's does,
// whatever the Show limit; Select marks rows by position for the selection's bar.
let searching = null;
let marked = null;
// The search's rows so far, read a page at a time as the list scrolls, and the read under way.
let found = null;
let searchRead = null;
let searchTimer = 0;

async function search(reset) {
  const query = searching?.trim() ?? "";
  if (reset) {
    searchRead?.abort();
    searchRead = null;
  } else if (searchRead || !found || found.rows.length >= found.total) return;
  if (!query) {
    found = null;
    return showQueue(latestQueue);
  }
  const read = (searchRead = new AbortController());
  const offset = reset ? 0 : found.rows.length;
  const page = await api(`/queue/search?${new URLSearchParams({ q: query, offset })}`, "GET", undefined, read.signal).finally(() => {
    if (searchRead === read) searchRead = null;
  });
  if (read.signal.aborted) return;
  found = { query, total: page.total, rows: reset ? page.rows : [...found.rows, ...page.rows] };
  showQueue(latestQueue);
}

function searchSoon() {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(() => run(() => search(true)), 150);
}

// Each tab is one page under the tabs, all in the same place; a switch crossfades the two pages in
// 180 ms, as Android's QueueMode fades, with nothing moving.
const FADE = { duration: 180, easing: "ease-out" };
const fadeIn = (...nodes) => {
  if (!calm()) for (const node of nodes) node.animate([{ opacity: 0 }, { opacity: 1 }], FADE);
};

function setQueueTab(tab) {
  const panel = $("queue-panel");
  if (panel.dataset.tab === tab) return;
  if (tab !== "upnext") leaveSelect();
  const page = (name) => ({ upnext: $("queue-page"), chat: $("room-chat"), queues: $("queue-history") })[name];
  const from = page(panel.dataset.tab), to = page(tab);
  if (!calm() && from.parentElement === panel && to.parentElement === panel) {
    from.toggleAttribute("data-leaving", true);
    from.animate([{ opacity: 1 }, { opacity: 0 }], FADE).finished.finally(() => from.removeAttribute("data-leaving"));
    fadeIn(to);
  }
  panel.dataset.tab = tab;
  for (const node of $("queue-tabs").querySelectorAll("[data-tab]")) node.setAttribute("aria-selected", String(node.dataset.tab === tab));
  $("queue-page").hidden = tab !== "upnext";
  $("room-chat").hidden = tab !== "chat";
  $("queue-history").hidden = tab !== "queues";
  panel.dispatchEvent(new CustomEvent("queuetab", { detail: tab }));
}

function showSearch(on) {
  searching = on ? "" : null;
  found = null;
  searchRead?.abort();
  $("queue-head").toggleAttribute("data-searching", on);
  $("queue-search-field").hidden = !on;
  $("queue-search-open").setAttribute("aria-pressed", String(on));
  $("queue-search").value = "";
  if (on) $("queue-search").focus();
  rendered = "";
  showQueue(latestQueue);
}

function showMarks() {
  const count = marked?.size ?? 0;
  $("queue-selected").textContent = tr("{count} selected", { count });
  for (const node of $("queue").querySelectorAll(".queue-row")) {
    const on = !!marked?.has(Number(node.dataset.position));
    node.classList.toggle("marked", on);
    node.querySelector(".queue-mark")?.setAttribute("aria-pressed", String(on));
  }
  for (const node of $("queue-select-bar").querySelectorAll("button")) node.disabled = !count;
}

function enterSelect() {
  if (searching !== null) showSearch(false);
  marked = new Set();
  $("queue-panel").toggleAttribute("data-selecting", true);
  $("queue-head").hidden = true;
  $("queue-select-head").hidden = false;
  $("queue-select-bar").hidden = false;
  fadeIn($("queue-select-head"), $("queue-select-bar"));
  rendered = "";
  showQueue(latestQueue);
  showMarks();
}

function leaveSelect() {
  if (!marked) return;
  marked = null;
  $("queue-panel").removeAttribute("data-selecting");
  $("queue-head").hidden = false;
  $("queue-select-head").hidden = true;
  $("queue-select-bar").hidden = true;
  fadeIn($("queue-head"));
  rendered = "";
  showQueue(latestQueue);
}

// Moves the marked rows one place up or down, together, and keeps them marked where they land.
function moveMarked(down) {
  const positions = [...marked].sort((a, b) => a - b);
  if (!positions.length) return;
  const first = positions[0], last = positions.at(-1), total = latestQueue?.total ?? 0;
  if (down ? last + 1 >= total : first === 0) return;
  const start = down ? last + 2 - positions.length : first - 1;
  marked = new Set(positions.map((_, index) => start + index));
  run(() => api("/queue/reorder", "POST", { positions, ...(down ? { after: last + 1 } : { before: first - 1 }) }));
}

// Every tab names itself while the names fit the row; where they do not, the tabs that are not
// open keep only their icon, with the name as their tooltip.
function fitTabs() {
  const tabs = $("queue-tabs");
  if (!tabs.offsetWidth) return;
  tabs.removeAttribute("data-compact");
  tabs.toggleAttribute("data-compact", tabs.scrollWidth > tabs.clientWidth);
}

function showQueue(value) {
  const previous = latestQueue?.window.find((row) => row.position === queueSelection);
  const selected = value?.window.find((row) => row.position === queueSelection);
  if (previous?.track.uri !== selected?.track.uri) queueSelection = null;
  // A changed queue is searched again, so the rows' places stay true.
  if (value && value !== latestQueue && searching?.trim()) searchSoon();
  latestQueue = value;
  if (!value) {
    rendered = "";
    $("queue-loading").hidden = true;
    return;
  }
  const limit = Number($("queue-limit").value);
  const start = Math.max(
    0,
    Math.min(
      value.window.length - limit,
      (value.current_index ?? 0) - value.offset - Math.floor(limit / 2),
    ),
  );
  const result = {
    ...value,
    offset: value.offset + start,
    window: value.window.slice(start, start + limit),
  };
  $("queue-loading").hidden = !result.loading;
  const existing = [...$("queue").children];
  const hideRows =
    result.loading &&
    !existing.some(
      (node) => Number(node.dataset.position) === result.current_index,
    );
  $("queue").style.visibility = hideRows ? "hidden" : "";
  $("queue-count").style.visibility = result.loading ? "hidden" : "";
  if (result.loading) {
    for (const node of existing)
      node.classList.toggle(
        "current",
        Number(node.dataset.position) === result.current_index,
      );
    return;
  }
  $("queue-count").textContent = value.total_text;
  // Searching lists the search's rows, once its first page has come.
  const query = searching?.trim() ?? "";
  if (query) {
    if (found?.query !== query) return;
    result.offset = 0;
    result.window = found.rows;
  }
  const key = JSON.stringify([result.offset, result.window, query, !!marked]);
  if (rendered === key) {
    for (const node of existing) {
      const current = Number(node.dataset.position) === result.current_index;
      node.classList.toggle("current", current);
      const selected = Number(node.dataset.position) === queueSelection;
      node.classList.toggle("selected", selected);
      node.querySelector(".queue-select")?.setAttribute("aria-pressed", String(selected));
      const number = node.querySelector(".number");
      if (number)
        number.textContent = current ? "▶" : String(Number(node.dataset.position) + 1);
    }
    if (marked) showMarks();
    return;
  }
  rendered = key;
  $("queue").replaceChildren();
  if (!result.window.length) {
    $("queue").append(el("li", "empty-note", query ? tr("No results") : tr("Your queue is empty.")));
    return;
  }
  for (const row of result.window) {
    const li = el("li", "queue-row");
    li.dataset.position = row.position;
    li.draggable = true;
    li.classList.toggle("current", row.position === result.current_index);
    const open = button(
      tr("Select {title}", { title: row.track.title }),
      () => {
        if (marked) return toggleMark(row.position);
        queueSelection = row.position;
        document.querySelectorAll(".queue-row").forEach((item) => {
          item.classList.toggle(
            "selected",
            Number(item.dataset.position) === row.position,
          );
          item
            .querySelector(".queue-select")
            .setAttribute(
              "aria-pressed",
              String(Number(item.dataset.position) === row.position),
            );
        });
      },
      null,
      "queue-select",
    );
    open.replaceChildren(el("strong", "", row.track.title || tr("Untitled")));
    const metadata = el("div", "queue-track");
    // A radio station that announces no song shows its genres here, or nothing.
    const artist = button(
      row.track.artist,
      () => openLinks(row.track, "artist", artist),
      null,
      "metadata-link queue-artist",
    );
    if (row.track.video) {
      const mark = icon("rufin-video-x-generic-symbolic");
      mark.classList.add("video-mark");
      mark.role = "img";
      mark.ariaHidden = "false";
      mark.ariaLabel = mark.title = tr("Video");
      metadata.append(open, mark, artist);
    } else metadata.append(open, artist);
    open.setAttribute("aria-pressed", String(queueSelection === row.position));
    li.classList.toggle("selected", queueSelection === row.position);
    open.addEventListener("dblclick", () =>
      run(() => api("/queue/activate", "POST", { position: row.position })),
    );
    open.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        event.stopPropagation();
        run(() => api("/queue/activate", "POST", { position: row.position }));
      }
    });
    const showActions = (anchor, event) => showQueueMenu(row, anchor, event);

    li.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      open.click();
      run(() => showActions(li, event));
    });
    const menu = button(tr("More actions"), () => showActions(menu), "rufin-view-more-symbolic");
    menu.setAttribute("aria-haspopup", "menu");
    const number = el("span", "number", row.position === result.current_index ? "▶" : String(row.position + 1));
    // The fullscreen queue's rows end with the duration; the sidebar's show none.
    const duration = el("time", "queue-duration", row.track.duration_ms ? time(row.track.duration_ms) : "");
    if (marked) {
      // Select mode's round mark, in front of the row.
      const mark = el("button", "queue-mark");
      mark.type = "button";
      mark.setAttribute("aria-label", tr("Select {title}", { title: row.track.title }));
      mark.setAttribute("aria-pressed", "false");
      mark.addEventListener("click", () => toggleMark(row.position));
      li.append(mark, number, metadata, duration);
    } else li.append(number, metadata, duration, menu);
    bindDrag(
      li,
      () => ({
        ...mediaSelection("track", row.track),
        queuePositions: [row.position],
      }),
    );
    li.addEventListener("dragover", (event) => {
      if (!acceptsMedia(event)) return;
      event.preventDefault();
      li.classList.add("drag-over");
    });
    li.addEventListener("dragleave", () => li.classList.remove("drag-over"));
    li.addEventListener("drop", (event) => {
      if (!acceptsMedia(event)) return;
      event.preventDefault();
      event.stopPropagation();
      li.classList.remove("drag-over");
      const rect = li.getBoundingClientRect();
      dropMedia(
        event.clientY < rect.top + rect.height / 2
          ? { before: row.position }
          : { after: row.position },
      );
    });
    li.dataset.uri = row.track.uri;
    decorate(li, row.track);
    $("queue").append(li);
  }
  if (marked) showMarks();
}

function toggleMark(position) {
  if (marked.has(position)) marked.delete(position);
  else marked.add(position);
  showMarks();
}

// A queue entry's menu: core's track menu, as GTK's: unshuffled plays move the entry; shuffled
// ones play its track.
function showQueueMenu(row, anchor, event) {
  const position = { position: row.position };
  const play = (mode, shuffled) => {
    if (shuffled) return api("/queue", "POST", { uris: [row.track.uri], mode, shuffled });
    if (mode === "next") return api("/queue/next", "POST", position);
    if (mode === "append") return api("/queue/reorder", "POST", { positions: [row.position], before: null });
    return api("/queue/activate", "POST", position);
  };
  const queue = () => api("/queue/item", "DELETE", position);
  // A track that plays from a writable playlist leaves it, as GTK's.
  const listed = row.playlist_entry;
  const entry = listed && [
    tr("Remove from {playlist}", { playlist: listed.name }),
    () => removeEntries(listed.playlist, listed.name, { entries: [listed.entry] }),
  ];
  showMenu(rowMenu(row.track, "track", { uris: [row.track.uri] }, play, { queue, entry }), anchor, event);
}

function init() {
  $("queue").addEventListener("dragover", (event) => {
    if (acceptsMedia(event)) event.preventDefault();
  });
  $("queue").addEventListener("drop", (event) => {
    if (!acceptsMedia(event)) return;
    event.preventDefault();
    dropMedia({});
  });
  $("queue-limit").value = [5, 10, 25, 50, 100].includes(savedQueueLimit)
    ? String(savedQueueLimit)
    : "5";
  $("clear-queue").addEventListener("click", () =>
    run(() => api("/queue", "DELETE")),
  );
  new ResizeObserver(fitTabs).observe($("queue-tabs"));
  new MutationObserver(fitTabs).observe($("queue-tabs"), { attributeFilter: ["hidden", "aria-selected"], subtree: true });
  for (const tab of $("queue-tabs").querySelectorAll("[data-tab]"))
    tab.addEventListener("click", () => setQueueTab(tab.dataset.tab));
  $("queue-search-open").addEventListener("click", () => showSearch(searching === null));
  $("queue-search").addEventListener("input", () => {
    searching = $("queue-search").value;
    searchSoon();
  });
  $("queue").addEventListener("scroll", () => {
    const list = $("queue");
    if (found && list.scrollTop + list.clientHeight >= list.scrollHeight - 48) run(() => search(false));
  });
  $("queue-search").addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    showSearch(false);
    $("queue-search-open").focus();
  });
  // More: Select, Create a playlist from queue and Scroll to current item.
  $("queue-more").addEventListener("click", () => {
    const filled = (latestQueue?.total ?? 0) > 0;
    showMenu([
      [tr("Select"), enterSelect, "rufin-selection-mode-symbolic", undefined, false, !filled],
      [tr("Create a playlist from queue"), () => run(() => openName({ queue: true })), "rufin-playlists-symbolic",
        undefined, false, !filled],
      [tr("Scroll to current item"), () => $("queue").querySelector(".current")
        ?.scrollIntoView({ block: "nearest", behavior: calm() ? "auto" : "smooth" }), "rufin-find-location-symbolic",
        undefined, false, latestQueue?.current_index == null],
    ], $("queue-more"));
  });
  $("queue-select-leave").addEventListener("click", leaveSelect);
  // Every row of the queue, loaded or not.
  $("queue-select-all").addEventListener("click", () => {
    marked = new Set(Array.from({ length: latestQueue?.total ?? 0 }, (_, position) => position));
    showMarks();
  });
  for (const node of $("queue-select-bar").querySelectorAll("[data-queue-move]"))
    node.addEventListener("click", () => moveMarked(node.dataset.queueMove === "down"));
  $("queue-add-to").addEventListener("click", () => {
    const queue = [...marked].sort((a, b) => a - b);
    if (queue.length) showPlaylistPicker({ queue }, $("queue-add-to"));
  });
  $("queue-remove").addEventListener("click", () => {
    const positions = [...marked];
    marked = new Set();
    showMarks();
    run(() => api("/queue/item", "DELETE", { positions }));
  });
  $("queue-limit").addEventListener("change", () => {
    localStorage.setItem("rufin-queue-limit", $("queue-limit").value);
    showQueue(latestQueue);
  });
}

function dropMedia(position) {
  const payload = draggedMedia();
  run(async () => {
    const media = await payload;
    if (media.queuePositions) {
      if (!media.queuePositions.includes(position.before ?? position.after)) {
        queueSelection = null;
        await api("/queue/reorder", "POST", {
          positions: media.queuePositions,
          ...position,
        });
      }
    } else await queueMedia(media, "insert", position);
  });
}

export { showQueue, showQueueMenu, setQueueTab, init };
