/** The first page: what runs now, what needs a look and what ended. */

import { get, repeat } from "./api.js";
import { el, icon, refresh, show } from "./dom.js";
import { aboutAll, jobList, merged, repositoryName } from "./jobs.js";
import { gather, isFleet, missingLine, serverName } from "./servers.js";
import { details, focusOf, keyOf, stateIcon, stateOf, stepLine, stepState, took } from "./steps.js";
import { Tail } from "./tail.js";
import { ago, dateTime, t } from "./texts.js";

const WAIT = 2000;

/** The running jobs with a panel of their own. */
const PANELS = 6;

/** The jobs in each of the two lists. */
const LISTED = 5;

const BAD = ["failure", "abandoned", "cut"];

/** What stays the same when a job runs again. */
function sameJob({ repository, workflow, name, ref }) {
  return JSON.stringify([repository, workflow, name, ref]);
}

/**
 * Splits the ended ones of `jobs`, the last one first, into those that need a
 * look and the others. A job that went well later, or that is there already,
 * needs no look.
 */
export function sorted(jobs) {
  const seen = new Set();
  const [bad, rest] = [[], []];
  for (const job of jobs.filter(({ running }) => !running)) {
    const key = job.record && sameJob(job.record);
    const isLast = key && !seen.has(key);
    seen.add(key);
    (isLast && BAD.includes(stateOf(job)) ? bad : rest).push(job);
  }
  return { bad, rest };
}

/** The first line of what went wrong in `job`, or the step where it ended. */
export function reasonOf({ record, running }) {
  const [error] = record.errors;
  if (error) {
    return { error: error.trim().split("\n", 1)[0] };
  }
  const states = record.steps.map((step) => stepState(step, running));
  const step = record.steps[focusOf(states)];
  return step && BAD.includes(stepState(step, running)) ? { step: step.name } : {};
}

/** A job with its line of steps and, for one that runs, the end of its log. */
class Panel {
  #name = el("h2", {});
  #about = el("span", { class: "muted" });
  #time = el("span", { class: "panel-time" });
  #line = el("div", {});
  #tail;
  #job;

  constructor(job, signal) {
    this.#tail = new Tail(signal);
    const { record, id, place } = job;
    const link = el("a", { href: place.href(`/jobs/${id}`) }, repositoryName(record.repository));
    this.#name.append(link, this.#about, serverName(place) || "");
    this.element = el(
      "section",
      { class: "panel" },
      el("header", {}, this.#name, this.#time),
      this.#line,
    );
  }

  /** Shows `job`; `hasLog` tells whether the end of the log is there too. */
  update(job, hasLog) {
    this.#job = job;
    const { name, finished_at: end } = job.record;
    this.#about.textContent = end ? t("now.last", { name, ago: ago(end) }) : name;
    this.#time.textContent = took(job.record, job.running) ?? "";
    refresh(this.#line, stepLine(job));
    if (!hasLog) {
      this.#tail.element.remove();
      return;
    }
    if (!this.#tail.element.isConnected) {
      this.element.append(this.#tail.element);
    }
  }

  /** Reads what the job wrote since the last time. */
  async read() {
    const { id, place, record, running } = this.#job;
    const step = record.steps.find((one) => stepState(one, running) === "running");
    await this.#tail.update(place.api(`/jobs/${id}/logs`), step?.id ?? null);
  }
}

/** The panels of jobs, in the order given. */
class Panels {
  #signal;
  #made = new Map();
  /** The panel whose log is shown. */
  #read = null;
  element = el("div", { class: "panels" });

  constructor(signal) {
    this.#signal = signal;
  }

  /** Takes away the panels of all jobs but `jobs`. */
  #keepOnly(jobs) {
    const keys = new Set(jobs.map(keyOf));
    for (const [key, panel] of this.#made) {
      if (!keys.has(key)) {
        panel.element.remove();
        this.#made.delete(key);
      }
    }
  }

  update(jobs) {
    this.#keepOnly(jobs);
    for (const [index, job] of jobs.entries()) {
      const panel = this.#made.get(keyOf(job)) ?? new Panel(job, this.#signal);
      this.#made.set(keyOf(job), panel);
      panel.update(job, job.running && index === 0);
      const there = this.element.children[index] ?? null;
      if (there !== panel.element) {
        this.element.insertBefore(panel.element, there);
      }
    }
    const [first] = jobs;
    this.#read = first?.running ? this.#made.get(keyOf(first)) : null;
  }

  /** Follows the log of the first job. */
  async read() {
    await this.#read?.read();
  }
}

function badRow(job, detail) {
  const { record } = job;
  const { error, step } = detail ? reasonOf(detail) : {};
  const about = error ? el("code", {}, error) : step && t("now.stopped_at", { step });
  return el(
    "li",
    { class: "row row-bad" },
    stateIcon(stateOf(job)),
    el(
      "div",
      { class: "row-main" },
      el(
        "p",
        { class: "row-name" },
        el("a", { href: job.place.href(`/jobs/${job.id}`) }, repositoryName(record.repository)),
        el("span", { class: "muted" }, record.name),
        serverName(job.place),
      ),
      el("p", { class: "reason" }, about || t(`state.${stateOf(job)}`)),
    ),
    el(
      "time",
      { class: "muted", datetime: record.started_at, title: dateTime(record.started_at) },
      ago(record.finished_at ?? record.started_at),
    ),
    icon("chevron"),
  );
}

/** The registrations with a problem as one row that leads to them. */
function problemRow(registrations) {
  const told = aboutAll(registrations);
  return (
    told?.about === "status.problems" &&
    el(
      "li",
      { class: "row row-bad" },
      stateIcon("failure"),
      el(
        "div",
        { class: "row-main" },
        el("a", { href: "#/registrations?show=problems" }, t(told.about, told.values)),
      ),
      icon("chevron"),
    )
  );
}

function needsLook(registrations, jobs, known) {
  const rows = [
    problemRow(registrations),
    ...jobs.slice(0, LISTED).map((job) => badRow(job, known.get(keyOf(job)))),
  ].filter(Boolean);
  return (
    rows.length > 0 &&
    el("section", {}, el("h2", {}, t("now.look")), el("ul", { class: "rows" }, ...rows))
  );
}

function endedJobs(jobs, known, total) {
  return el(
    "section",
    {},
    el("h2", {}, t("now.ended")),
    jobList(jobs.slice(0, LISTED), known),
    total > 0 && el("a", { class: "more", href: "#/jobs" }, t("status.all")),
  );
}

/** The new versions of the servers in `parts`, each with the servers it is for. */
export function newVersions(parts) {
  const all = new Map();
  for (const [place, { status }] of parts) {
    const { new_version: version, restarting } = status;
    if (version && !restarting) {
      all.set(version, [...(all.get(version) ?? []), place]);
    }
  }
  return [...all];
}

/** Tells of the new version `version` for the servers of `found`, once for all of them. */
function versionLine([version, found]) {
  const names = found.map(({ name }) => name).join(", ");
  const [text, link, href] = isFleet()
    ? [t("update.available.for", { version, names }), "servers.show", "#/servers"]
    : [t("update.available", { version }), "update.open", "#/system"];
  return el("p", { class: "notice news" }, text, " ", el("a", { href }, t(link)));
}

/** What the reader has to know about the server `place` before the jobs. */
function notices([place, { status }]) {
  const { restarting, hold } = status;
  const line = (kind, ...text) =>
    el("p", { class: kind }, isFleet() && [place.name, ": "].join(""), ...text);
  return [
    restarting && line("notice", t("restart.waiting")),
    hold && line("notice", t(`hold.${hold.reason}`, hold)),
  ];
}

export function titleOf(count) {
  if (count === 0) {
    return t("now.none");
  }
  return count === 1 ? t("now.one") : t("now.many", { count });
}

function noRegistration() {
  return el(
    "div",
    { class: "empty" },
    el("p", {}, t("status.none")),
    el("a", { class: "button primary", href: "#/registrations" }, t("now.start")),
  );
}

/** The running ones of `jobs`, the one that began first on top. */
function runningOf(jobs) {
  const began = ({ record }) => record?.started_at ?? "";
  return jobs
    .filter((job) => job.running && job.record)
    .toSorted((a, b) => began(a).localeCompare(began(b)));
}

/** What one server tells for this page, with the steps of its first jobs. */
async function partOf(place, signal) {
  const [status, page] = await Promise.all([
    get(place.api("/status"), signal),
    get(place.api("/jobs?page=1"), signal),
  ]);
  const jobs = page.jobs.map((job) => ({ ...job, place }));
  const { bad, rest } = sorted(jobs);
  const shown = [
    ...runningOf(jobs).slice(0, PANELS),
    ...bad.slice(0, LISTED),
    ...rest.slice(0, LISTED + 1),
  ];
  return { status, jobs, total: page.total, steps: await details(shown, signal) };
}

export function nowView(root, signal) {
  const title = el("h1", {});
  const notes = el("div", {});
  const lists = el("div", { class: "columns" });
  const more = el("div", {});
  const panels = new Panels(signal);
  let isNewView = false;

  gather(signal, WAIT, (place) => partOf(place, signal), (parts, missing) => {
    const jobs = merged(parts);
    const running = runningOf(jobs);
    const { bad, rest } = sorted(jobs);
    // A quiet server shows its last job, unless that one needs a look.
    const last = running.length === 0 && rest[0]?.record ? rest.splice(0, 1) : [];
    const known = new Map(parts.flatMap(([, { steps }]) => [...steps]));
    const total = parts.reduce((sum, [, part]) => sum + part.total, 0);
    const registrations = parts.flatMap(([, { status }]) => status.registrations);

    title.textContent = titleOf(running.length);
    refresh(notes, missingLine(missing), ...parts.flatMap(notices), ...newVersions(parts).map(versionLine));
    refresh(
      more,
      running.length > PANELS &&
        el("a", { class: "more", href: "#/jobs?state=running" }, t("now.all_running")),
    );
    const isNew = registrations.length === 0 && total === 0;
    refresh(
      lists,
      ...(isNew
        ? [noRegistration()]
        : [needsLook(registrations, bad, known), endedJobs(rest, known, total)]),
    );
    if (!root.contains(lists)) {
      show(root, title, notes, panels.element, more, lists);
      isNewView = true;
    }
    const shown = [...running.slice(0, PANELS), ...last].map((job) => known.get(keyOf(job)));
    panels.update(shown.filter((job) => job?.record));
    if (isNewView) {
      isNewView = false;
      // On its own, since the log of a slow server must not hold the page back.
      repeat(signal, WAIT, () => panels.read(), () => {});
    }
  });
}
