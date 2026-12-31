/** One job: what it is, its steps with their logs, and their summaries. */

import { get, post, repeat } from "./api.js";
import { ask } from "./ask.js";
import { build, el, icon, nameTab, refresh, show } from "./dom.js";
import { facts, repositoryName } from "./jobs.js";
import { showLog } from "./log.js";
import { markdown } from "./markdown.js";
import { isFleet } from "./servers.js";
import { stateIcon, stateOf, stepLine, stepState, took } from "./steps.js";
import { dateTime, errorText, SERVERS, t } from "./texts.js";

const WAIT = 2000;

/** The address of the run; none unless its parts have their right form. */
export function runAddress(record) {
  const server = record.server_url ?? "https://github.com";
  const isWeb = /^https?:\/\//.test(server) && URL.canParse(server);
  const repository = /^[\w.-]+\/[\w.-]+$/.test(record.repository);
  // Forgejo counts the runs of each repository in their addresses.
  const run = record.server_type === "forgejo" ? record.run_number : record.run_id;
  return isWeb && repository && /^\d+$/.test(run)
    ? `${server}/${record.repository}/actions/runs/${run}`
    : null;
}

/** The name of the server that gave the job of `record`. */
function serverOf(record) {
  return SERVERS[record.server_type] ?? (record.server_url ? SERVERS.gitea : SERVERS.github);
}

/**
 * Returns a reader of the summary at `path`. Each call reads what the
 * summary gained since the last one and gives the whole text.
 */
export function summaryReader(path, signal) {
  let text = "";
  let next = 0;
  return async () => {
    let more = true;
    while (more) {
      const part = await get(`${path}?offset=${next}`, signal);
      text += part.text;
      ({ next, more } = part);
    }
    return text;
  };
}

/** A step that opens to its log and its summary. */
class StepRow {
  /** The address of what the job and the step have, by its kind. */
  #address;
  /** Ends the calls of the page. */
  #page;
  #state = null;
  /** Ends the calls of the step; none while it is closed. */
  #open = null;
  /** Whether the reader opened or closed it. */
  #chosen = false;
  #hasSummary = false;
  /** Whether the job runs, so that the summary can still grow. */
  #jobRuns = false;
  #button;
  #icon = el("span", { class: "state" });
  #name = el("span", { class: "step-name" });
  #time = el("span", { class: "muted" });
  #body = el("div", { class: "step-body", hidden: true });

  constructor(job, id, page) {
    this.#address = (kind) => `${job}/${kind}/${encodeURIComponent(id)}`;
    this.#page = page;
    const click = () => {
      this.#chosen = true;
      this.#toggle(this.#open === null);
    };
    this.#button = el(
      "button",
      { type: "button", class: "step-head", "aria-expanded": "false", on: { click } },
      icon("chevron"),
      this.#icon,
      this.#name,
      this.#time,
    );
    this.element = el("li", { class: "step" }, this.#button, this.#body);
  }

  /** Opens the step and brings it into sight. */
  reveal() {
    this.#chosen = true;
    this.#toggle(true);
    this.#button.focus({ preventScroll: true });
    this.element.scrollIntoView({ block: "start" });
  }

  update(step, running, hasSummary) {
    const state = stepState(step, running);
    this.#jobRuns = running;
    this.#name.textContent = step.name;
    this.#time.textContent = took(step, running) ?? "";
    if (state !== this.#state) {
      this.#state = state;
      this.#icon.replaceChildren(stateIcon(state));
      this.#follow();
    }
    if (hasSummary && !this.#hasSummary) {
      this.#hasSummary = true;
      this.#showSummary();
    }
  }

  /** Opens the step that runs or failed, unless the reader chose. */
  #follow() {
    if (!this.#chosen && this.#state !== "pending") {
      this.#toggle(["running", "failure", "cut"].includes(this.#state));
    }
  }

  #toggle(open) {
    if (open === (this.#open !== null)) {
      return;
    }
    this.#button.setAttribute("aria-expanded", String(open));
    this.#body.hidden = !open;
    if (!open) {
      this.#open.abort();
      this.#open = null;
      this.#body.replaceChildren();
      return;
    }
    this.#open = new AbortController();
    const log = el("div", { class: "log" });
    this.#body.append(log);
    const runs = () => ["running", "pending"].includes(this.#state);
    showLog(log, this.#address("logs"), this.#signal(), { ended: () => !runs(), follows: runs });
    this.#showSummary();
  }

  /** Ends with the step or with the page. */
  #signal() {
    return AbortSignal.any([this.#open.signal, this.#page]);
  }

  #showSummary() {
    if (!this.#hasSummary || this.#open === null) {
      return;
    }
    const text = el("div", { class: "markdown" });
    this.#body.append(el("section", { class: "summary" }, el("h3", {}, t("log.summary")), text));
    const signal = this.#signal();
    const read = summaryReader(this.#address("summaries"), signal);
    let shown = "";
    repeat(signal, WAIT, async () => {
      // Asked before the read, so that the last summary is not missed.
      const again = this.#jobRuns;
      const summary = await read();
      if (summary !== shown) {
        shown = summary;
        text.replaceChildren(...markdown(summary).map(build));
      }
      return again;
    });
  }
}

function about(job, place) {
  const record = job.record;
  const run = [record.workflow, record.run_number && `#${record.run_number}`];
  const registration = place.href(`/registrations/${encodeURIComponent(record.registration)}`);
  return facts([
    ["job.workflow", run.filter(Boolean).join(" ")],
    ["job.attempt", record.run_attempt === "1" ? null : record.run_attempt],
    ["job.ref", record.ref.replace(/^refs\/(heads|tags)\//, "")],
    ["job.commit", record.sha.slice(0, 7)],
    ["job.event", record.event],
    ["servers.one", isFleet() && place.name],
    ["job.registration", el("a", { href: registration }, record.registration)],
    ["job.started", dateTime(record.started_at)],
  ]);
}

function head(job, place) {
  const state = stateOf(job);
  if (!job.record) {
    return [
      el("h1", {}, stateIcon(state), job.id),
      !job.running && el("p", { class: "empty" }, t("job.unreadable")),
    ];
  }
  return [
    el("p", { class: "job-repository" }, repositoryName(job.record.repository)),
    el(
      "h1",
      {},
      stateIcon(state),
      el("span", {}, job.record.name),
      el("span", { class: "job-took" }, took(job.record, job.running)),
    ),
    about(job, place),
  ];
}

/** What the server was told that went wrong in the job. */
function errorsOf({ record }) {
  const errors = (record?.errors ?? []).map((error) => el("li", {}, error));
  return (
    errors.length > 0 &&
    el("section", { class: "errors" }, el("h2", {}, t("job.errors")), el("ul", {}, ...errors))
  );
}

/** The link to the run on the server that gave the job. */
function runLink({ record }) {
  const address = record && runAddress(record);
  return (
    address &&
    el(
      "a",
      { class: "button", href: address, target: "_blank", rel: "noopener noreferrer" },
      t("job.open", { server: serverOf(record) }),
    )
  );
}

/** Cancels the job at `path`; it is there while the job runs. */
class Cancel {
  #address;
  #signal;
  #button = el("button", { type: "button", class: "button danger", on: { click: () => this.#ask() } });
  #failure = el("p", { class: "failure", role: "alert", hidden: true });

  constructor(path, signal) {
    this.#address = `${path}/cancel`;
    this.#signal = signal;
    this.#asked(false);
    this.element = el("div", { class: "cancel", hidden: true }, this.#button, this.#failure);
  }

  update(job) {
    this.element.hidden = !job.running;
  }

  /** Whether the job was asked to stop, which takes it some time. */
  #asked(asked) {
    this.#button.disabled = asked;
    this.#button.textContent = t(asked ? "job.cancelling" : "job.cancel");
  }

  async #ask() {
    if (!(await ask(t("job.cancel.question"), t("job.cancel"), this.#signal))) {
      return;
    }
    this.#failure.hidden = true;
    this.#asked(true);
    try {
      await post(this.#address, {});
    } catch (error) {
      this.#asked(false);
      this.#failure.textContent = errorText(error.code);
      this.#failure.hidden = false;
    }
  }
}

/** The job at `path`; null when the history does not have it. */
async function read(path, signal) {
  try {
    return await get(path, signal);
  } catch (error) {
    if (error.code === "not_found") {
      return null;
    }
    throw error;
  }
}

/** The rows of the steps of one job in `list`. */
class Steps {
  #list;
  #path;
  #rows = new Map();
  #signal;

  /** `path` is the one of the job. */
  constructor(list, path, signal) {
    this.#list = list;
    this.#path = path;
    this.#signal = signal;
  }

  update(job) {
    for (const [index, step] of (job.record?.steps ?? []).entries()) {
      const row = this.#row(step.id);
      // Only a step that is new or has moved, since a move takes the focus.
      const there = this.#list.children[index] ?? null;
      if (there !== row.element) {
        this.#list.insertBefore(row.element, there);
      }
      row.update(step, job.running, job.summaries.includes(step.id));
    }
  }

  /** Opens the step `id`. */
  reveal(id) {
    this.#rows.get(id)?.reveal();
  }

  #row(step) {
    if (!this.#rows.has(step)) {
      this.#rows.set(step, new StepRow(this.#path, step, this.#signal));
    }
    return this.#rows.get(step);
  }
}

/** Shows the job `id` of the server `place`. */
export function jobView(root, signal, id, place) {
  const path = place.api(`/jobs/${id}`);
  const info = el("div", { class: "job-info" });
  // Beside the information, which is drawn again while the job runs.
  const cancel = new Cancel(path, signal);
  const run = el("div", {});
  const errors = el("div", {});
  const top = el(
    "header",
    { class: "job-head" },
    info,
    el("div", { class: "job-actions" }, run, cancel.element),
  );
  const list = el("ol", { class: "steps" });
  const line = el("nav", { class: "panel job-line", "aria-label": t("job.steps") });
  // The names on the line lead to their steps on this page.
  line.addEventListener("click", (event) => {
    const link = event.target.closest("a");
    if (link) {
      event.preventDefault();
      steps.reveal(link.getAttribute("href").split("/").at(-1));
    }
  });
  const times = el("input", {
    type: "checkbox",
    on: { change: () => list.classList.toggle("with-times", times.checked) },
  });
  const bar = el(
    "div",
    { class: "steps-bar" },
    el("h2", {}, t("job.steps")),
    el("label", {}, times, t("log.times")),
  );
  const steps = new Steps(list, path, signal);
  repeat(signal, WAIT, async () => {
    const job = await read(path, signal);
    if (job === null) {
      show(root, el("h1", {}, t("menu.jobs")), el("p", { class: "empty" }, t("job.missing")));
      return false;
    }
    if (!root.contains(top)) {
      show(root, top, line, errors, bar, list);
    }
    refresh(info, ...head(job, place));
    refresh(run, runLink(job));
    refresh(errors, errorsOf(job));
    line.hidden = !job.record?.steps.length;
    if (!line.hidden) {
      refresh(line, stepLine(job, (step) => place.href(`/jobs/${id}/${step.id}`)));
    }
    nameTab(job.record?.name || job.id);
    cancel.update(job);
    steps.update(job);
    return job.running;
  });
}
