/** The settings: the values of the config file and of each registration. */

import { accessPart } from "./access.js";
import { get, put, repeat, report } from "./api.js";
import { ask } from "./ask.js";
import { el, loading, replaceAddress, show } from "./dom.js";
import { HERE, isFleet, placeOfKey, places } from "./servers.js";
import { errorText, settingName, t } from "./texts.js";

const WAIT = 3000;

/** What the settings are about, in the order of the page. */
const GROUPS = [
  [
    "jobs",
    [
      "execution_mode",
      "default_image",
      "max_concurrent_jobs",
      "min_free_disk",
      "fork_pull_requests",
      "keep_workspace",
      "keep_workspace_fork_pull_requests",
    ],
  ],
  [
    "storage",
    [
      "cache_server",
      "cache_server_max_size",
      "cache_max_size",
      "history_max_days",
      "history_max_size",
    ],
  ],
  ["github", ["github_app_sync", "label", "reported_version"]],
  ["updates", ["auto_update", "update_url"]],
  ["network", ["web_listen", "web_url", "metrics_listen"]],
  ["log", ["log_level", "log_format"]],
  ["files", ["data_dir", "bin_link"]],
];

/** The group of the login, which has no settings of the config file. */
export const ACCESS = "access";

/** The settings that a group names. */
export const SETTINGS = GROUPS.flatMap(([, keys]) => keys);

/** The group of the setting `key`. */
export function groupOf(key) {
  return GROUPS.find(([, keys]) => keys.includes(key))?.[0] ?? "other";
}

/** The texts about a setting that waits for more than the next job. */
const LATER = new Map([
  ["restart", "settings.after_restart"],
  ["next_command", "settings.next_command"],
]);

/**
 * `settings` as pairs of a group and its settings, in the order of the page.
 * A setting that no group names is in the last one.
 */
export function grouped(settings) {
  const known = new Map(settings.map((setting) => [setting.key, setting]));
  const groups = GROUPS.map(([group, keys]) => {
    const found = keys.filter((key) => known.has(key)).map((key) => known.get(key));
    found.forEach(({ key }) => known.delete(key));
    return [group, found];
  });
  return [...groups, ["other", [...known.values()]]].filter(([, found]) => found.length > 0);
}

/** The values that a registration can have of its own. */
const FIELDS = [
  "execution_mode",
  "cpus",
  "memory",
  "cache_server",
  "fork_pull_requests",
  "keep_workspace",
  "keep_workspace_fork_pull_requests",
  "extra_env",
];

/** Those of them that are on or off. */
const SWITCHES = [
  "cache_server",
  "fork_pull_requests",
  "keep_workspace",
  "keep_workspace_fork_pull_requests",
];

/**
 * The part of `view` that one form changes: the values of `registration`, or
 * without a name the settings of the server. `place` is the server.
 */
export function partOf(view, registration, place = HERE) {
  const mode = view.settings.find(({ key }) => key === "execution_mode");
  // Its programs start on the member, so only the member itself changes them.
  const locked = place.isHere ? [] : ["extra_env"];
  const own = [...new Set([...view.registrations_locked, ...locked])];
  const modes = view.modes ?? mode?.kind.choice ?? [];
  return registration
    ? { ...view, modes, settings: [], registrations_locked: own, registrations: view.registrations.filter(({ name }) => name === registration) }
    : { ...view, modes, registrations: [] };
}

/** The kinds that the server takes as a number. */
const NUMBERS = ["days", "count"];

/** What a control holds, as the server takes it. */
function typed(kind, value) {
  if (kind === "optional_switch") {
    return value === "" ? null : value === "true";
  }
  if (!NUMBERS.includes(kind)) {
    return value;
  }
  // An empty text is no number; the server names the setting then.
  return value === "" ? null : Number(value);
}

function fieldsOf(view, registration, values) {
  return FIELDS.filter((field) => !view.registrations_locked.includes(field))
    .map((field) => [field, values.get(field) || null])
    .filter(([field, value]) => value !== registration[field]);
}

/**
 * What the reader changed in `view`, as the server takes it: only the values
 * that differ, since the file gets each value that is named. `settings` maps
 * a key to the value of its control, and `registrations` a name to a map of
 * its values.
 */
export function changeOf(view, { settings, registrations }) {
  const changed = view.settings
    .filter(({ locked }) => !locked)
    .map(({ key, kind, value }) => [key, value, typed(kind, settings.get(key))])
    .filter(([, value, next]) => value !== next)
    .map(([key, , next]) => [key, next]);
  const own = view.registrations
    .map((one) => [one.name, fieldsOf(view, one, registrations.get(one.name))])
    .filter(([, fields]) => fields.length > 0)
    .map(([name, fields]) => [name, Object.fromEntries(fields)]);
  return {
    revision: view.revision,
    settings: Object.fromEntries(changed),
    registrations: Object.fromEntries(own),
  };
}

function isEmpty({ settings, registrations }) {
  return Object.keys(settings).length + Object.keys(registrations).length === 0;
}

/**
 * The state to show what was typed on. After another change of the file this
 * is the old state, so that the server refuses to save over that change.
 */
export function stateFor(view, kept) {
  return kept && kept.view.revision !== view.revision ? kept.view : view;
}

/**
 * The questions before a change that can close this page to the reader. The
 * page of another server stays open.
 */
export function risksOf({ settings }, place = HERE) {
  return [
    place.isHere && "web_url" in settings && "settings.ask.web_url",
    place.isHere && settings.web_listen === "" && "settings.ask.web_listen",
  ].filter(Boolean);
}

/** The fields of a registration behind each other name in a refusal. */
const REFUSED = new Map([
  ["registration_limits", ["cpus", "memory"]],
  ["registration_execution_modes", ["execution_mode"]],
  ["registration_cache_servers", ["cache_server"]],
  ["registration_fork_pull_requests", ["fork_pull_requests"]],
  ["registration_keep_workspaces", ["keep_workspace"]],
  [
    "registration_keep_workspaces_fork_pull_requests",
    ["keep_workspace_fork_pull_requests"],
  ],
  ["registration_extra_env", ["extra_env"]],
]);

/**
 * Where the value is that the server refused with the name `key`: a setting,
 * or a field of a registration. Null when `change` has no value of that name
 * or more than one, since the server does not tell which of them it is.
 */
export function refusedValue(key, { settings, registrations }) {
  if (Object.hasOwn(settings, key)) {
    return { setting: key };
  }
  const names = REFUSED.get(key) ?? [key];
  const found = Object.entries(registrations).flatMap(([registration, values]) =>
    names
      .filter((field) => (values[field] ?? null) !== null)
      .map((field) => ({ registration, field })),
  );
  return found.length === 1 ? found[0] : null;
}

/** A control: its element and the functions that read and write its value. */
function control(element) {
  const write = (value) => {
    element.value = value;
  };
  return { element, read: () => element.value, write };
}

function readAll(controls) {
  return new Map([...controls].map(([key, { read }]) => [key, read()]));
}

/** Writes the values that have a control. */
function writeAll(controls, values) {
  for (const [key, value] of values) {
    controls.get(key)?.write(value);
  }
}

function choice(id, value, options, disabled) {
  const items = options.map(([name, text]) =>
    el("option", { value: name, selected: name === value }, text),
  );
  return control(el("select", { id, disabled }, ...items));
}

function onOrOff(id, value, disabled) {
  const element = el("input", { id, type: "checkbox", checked: value, disabled });
  const write = (isOn) => {
    element.checked = isOn;
  };
  return { element, read: () => element.checked, write };
}

/** On and off as values of a list, with their texts. */
function onOff() {
  return [
    ["true", t("settings.on")],
    ["false", t("settings.off")],
  ];
}

function settingControl(id, { key, kind, value, locked }) {
  if (kind.choice) {
    const options = kind.choice.map((name) => [name, name]);
    return choice(id, value, options, locked);
  }
  if (kind === "optional_switch") {
    const options = [["", t(`settings.unset.${key}`)], ...onOff()];
    return choice(id, String(value ?? ""), options, locked);
  }
  if (kind === "switch") {
    return onOrOff(id, value, locked);
  }
  const type = NUMBERS.includes(kind) ? "number" : "text";
  return control(el("input", { id, type, value, disabled: locked, spellcheck: "false" }));
}

/** The environment variables of a registration, a line for each. */
function variables(id, value, disabled) {
  const attributes = { id, disabled, rows: "3", placeholder: "NAME=value", spellcheck: "false" };
  return control(el("textarea", attributes, value));
}

/** The control for one value of a registration; `choices` are values with texts. */
function fieldControl(id, field, value, disabled, choices) {
  if (field === "extra_env") {
    return variables(id, value, disabled);
  }
  if (choices) {
    return choice(id, value, [["", t("settings.default")], ...choices], disabled);
  }
  const placeholder = t("settings.no_limit");
  return control(el("input", { id, value, disabled, placeholder, spellcheck: "false" }));
}

function lockNote(locked) {
  return locked && el("p", { class: "muted" }, t("settings.locked"));
}

function settingRow(id, { key, applies, locked }, { element }) {
  const text = t(`settings.about.${key}`);
  const about = text && el("p", { class: "muted" }, text);
  const later = LATER.has(applies) && el("p", { class: "muted" }, t(LATER.get(applies)));
  // The name in the config file is there for the reader who looks for it.
  const label = el("label", { for: id, title: key }, settingName(key));
  return el(
    "div",
    { class: "setting" },
    el("div", {}, label, about, later, lockNote(locked)),
    element,
  );
}

function fieldRow(id, field, { element }) {
  const about = field === "extra_env" && el("p", { class: "muted" }, t("settings.extra_env"));
  const label = el("label", { for: id, title: field }, settingName(field));
  return el(
    "div",
    { class: about ? "setting setting-wide" : "setting" },
    el("div", {}, label, about),
    element,
  );
}

/** The form for one state of the settings. */
class Form {
  #view;
  #page;
  #settings = new Map();
  #registrations = new Map();
  /** The part of the page and the button of each group of settings. */
  #groups = new Map();
  /** Takes back the mark of the value that was refused last. */
  #unmark = () => {};
  #failure = el("p", { class: "failure", role: "alert", hidden: true });
  #done = el("p", { role: "status" });
  #again = el(
    "button",
    { type: "button", class: "button", hidden: true, on: { click: () => this.#page.load() } },
    t("settings.reload"),
  );
  #button = el("button", { class: "button primary" }, t("settings.save"));
  /** The part of the page with the settings that one button saves. */
  #fields;

  /** `page` shows another state and ends the questions with its signal. */
  constructor(view, page) {
    this.#view = view;
    this.#page = page;
    const buttons = el("div", { class: "settings-buttons" }, this.#button, this.#again, this.#done);
    const parts = [
      ...grouped(view.settings).map(([group, settings]) => this.#group(group, settings)),
      ...view.registrations.map((registration) => this.#registration(registration)),
    ];
    this.#fields = el(
      "fieldset",
      { class: "settings", disabled: !view.writable },
      ...parts,
      el("p", { class: "muted settings-note" }, t("settings.running_jobs")),
      view.writable && el("div", { class: "settings-bar" }, this.#failure, buttons),
    );
    const access = this.#groups.size > 0 && page.place.isHere && this.#access();
    this.element = el(
      "form",
      {
        class: this.#groups.size > 0 ? "settings-form settings-wide" : "settings-form",
        autocomplete: "off",
        novalidate: true,
        on: { submit: (event) => this.#save(event) },
      },
      !view.writable && el("p", { class: "notice" }, t("error.read_only")),
      this.#restart(),
      el(
        "div",
        { class: this.#groups.size > 0 && "settings-parts" },
        this.#groups.size > 0 && this.#menu(),
        this.#fields,
        access,
      ),
    );
    this.#choose(page.group);
  }

  #menu() {
    const buttons = [...this.#groups.values()].map(({ button }) => button);
    return el("nav", { class: "settings-menu", "aria-label": t("menu.settings") }, ...buttons);
  }

  /** Shows the settings of the group `group`, or of the first one. */
  #choose(group) {
    const chosen = this.#groups.has(group) ? group : this.#groups.keys().next().value;
    for (const [name, { part, button }] of this.#groups) {
      part.hidden = name !== chosen;
      button.setAttribute("aria-pressed", String(name === chosen));
    }
    this.#fields.hidden = chosen === ACCESS;
    this.#page.group = chosen;
  }

  /** Brings the setting `key` into sight and gives it the focus. */
  find(key) {
    const element = this.#settings.get(key)?.element;
    element?.closest(".setting").classList.add("setting-found");
    element?.focus({ preventScroll: true });
    element?.scrollIntoView({ block: "center" });
  }

  /** Tells that this state is the saved one. */
  saved() {
    this.#button.focus({ preventScroll: true });
    this.#done.textContent = t("settings.saved");
  }

  /** What was typed and the state it was typed on, or null without a change. */
  unsaved() {
    const values = this.#values();
    return isEmpty(changeOf(this.#view, values)) ? null : { view: this.#view, values };
  }

  /** Puts back what `unsaved` gave. */
  fill({ settings, registrations }) {
    writeAll(this.#settings, settings);
    for (const [name, values] of registrations) {
      writeAll(this.#registrations.get(name) ?? new Map(), values);
    }
  }

  #restart() {
    const waiting = this.#view.needs_restart;
    const text = () => t("settings.restart", { names: waiting.map(settingName).join(", ") });
    const link = () => el("a", { href: this.#page.place.href("/system") }, t("restart.title"));
    return waiting.length > 0 && el("p", { class: "notice" }, text(), " ", link());
  }

  /** The login of this page, whose changes are saved one by one. */
  #access() {
    const part = accessPart(this.#page.signal);
    this.#entry(ACCESS, part);
    return part;
  }

  #group(group, settings) {
    const rows = settings.map((setting) => {
      const id = `setting-${setting.key}`;
      const made = settingControl(id, setting);
      this.#settings.set(setting.key, made);
      return settingRow(id, setting, made);
    });
    const part = el("section", {}, el("h2", {}, t(`settings.group.${group}`)), ...rows);
    this.#entry(group, part);
    return part;
  }

  /** Adds `part` to the menu as the group `group`. */
  #entry(group, part) {
    const click = () => {
      this.#choose(group);
      replaceAddress(this.#page.place.href(`/settings?${new URLSearchParams({ group })}`));
    };
    const text = t(`settings.group.${group}`);
    const button = el("button", { type: "button", class: "chip", on: { click } }, text);
    this.#groups.set(group, { part, button });
  }

  /** The values of one registration. */
  #registration(registration) {
    const choices = {
      execution_mode: this.#view.modes.map((name) => [name, name]),
      ...Object.fromEntries(SWITCHES.map((field) => [field, onOff()])),
    };
    const controls = new Map();
    const rows = FIELDS.map((field) => {
      const id = `registration-${field}`;
      const value = registration[field] ?? "";
      const disabled = this.#view.registrations_locked.includes(field);
      const made = fieldControl(id, field, value, disabled, choices[field]);
      controls.set(field, made);
      return fieldRow(id, field, made);
    });
    this.#registrations.set(registration.name, controls);
    return el("div", {}, ...rows, ...this.#lockNotes());
  }

  /** Why some of the values of a registration cannot be changed. */
  #lockNotes() {
    const isFar = !this.#page.place.isHere;
    const byVariable = this.#view.registrations_locked.some((key) => !isFar || key !== "extra_env");
    const far = isFar && el("p", { class: "muted" }, t("settings.only_there"));
    return [lockNote(byVariable), far];
  }

  #values() {
    const own = [...this.#registrations].map(([name, controls]) => [name, readAll(controls)]);
    return { settings: readAll(this.#settings), registrations: new Map(own) };
  }

  async #save(event) {
    event.preventDefault();
    this.#unmark();
    this.#failure.hidden = true;
    this.#again.hidden = true;
    this.#done.textContent = "";
    const change = changeOf(this.#view, this.#values());
    if (isEmpty(change)) {
      this.#done.textContent = t("settings.same");
      return;
    }
    const risks = risksOf(change, this.#page.place).map((key) => t(key));
    if (risks.length > 0 && !(await ask(risks.join(" "), t("settings.save"), this.#page.signal))) {
      return;
    }
    this.#button.disabled = true;
    try {
      const saved = await put(this.#page.place.api("/settings"), change);
      this.#page.show(saved).saved();
    } catch (error) {
      this.#fail(error, change);
    }
    this.#button.disabled = false;
  }

  #fail(error, change) {
    if (error.code === "signed_out") {
      report(error);
      return;
    }
    const element = this.#refused(error.key, change);
    if (element) {
      this.#mark(element, errorText(error.code));
      return;
    }
    this.#failure.textContent = errorText(error.code, error.key && settingName(error.key));
    this.#failure.hidden = false;
    // What was typed stays; the state it was typed on is gone for good.
    this.#again.hidden = error.code !== "file_changed";
  }

  /** The control of the value that the server refused, if it is known. */
  #refused(key, change) {
    const place = key ? refusedValue(key, change) : null;
    const controls = place?.setting
      ? this.#settings
      : this.#registrations.get(place?.registration);
    return controls?.get(place.setting ?? place.field)?.element;
  }

  /** Shows `text` below `element` until its value changes or is saved again. */
  #mark(element, text) {
    const id = `${element.id}-failure`;
    // A part of the page that is not shown takes no focus.
    for (const [group, { part }] of this.#groups) {
      if (part.contains(element)) {
        this.#choose(group);
      }
    }
    const line = el("p", { class: "field-failure", role: "alert", id }, text);
    element.after(line);
    element.setAttribute("aria-invalid", "true");
    element.setAttribute("aria-describedby", id);
    this.#unmark = () => {
      line.remove();
      element.removeAttribute("aria-invalid");
      element.removeAttribute("aria-describedby");
      this.#unmark = () => {};
    };
    element.addEventListener("input", () => this.#unmark(), { once: true });
    element.focus();
  }
}

/**
 * The form for the values of `registration`, or without a name for the
 * settings of the server, with what was typed before, `kept`. It opens at the
 * group `group` and the setting `key`. `unsaved` gives what is typed and not
 * saved, or null.
 */
export function settingsForm(signal, { registration, group, key, place }, kept = null) {
  const element = el("div", {}, loading(t("loading")));
  let form = null;
  const page = {
    signal,
    group,
    place,
    show(view) {
      form = new Form(partOf(view, registration, place), page);
      show(element, form.element);
      return form;
    },
    /** Shows the state of the server; only what was typed in `typed` stays. */
    load(typed = null) {
      repeat(signal, WAIT, async () => {
        const next = page.show(stateFor(await get(place.api("/settings"), signal), typed));
        if (typed) {
          next.fill(typed.values);
        } else if (key) {
          next.find(key);
        }
        return false;
      });
    },
  };
  page.load(kept);
  return { element, unsaved: () => (form ? form.unsaved() : kept) };
}

/** The choice of the server whose settings are shown. */
function placeChoice(place) {
  const change = () => {
    location.hash = placeOfKey(select.value).href("/settings");
  };
  const options = places().map(({ key, name, isConnected }) =>
    el("option", { value: key, selected: key === place.key, disabled: !isConnected }, name),
  );
  const select = el("select", { id: "settings-place", "aria-label": t("servers.one"), on: { change } }, ...options);
  return isFleet() && select;
}

/**
 * Shows the settings of the server `place` that `query` asks for; see
 * `settingsForm`.
 */
export function settingsView(root, signal, { place, query }, kept = null) {
  const asked = Object.fromEntries(new URLSearchParams(query));
  const form = settingsForm(signal, { group: asked.group, key: asked.key, place }, kept);
  const title = el("header", { class: "page-head" }, el("h1", {}, t("menu.settings")), placeChoice(place));
  show(root, title, form.element);
  return form.unsaved;
}
