/** The page of one server: what it runs on, its update and its restart. */

import { get, post, repeat } from "./api.js";
import { ask } from "./ask.js";
import { el, nameTab, refresh, show } from "./dom.js";
import { addButton } from "./fleet.js";
import { facts, placeOf } from "./jobs.js";
import { isRunning, latest, showResult } from "./operation.js";
import { isFleet } from "./servers.js";
import { dateTime, errorText, t } from "./texts.js";

const WAIT = 3000;

/** What the service is and what it runs on. */
function serviceFacts(status) {
  return facts([
    ["status.machine", status.machine],
    ["status.version", status.version],
    ["status.system", `${status.os} ${status.architecture}`],
    ["status.started", dateTime(status.started_at)],
  ]);
}

/** What a server that does not answer told of itself last. */
function lastFacts({ about, seen_at: seen }) {
  return facts([
    ["status.version", about?.version],
    ["status.system", about && `${about.os} ${about.architecture}`],
    ["servers.seen", seen && dateTime(seen)],
  ]);
}

/** The text `key`, or its own one for another server than the one of this page. */
function textAt(place, key) {
  return !place.isHere && t(`${key}.far`) ? `${key}.far` : key;
}

/** What the reader is told about a restart in this state of the service. */
function aboutRestart(status) {
  if (status.restarting) {
    return "restart.waiting";
  }
  return status.can_restart ? "restart.about" : "restart.impossible";
}

/**
 * What the reader is told about a new version in this state of the service;
 * null when the result of the last `update` says it all.
 */
export function aboutUpdate(status, update) {
  if (update && update.state !== "failed") {
    return null;
  }
  if (!status.new_version) {
    return "update.none";
  }
  return status.can_update ? "update.about" : "update.impossible";
}

/** Something that the service does after a question to the reader. */
class Action {
  #signal;
  #word;
  #run;
  /** The names of the registrations that run a job. */
  #busy = [];
  #values = {};
  #about = el("p", {});
  #button;
  #failure = el("p", { class: "failure", role: "alert", hidden: true });

  /**
   * The keys of the texts start with `word`, and `kind` is the look of the
   * button. `run` starts the action; `more` is shown below it.
   */
  constructor(signal, word, kind, run, ...more) {
    this.#signal = signal;
    this.#word = word;
    this.#run = run;
    const on = { click: () => this.#ask() };
    this.#button = el("button", { type: "button", class: `button ${kind}`, on }, t(word));
    this.element = el(
      "section",
      { class: "action" },
      el("h2", {}, t(`${word}.title`)),
      this.#about,
      this.#button,
      this.#failure,
      ...more,
    );
  }

  /** Shows the text `about`, if any, and the button only when `isOpen`. */
  tell(about, isOpen, values = {}) {
    this.#values = values;
    this.#about.hidden = !about;
    this.#about.textContent = about ? t(about, values) : "";
    this.#button.hidden = !isOpen;
    if (!isOpen) {
      this.#failure.hidden = true;
    }
  }

  /** Keeps which of `registrations` run a job, for the question. */
  follow(registrations) {
    this.#busy = registrations.filter(({ busy }) => busy).map(({ name }) => name);
  }

  async #ask() {
    const running = this.#busy.length > 0 && t("restart.busy", { names: this.#busy.join(", ") });
    const question = [t(`${this.#word}.question`, this.#values), running].filter(Boolean).join(" ");
    if (!(await ask(question, t(this.#word), this.#signal))) {
      return;
    }
    this.#failure.hidden = true;
    this.#button.disabled = true;
    try {
      await this.#run();
    } catch (error) {
      this.#failure.textContent = errorText(error.code, error.key);
      this.#failure.hidden = false;
    }
    this.#button.disabled = false;
  }
}

/** The rule of a member as the value of a list. */
export function ruleValue({ kind, account }) {
  return kind === "account" ? `account:${account}` : kind;
}

/** The rule that `value` stands for, as the server takes it. */
export function ruleOf(value) {
  const [kind, account] = value.split(":");
  return account === undefined ? { kind } : { kind, account };
}

/** The accounts whose repositories the servers of this page have. */
export function accountsOf(registrations, rule) {
  const owners = registrations
    .map(({ url }) => placeOf(url)?.text.split("/") ?? [])
    .filter((parts) => parts.length === 2)
    .map(([owner]) => owner);
  const all = rule.kind === "account" ? [rule.account, ...owners] : owners;
  return [...new Set(all)].sort((a, b) => a.localeCompare(b));
}

/** The choice of the repositories that the member `place` takes. */
function ruleSection(place, signal) {
  const done = el("p", { class: "muted", role: "status" });
  const failure = el("p", { class: "failure", role: "alert", hidden: true });
  const change = async () => {
    failure.hidden = true;
    done.textContent = "";
    try {
      await post("/api/servers/rule", { id: place.id, rule: ruleOf(select.value) });
      done.textContent = t("servers.rule.saved");
    } catch (error) {
      failure.textContent = errorText(error.code);
      failure.hidden = false;
    }
  };
  const select = el("select", { id: "server-rule", "aria-label": t("servers.rule"), on: { change } });
  const fill = (accounts) => {
    const chosen = ruleValue(place.member.rule);
    const options = [
      ["all", t("servers.rule.all")],
      ["private", t("servers.rule.private")],
      ...accounts.map((account) => [`account:${account}`, t("servers.rule.account", { account })]),
    ];
    select.replaceChildren(
      ...options.map(([value, text]) => el("option", { value, selected: value === chosen }, text)),
    );
  };
  fill(accountsOf([], place.member.rule));
  repeat(signal, WAIT, async () => {
    const { registrations } = await get("/api/status", signal);
    fill(accountsOf(registrations, place.member.rule));
    return false;
  });
  const about = el("p", {}, t("servers.rule.about"));
  return el("section", { class: "action" }, el("h2", {}, t("servers.rule")), about, select, done, failure);
}

/** The removal of the member `place`, which leads back to the list. */
function removalSection(place, signal) {
  const removal = new Action(signal, "servers.remove", "danger", async () => {
    await post("/api/servers/remove", { id: place.id });
    location.hash = "#/servers";
  });
  removal.tell("servers.remove.about", true, { name: place.name });
  return removal.element;
}

/** What a server without members tells about more servers. */
function moreServers({ center }, signal) {
  if (center.state === "joined") {
    const text = t(center.connected ? "servers.joined" : "servers.joined_offline", center);
    return el("section", { class: "action" }, el("h2", {}, t("servers.center")), el("p", {}, text));
  }
  if (center.state === "broken") {
    const text = t("servers.broken", center);
    return el("section", { class: "action" }, el("h2", {}, t("servers.center")), el("p", {}, text));
  }
  return el(
    "section",
    { class: "action" },
    el("h2", {}, t("servers.more")),
    el("p", {}, t("servers.more.about")),
    addButton(signal, "button"),
  );
}

/** The top of the page of `place`, with the ways to its other pages. */
function heading(place) {
  if (!isFleet()) {
    return [el("h1", {}, t("menu.system"))];
  }
  const jobs = `#/jobs?${new URLSearchParams({ server: place.key })}`;
  return [
    el("a", { class: "back", href: "#/servers" }, t("menu.servers")),
    el("h1", {}, place.name),
    place.isConnected && el(
      "p",
      { class: "server-links" },
      el("a", { href: jobs }, t("menu.jobs")),
      el("a", { href: place.href("/settings") }, t("menu.settings")),
      el("a", { href: place.href("/add") }, t("registrations.add")),
    ),
  ];
}

/** Shows the server `place`. */
export function systemView(root, signal, place) {
  if (!place.isHere && !place.member) {
    show(root, el("h1", {}, t("menu.servers")), el("p", { class: "empty" }, t("error.unknown_server")));
    return;
  }
  if (isFleet()) {
    nameTab(place.name);
  }
  const info = el("div", {});
  const others = el("div", {});
  const state = el("p", { class: "notice", hidden: true });
  const result = el("p", { class: "result", role: "status", hidden: true });
  let status = null;
  let operation = null;

  const restart = new Action(signal, "restart", "danger", async () => {
    await post(place.api("/restart"), {});
    restart.tell("restart.waiting", false);
  });
  const update = new Action(
    signal,
    "update",
    "primary",
    async () => follow((await post(place.api("/update"), {})).operation),
    result,
  );
  const follow = (answer) => {
    operation = latest(operation, answer);
    const last = operation?.kind === "update" ? operation : null;
    showResult(result, last);
    const isFree = !status.restarting && !isRunning(operation) && last?.state !== "done";
    const isOpen = isFree && Boolean(status.new_version) && status.can_update;
    const about = aboutUpdate(status, last);
    update.tell(about && textAt(place, about), isOpen, { version: status.new_version });
  };
  /** Shows whether the server answers; its own controls need that. */
  const reach = (isReached) => {
    state.hidden = isReached;
    state.textContent = isReached ? "" : t("servers.offline");
    [update, restart].forEach(({ element }) => (element.hidden = !isReached));
  };
  const [rule, removal] = place.isHere ? [] : [ruleSection(place, signal), removalSection(place, signal)];
  const parts = [...heading(place), state, info, update.element, rule, restart.element, removal, others];
  const read = async () => {
    const [now, answer] = await Promise.all([
      get(place.api("/status"), signal),
      get(place.api("/operation"), signal),
    ]);
    status = now;
    refresh(info, serviceFacts(status));
    [update, restart].forEach((action) => action.follow(status.registrations));
    follow(answer.operation);
    restart.tell(textAt(place, aboutRestart(status)), !status.restarting && status.can_restart);
    reach(true);
    if (!root.contains(info)) {
      show(root, ...parts);
      if (!isFleet()) {
        show(others, moreServers(status, signal));
      }
    }
  };
  if (place.isHere) {
    repeat(signal, WAIT, read);
    return;
  }
  // The page is there at once, also while the server does not answer.
  const lose = (error) => {
    if (error && place.member) {
      refresh(info, lastFacts(place.member));
      reach(false);
    }
  };
  lose(!place.isConnected);
  show(root, ...parts);
  repeat(
    signal,
    WAIT,
    async () => {
      if (!place.isConnected) {
        throw new Error("offline");
      }
      await read();
    },
    lose,
  );
}
