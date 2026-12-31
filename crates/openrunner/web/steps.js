/** The states of jobs and steps, and the line that shows a job as its steps. */

import { get } from "./api.js";
import { el, icon } from "./dom.js";
import { duration, t } from "./texts.js";

/** The milliseconds that the icon of a running job takes for one turn. */
const TURN = 1200;

/** The steps that a line names; the others are counted. */
const NAMED = 7;

/** The ended jobs whose steps are kept, since they do not change any more. */
const KEPT = 500;

/** The calls for steps that run at the same time. */
const AT_ONCE = 6;

const STATE_ICONS = {
  success: "check",
  failure: "cross",
  abandoned: "cross",
  cancelled: "dash",
  skipped: "dash",
  running: "ring",
  pending: "circle",
  cut: "mark",
  unreadable: "mark",
};

/** How a job ended, or what it does. */
export function stateOf(job) {
  if (job.record?.conclusion) {
    return job.record.conclusion;
  }
  if (job.running) {
    return "running";
  }
  return job.record ? "cut" : "unreadable";
}

/** How a step of a job ended, or what it does while the job is `running`. */
export function stepState(step, running) {
  if (step.conclusion) {
    return step.conclusion;
  }
  if (!running) {
    return "cut";
  }
  return step.status === "in_progress" ? "running" : "pending";
}

/** The icon of a state; its name is there for screen readers and on hover. */
export function stateIcon(state) {
  const name = t(`state.${state}`);
  const shape = icon(STATE_ICONS[state]);
  if (state === "running") {
    // A new icon turns on from where the one before it was.
    shape.style.animationDelay = `-${Date.now() % TURN}ms`;
  }
  return el(
    "span",
    { class: `state state-${state}`, role: "img", "aria-label": name, title: name },
    shape,
  );
}

/** The time a record took until its end, or until now while it runs. */
export function took(record, running) {
  const end = record.finished_at ?? (running ? new Date() : null);
  return record.started_at && end ? duration(record.started_at, end) : null;
}

/** The place in `states` that the reader looks for: what runs or went wrong. */
export function focusOf(states) {
  const running = states.indexOf("running");
  if (running >= 0) {
    return running;
  }
  const failed = states.findIndex((state) => ["failure", "abandoned", "cut"].includes(state));
  return failed >= 0 ? failed : states.length - 1;
}

/**
 * The part of a line with `count` steps that has names: `most` steps at most,
 * around the step `focus`. Returns the first one and the one after the last.
 */
export function windowOf(count, focus, most = NAMED) {
  if (count <= most) {
    return [0, count];
  }
  const first = Math.min(Math.max(0, focus - Math.floor(most / 2)), count - most);
  return [first, first + most];
}

/** Steps of a line that are only counted. */
function folded(states, key) {
  return (
    states.length > 0 &&
    el(
      "li",
      { class: "part part-folded" },
      bars(states),
      el("span", { class: "part-name" }, t(key, { count: states.length })),
    )
  );
}

function bars(states) {
  return el(
    "span",
    { class: "bars", "aria-hidden": "true" },
    ...states.map((state) => el("i", { class: `bar-${state}` })),
  );
}

/**
 * The steps of `job` as one line, with names. `hrefOf` gives the address that
 * a step leads to, or null.
 */
export function stepLine({ record, running }, hrefOf = () => null) {
  const states = record.steps.map((step) => stepState(step, running));
  const [first, end] = windowOf(states.length, focusOf(states));
  const named = record.steps.slice(first, end).map((step, index) => {
    const state = states[first + index];
    const href = hrefOf(step);
    return el(
      "li",
      { class: `part part-${state}`, "aria-current": state === "running" && "step" },
      bars([state]),
      el(
        "span",
        { class: "part-name" },
        stateIcon(state),
        el(href ? "a" : "span", { href, title: step.name }, step.name),
      ),
      el("span", { class: "part-time" }, state === "skipped" ? "" : took(step, running)),
    );
  });
  return el(
    "ol",
    { class: "line-of-steps", "aria-label": t("job.steps") },
    folded(states.slice(0, first), "steps.before"),
    ...named,
    folded(states.slice(end), "steps.after"),
  );
}

/** The steps of `job` as small bars; the text beside them has the state. */
export function smallLine({ record, running } = {}) {
  const steps = record?.steps ?? [];
  return el("span", { class: "small-line" }, bars(steps.map((step) => stepState(step, running))));
}

const ended = new Map();

/** The job `id` with its steps; one that ended is asked for once. */
async function detailOf({ id, running }, signal) {
  if (!running && ended.has(id)) {
    return ended.get(id);
  }
  const job = await get(`/api/jobs/${encodeURIComponent(id)}`, signal);
  if (!job.running) {
    ended.set(id, job);
    if (ended.size > KEPT) {
      ended.delete(ended.keys().next().value);
    }
  }
  return job;
}

/** Null for a job that has left the history since the list was read. */
async function found(job, signal) {
  try {
    return await detailOf(job, signal);
  } catch (error) {
    if (error.code === "not_found") {
      return null;
    }
    throw error;
  }
}

/** The jobs of a list with their steps, by their ids. */
export async function details(jobs, signal) {
  const all = new Map();
  for (let start = 0; start < jobs.length; start += AT_ONCE) {
    const part = jobs.slice(start, start + AT_ONCE);
    const read = await Promise.all(part.map((job) => found(job, signal)));
    read.filter(Boolean).forEach((job) => all.set(job.id, job));
  }
  return all;
}

/** Those of `jobs` whose steps are known already. */
export function known(jobs) {
  return new Map(jobs.filter(({ id }) => ended.has(id)).map(({ id }) => [id, ended.get(id)]));
}
