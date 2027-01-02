/** The registrations page with its search, and the page that adds one. */

import { get, post, repeat, report } from "./api.js";
import { el, icon, refresh, replaceAddress, show } from "./dom.js";
import { doing, hasProblem, ordered, placeOf, registrationName, registrationRow } from "./jobs.js";
import { isRunning, latest, showResult } from "./operation.js";
import { gather, isFleet, missingLine, placeOfKey, places } from "./servers.js";
import { errorText, SERVERS, t } from "./texts.js";

const WAIT = 2000;

/** The texts of a new registration that may be left out. */
const OPTIONS = ["name", "labels", "runner_group", "registration", "work"];

const FLAGS = ["replace", "no_default_labels", "ephemeral", "disable_update"];

/** The options that only GitHub has. */
const GITHUB_ONLY = ["runner_group", "work", "no_default_labels", "disable_update"];

/** The controls that have a value before anything is typed. */
const CHOSEN = ["server_type", "kind"];

const EXAMPLES = {
  github: "https://github.com/owner/repo",
  gitea: "https://gitea.example.com/owner/repo",
  forgejo: "https://forgejo.example.com/owner/repo",
};

/**
 * Whether `server` has the option `key` for a token of the kind `kind`. A
 * runner that was made on Forgejo has a UUID and a name there already.
 */
function has(server, kind, key) {
  const isMade = server === "forgejo" && kind === "token";
  if (key === "uuid" || key === "name") {
    return isMade === (key === "uuid");
  }
  return isGitHub(server) || !GITHUB_ONLY.includes(key);
}

export function isGitHub(server) {
  return (server ?? "github") === "github";
}

/**
 * The text `key` for `server`: its own one, the one of every server beside
 * GitHub, or the one of all.
 */
export function textFor(server, key) {
  const names = [`${key}.${server}`, ...(isGitHub(server) ? [] : [`${key}.own`]), key];
  const name = names.find((name) => t(name) !== undefined);
  return t(name, { server: SERVERS[server] });
}

/**
 * The body of a request with one token, of the kind that `values` names, and
 * without the options that the server does not have.
 */
export function requestOf(values) {
  const { kind, token, ...rest } = Object.fromEntries(values);
  const given = Object.entries(rest).filter(
    ([key, value]) => value && has(rest.server_type, kind, key),
  );
  return { ...Object.fromEntries(given), ...(token && { [kind]: token }) };
}

/** A control: its element and the functions that read and write its value. */
export function control(element) {
  const property = element.type === "checkbox" ? "checked" : "value";
  const write = (value) => {
    element[property] = value;
  };
  return { element, read: () => element[property], write };
}

function textInput(id, attributes = {}) {
  return control(el("input", { id, spellcheck: "false", autocomplete: "off", ...attributes }));
}

/**
 * The controls for the kind of the token and the token. The browser must not
 * fill in the password of this page, which would go to the server then.
 */
export function tokenControls(id, own, on = {}) {
  const kinds = [
    ["token", t(own)],
    ["pat", t("token.pat")],
  ];
  const items = kinds.map(([value, text]) => el("option", { value }, text));
  const secret = { type: "password", autocomplete: "new-password", required: true };
  return [
    ["kind", control(el("select", { id: `${id}-kind`, on }, ...items))],
    ["token", textInput(`${id}-token`, secret)],
  ];
}

export function readAll(controls) {
  return new Map([...controls].map(([key, { read }]) => [key, read()]));
}

function row(label, about, { element }) {
  const note = about && el("p", { class: "muted" }, t(about));
  const name = el("label", { for: element.id }, t(label));
  return el("div", { class: "setting" }, el("div", {}, name, note), element);
}

export function box(label, about, { element }) {
  return el(
    "div",
    { class: "check" },
    el("label", {}, element, t(label)),
    el("p", { class: "muted" }, t(about)),
  );
}

export function failureLine() {
  return el("p", { class: "failure", role: "alert", hidden: true });
}

/** Tells in `line` why a request was refused. */
export function fail(line, error) {
  if (error.code === "signed_out") {
    report(error);
    return;
  }
  line.textContent = errorText(error.code);
  line.hidden = false;
}

/** The choice of the server that gets the registration; each has its own page. */
function placeRow(place) {
  const change = () => {
    location.hash = placeOfKey(select.value).href("/add");
  };
  const options = places()
    .filter(({ isConnected }) => isConnected)
    .map(({ key, name }) => el("option", { value: key, selected: key === place.key }, name));
  const select = el("select", { id: "add-place", on: { change } }, ...options);
  return isFleet() && row("add.place", null, { element: select });
}

/** The form for a new registration. */
class Addition {
  #place;
  #started;
  #controls;
  /** The id of the operation that this form started and that still runs. */
  #sent = null;
  /** The parts of the form by the key of the value they are for. */
  #parts = new Map();
  #failure = failureLine();
  #button = el("button", { class: "button primary" }, t("registrations.add"));

  /**
   * Adds to the server `place` and calls `started` with the operation that
   * the form starts.
   */
  constructor(place, started) {
    this.#place = place;
    this.#started = started;
    const servers = Object.entries(SERVERS).map(([value, name]) => el("option", { value }, name));
    const change = () => this.#show();
    this.#controls = new Map([
      ["server_type", control(el("select", { id: "add-server", on: { change } }, ...servers))],
      ["url", textInput("add-url", { type: "url", required: true })],
      ...tokenControls("add", "token.registration", { change }),
      ["uuid", textInput("add-uuid", { required: true })],
      ...OPTIONS.map((key) => [key, textInput(`add-${key}`)]),
      ...FLAGS.map((key) => [key, control(el("input", { id: `add-${key}`, type: "checkbox" }))]),
    ]);
    const made = (key) => this.#controls.get(key);
    const part = (key, shape) => {
      const element = shape(`add.${key}`, `add.about.${key}`, made(key));
      this.#parts.set(key, element);
      return element;
    };
    const rows = (keys, shape) => keys.map((key) => part(key, shape));
    const token = row("token", "add.about.token", made("token"));
    this.#parts.set("token", token);
    this.element = el(
      "form",
      { class: "settings-form", on: { submit: (event) => this.#submit(event) } },
      placeRow(place),
      row("add.server", null, made("server_type")),
      part("url", row),
      row("token.kind", null, made("kind")),
      part("uuid", row),
      token,
      el(
        "details",
        { class: "options" },
        el("summary", {}, t("registrations.options")),
        ...rows(OPTIONS, row),
        ...rows(FLAGS, box),
      ),
      this.#failure,
      el("div", { class: "settings-buttons" }, this.#button),
    );
    this.#show();
  }

  /** Shows what the chosen server has, with its texts. */
  #show() {
    const [server, kind] = ["server_type", "kind"].map((key) => this.#controls.get(key).read());
    const own = server === "forgejo" ? "token.runner" : "token.registration";
    this.#controls.get("kind").element.options[0].textContent = t(own);
    this.#controls.get("url").element.placeholder = EXAMPLES[server];
    for (const [key, element] of this.#parts) {
      element.hidden = !has(server, kind, key);
      // A control that is not shown must not keep the form from being sent.
      this.#controls.get(key).element.disabled = element.hidden;
      element.querySelector("p").textContent = textFor(server, `add.about.${key}`);
    }
  }

  /** What was typed, or null without anything. The token is apart. */
  unsaved() {
    const values = readAll(this.#controls);
    const secret = values.get("token");
    values.delete("token");
    const typed = [...values].some(([key, value]) => value && !CHOSEN.includes(key));
    return typed || secret ? { values, secret, sent: this.#sent } : null;
  }

  /** Puts back what `unsaved` gave. */
  fill({ values, secret, sent }) {
    this.#sent = sent;
    for (const [key, value] of [...values, ["token", secret ?? ""]]) {
      this.#controls.get(key).write(value);
    }
    this.#show();
    const options = this.element.querySelector("details");
    options.open = [...OPTIONS, ...FLAGS].some((key) => values.get(key));
  }

  /** Follows the operation; what was typed goes only when it was added. */
  update(operation) {
    this.#button.disabled = isRunning(operation);
    if (operation?.id !== this.#sent || isRunning(operation)) {
      return;
    }
    this.#sent = null;
    if (operation?.state === "done") {
      this.element.reset();
      this.#show();
    }
  }

  async #submit(event) {
    event.preventDefault();
    this.#failure.hidden = true;
    this.#button.disabled = true;
    try {
      const body = requestOf(readAll(this.#controls));
      const { operation } = await post(this.#place.api("/registrations/add"), body);
      this.#sent = operation.id;
      this.#started(operation);
    } catch (error) {
      this.#button.disabled = false;
      fail(this.#failure, error);
    }
  }
}

/** The registrations that are shown before the reader asks for more. */
const AT_ONCE = 50;

/** The groups that the list can be limited to. */
const GROUPS = {
  all: () => true,
  busy: ({ busy }) => busy,
  problems: hasProblem,
};

/** What the query `query` of the address asks for. */
export function askedFrom(query) {
  const values = new URLSearchParams(query);
  const group = values.get("show");
  return { group: Object.hasOwn(GROUPS, group) ? group : "all", text: values.get("q") ?? "" };
}

/** The registrations of the group `group` with `text` in a name or address. */
export function chosenOf(registrations, { group, text }) {
  const wanted = text.trim().toLowerCase();
  const { sorted } = ordered(registrations.filter(GROUPS[group]));
  return sorted.filter(({ name, url }) =>
    [name, placeOf(url)?.text ?? ""].some((one) => one.toLowerCase().includes(wanted)),
  );
}

/**
 * `registrations` as groups with the same address, in the order given. One
 * without an address is alone.
 */
export function together(registrations) {
  const groups = new Map();
  for (const one of registrations) {
    const key = one.url?.replace(/\/+$/, "").toLowerCase() ?? one;
    groups.set(key, [...(groups.get(key) ?? []), one]);
  }
  return [...groups.values()];
}

/** The state that a group of registrations is shown with, which is the worst one. */
export function stateOfGroup(group) {
  const [worst] = ordered(group).sorted;
  const dot = worst.busy && worst.link === "connected" ? "busy" : worst.link;
  return { dot, text: doing(worst) };
}

/**
 * The registrations of one address on more than one server as a row that
 * opens. `opened` has the addresses of the open ones.
 */
function groupRow(group, opened) {
  const [{ url }] = group;
  const [title] = registrationName(group[0]);
  const toggle = () => (details.open ? opened.add(url) : opened.delete(url));
  const names = group.map(({ place }) => place.name).join(", ");
  const count = t("servers.count", { count: group.length });
  const { dot, text } = stateOfGroup(group);
  const details = el(
    "details",
    { open: opened.has(url), on: { toggle } },
    el(
      "summary",
      { class: "row" },
      el("span", { class: `dot dot-${dot}`, "aria-hidden": "true" }),
      el(
        "span",
        { class: "row-main row-name" },
        title,
        el("span", { class: "muted", title: names }, count),
      ),
      el("span", { class: "row-state muted" }, text),
      icon("chevron"),
    ),
    el("ul", { class: "rows" }, ...group.map((one) => registrationRow(one, true))),
  );
  return el("li", { class: "row-group" }, details);
}

/** The part above the list that limits it; `changed` draws the list again. */
class Limits {
  #asked;
  #changed;
  #buttons = new Map();
  #input;

  constructor(query, changed) {
    this.#asked = askedFrom(query);
    this.#changed = changed;
    this.#input = el("input", {
      type: "search",
      value: this.#asked.text,
      placeholder: t("registrations.search"),
      "aria-label": t("registrations.search"),
      autocomplete: "off",
      spellcheck: "false",
      on: { input: () => this.#take({ text: this.#input.value }) },
    });
    for (const group of Object.keys(GROUPS)) {
      const click = () => this.#take({ group });
      this.#buttons.set(group, el("button", { type: "button", class: "chip", on: { click } }));
    }
    this.element = el(
      "div",
      { class: "limits" },
      this.#input,
      el("div", { class: "chips" }, ...this.#buttons.values()),
    );
  }

  get asked() {
    return this.#asked;
  }

  /** Counts the registrations of each group; an empty group is not offered. */
  update(registrations) {
    for (const [group, button] of this.#buttons) {
      const count = together(registrations.filter(GROUPS[group])).length;
      const isChosen = group === this.#asked.group;
      button.textContent = t(`registrations.show.${group}`, { count });
      button.hidden = count === 0 && !isChosen;
      button.setAttribute("aria-pressed", String(isChosen));
    }
  }

  #take(change) {
    this.#asked = { ...this.#asked, ...change };
    const { group, text } = this.#asked;
    const query = new URLSearchParams([
      ...(group === "all" ? [] : [["show", group]]),
      ...(text ? [["q", text]] : []),
    ]).toString();
    replaceAddress(query ? `#/registrations?${query}` : "#/registrations");
    this.#changed();
  }
}

/** The registrations that the reader asked for, as many as are shown. */
function listOf(registrations, asked, { most, more, opened }) {
  const chosen = together(chosenOf(registrations, asked));
  if (chosen.length === 0) {
    return registrations.length > 0
      ? [el("p", { class: "empty" }, t("registrations.no_match"))]
      : [
          el(
            "div",
            { class: "empty" },
            el("p", {}, t("registrations.none")),
            el("a", { class: "button", href: "#/accounts" }, t("registrations.connect")),
          ),
        ];
  }
  return [
    el("ul", { class: "rows" }, ...chosen.slice(0, most).map((group) =>
      group.length > 1 ? groupRow(group, opened) : registrationRow(group[0]),
    )),
    chosen.length > most &&
      el(
        "button",
        { type: "button", class: "button", on: { click: more } },
        t("registrations.more", { count: chosen.length - most }),
      ),
  ];
}

/** Shows the registrations that `query` asks for. */
export function registrationsView(root, signal, query) {
  const result = el("p", { class: "result", role: "status", hidden: true });
  const list = el("div", {});
  const lost = el("div", { class: "lost" });
  const opened = new Set();
  let registrations = [];
  let operation = null;
  let most = AT_ONCE;

  const draw = () => {
    limits.update(registrations);
    const more = () => {
      most += AT_ONCE;
      draw();
    };
    const shape = { most, more, opened };
    list.replaceChildren(...listOf(registrations, limits.asked, shape).filter(Boolean));
  };
  const limits = new Limits(query, () => {
    most = AT_ONCE;
    draw();
  });
  const title = el(
    "header",
    { class: "page-head" },
    el("h1", {}, t("menu.registrations")),
    el("a", { class: "button primary", href: "#/add" }, t("registrations.add")),
  );

  let shown = "";
  const load = async (place) => {
    const [status, answer] = await Promise.all([
      get(place.api("/status"), signal),
      get(place.api("/operation"), signal),
    ]);
    return { status, operation: answer.operation };
  };
  gather(signal, WAIT, load, (parts, missing) => {
    const [[, own]] = parts;
    registrations = parts.flatMap(([place, { status }]) =>
      status.registrations.map((one) => ({ ...one, place })),
    );
    operation = latest(operation, own.operation);
    showResult(result, ["update", "connect"].includes(operation?.kind) ? null : operation);
    refresh(lost, missingLine(missing));
    limits.element.hidden = registrations.length === 0;
    // The list stays as it is, with its focus, until something changes.
    const names = places().map(({ name }) => name);
    const next = JSON.stringify([registrations, names, document.documentElement.lang]);
    if (next !== shown) {
      shown = next;
      drawAgain();
    }
    if (!root.contains(list)) {
      show(root, title, result, lost, limits.element, list);
    }
  });
  /** Draws the list and gives the focus back to the row that had it. */
  function drawAgain() {
    const focused = list.contains(document.activeElement) ? document.activeElement : null;
    const href = focused?.getAttribute("href");
    const summaries = () => [...list.querySelectorAll("summary")];
    const text = summaries().includes(focused) && focused.textContent;
    draw();
    if (href) {
      list.querySelector(`a[href="${CSS.escape(href)}"]`)?.focus();
    } else if (text) {
      summaries().find(({ textContent }) => textContent === text)?.focus();
    }
  }
}

/**
 * Shows the form for a new registration on the server `place` with what was typed before, `kept`.
 * Returns the function that gives what is typed and not used, or null.
 */
export function additionView(root, signal, place, kept = null) {
  const result = el("p", { class: "result", role: "status", hidden: true });
  let operation = null;
  // Only what this page started, since the result of an older one is known.
  let started = null;
  const update = (next) => {
    operation = next;
    showResult(result, operation?.id === started || isRunning(operation) ? operation : null);
    form.update(operation);
  };
  const form = new Addition(place, (next) => {
    started = next.id;
    update(next);
    result.scrollIntoView({ block: "nearest" });
  });
  if (kept) {
    started = kept.sent;
    form.fill(kept);
  }
  const back = el("a", { class: "back", href: "#/registrations" }, t("menu.registrations"));
  show(root, back, el("h1", {}, t("registrations.add")), result, form.element);
  repeat(signal, WAIT, async () => {
    update(latest(operation, (await get(place.api("/operation"), signal)).operation));
  });
  return () => form.unsaved();
}
