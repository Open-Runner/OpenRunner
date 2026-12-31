/** The first page: what runs now, what needs a look and what ended. */

import { get, repeat } from "./api.js";
import { el, icon, refresh, show } from "./dom.js";
import { aboutAll, jobList, repositoryName } from "./jobs.js";
import { details, focusOf, stateIcon, stateOf, stepLine, stepState, took } from "./steps.js";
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

  constructor(job, signal) {
    this.#tail = new Tail(signal);
    const { record, id } = job;
    const link = el("a", { href: `#/jobs/${id}` }, repositoryName(record.repository));
    this.#name.append(link, this.#about);
    this.element = el(
      "section",
      { class: "panel" },
      el("header", {}, this.#name, this.#time),
      this.#line,
    );
  }

  /** Shows `job`; `hasLog` tells whether the end of the log is there too. */
  async update(job, hasLog) {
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
    const step = job.record.steps.find((one) => stepState(one, job.running) === "running");
    await this.#tail.update(job.id, step?.id ?? null);
  }
}

/** The panels of jobs, in the order given. */
class Panels {
  #signal;
  #made = new Map();
  element = el("div", { class: "panels" });

  constructor(signal) {
    this.#signal = signal;
  }

  async update(jobs) {
    for (const [id, panel] of this.#made) {
      if (!jobs.some((job) => job.id === id)) {
        panel.element.remove();
        this.#made.delete(id);
      }
    }
    for (const [index, job] of jobs.entries()) {
      const panel = this.#made.get(job.id) ?? new Panel(job, this.#signal);
      this.#made.set(job.id, panel);
      const there = this.element.children[index] ?? null;
      if (there !== panel.element) {
        this.element.insertBefore(panel.element, there);
      }
    }
    await Promise.all(jobs.map((job, index) => this.#made.get(job.id).update(job, job.running && index === 0)));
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
        el("a", { href: `#/jobs/${job.id}` }, repositoryName(record.repository)),
        el("span", { class: "muted" }, record.name),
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
    ...jobs.slice(0, LISTED).map((job) => badRow(job, known.get(job.id))),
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

/** What the reader has to know about the service before the jobs. */
function notices(status) {
  const { new_version: version, restarting, hold } = status;
  return [
    restarting && el("p", { class: "notice" }, t("restart.waiting")),
    hold && el("p", { class: "notice" }, t(`hold.${hold.reason}`, hold)),
    version &&
      !restarting &&
      el(
        "p",
        { class: "notice news" },
        t("update.available", { version }),
        " ",
        el("a", { href: "#/system" }, t("update.open")),
      ),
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

export function nowView(root, signal) {
  const title = el("h1", {});
  const told = el("div", {});
  const lists = el("div", { class: "columns" });
  const more = el("div", {});
  const panels = new Panels(signal);

  repeat(signal, WAIT, async () => {
    const [status, page] = await Promise.all([
      get("/api/status", signal),
      get("/api/jobs?page=1", signal),
    ]);
    const running = runningOf(page.jobs);
    const { bad, rest } = sorted(page.jobs);
    // A quiet server shows its last job, unless that one needs a look.
    const last = running.length === 0 && rest[0]?.record ? rest.splice(0, 1) : [];
    const shown = [...running.slice(0, PANELS), ...last];
    const listed = [...bad.slice(0, LISTED), ...rest.slice(0, LISTED)];
    const known = await details([...shown, ...listed], signal);

    title.textContent = titleOf(running.length);
    refresh(told, ...notices(status));
    refresh(
      more,
      running.length > PANELS &&
        el("a", { class: "more", href: "#/jobs?state=running" }, t("now.all_running")),
    );
    const isNew = status.registrations.length === 0 && page.total === 0;
    refresh(
      lists,
      ...(isNew
        ? [noRegistration()]
        : [needsLook(status.registrations, bad, known), endedJobs(rest, known, page.total)]),
    );
    if (!root.contains(lists)) {
      show(root, title, told, panels.element, more, lists);
    }
    await panels.update(shown.map(({ id }) => known.get(id)).filter((job) => job?.record));
  });
}
