/** The list of the jobs and the rows of jobs and registrations. */

import { get, repeat } from "./api.js";
import { el, icon, loading, refresh, show } from "./dom.js";
import { gather, HERE, isFleet, missingLine, placeOfKey, places, serverName } from "./servers.js";
import { details, keyOf, known, smallLine, stateIcon, stateOf, took } from "./steps.js";
import { ago, dateTime, t } from "./texts.js";

const WAIT = 3000;

/** A filter makes the server read the record of each job. */
const WAIT_FILTERED = 10000;

/** The name of a repository, with its owner in the background. */
export function repositoryName(repository) {
  const [owner, ...rest] = repository.split("/");
  const name = rest.join("/");
  return el(
    "span",
    { class: "repository", title: repository },
    name && el("span", { class: "owner" }, `${owner}/`),
    name || owner,
  );
}

function jobRow(job, detail) {
  const { id, record, running, place = HERE } = job;
  const href = place.href(`/jobs/${id}`);
  const state = stateOf(job);
  if (!record) {
    return el(
      "li",
      { class: "row" },
      stateIcon(state),
      el(
        "div",
        { class: "row-main" },
        el("a", { href }, id),
        el("p", { class: "muted" }, t("job.unreadable")),
      ),
      icon("chevron"),
    );
  }
  return el(
    "li",
    { class: "row" },
    stateIcon(state),
    el(
      "p",
      { class: "row-main row-name" },
      el("a", { href }, repositoryName(record.repository || record.name)),
      el("span", { class: "muted" }, record.name),
      serverName(place),
    ),
    smallLine(detail),
    el("span", { class: "row-took muted" }, took(record, running)),
    el(
      "time",
      { class: "muted", datetime: record.started_at, title: dateTime(record.started_at) },
      ago(record.finished_at ?? record.started_at),
    ),
    icon("chevron"),
  );
}

/** The rows of `jobs`; `known` has the jobs with their steps by their keys. */
export function jobList(jobs, known) {
  return jobs.length === 0
    ? el("p", { class: "empty" }, t("jobs.none"))
    : el("ul", { class: "rows" }, ...jobs.map((job) => jobRow(job, known.get(keyOf(job)))));
}

/**
 * What the address `url` of a registration is called and where it leads, or
 * null without an address. A text that is no address of a web page leads
 * nowhere.
 */
export function placeOf(url) {
  if (!url) {
    return null;
  }
  const address = URL.canParse(url) ? new URL(url) : null;
  if (!["https:", "http:"].includes(address?.protocol)) {
    return { text: url, href: null };
  }
  const path = address.pathname.replace(/^\/|\/$/g, "");
  const host = address.host === "github.com" ? null : address.host;
  return { text: [host, path].filter(Boolean).join("/") || address.host, href: address.href };
}

/** The address or the name of a registration, and its name beside an address. */
export function registrationName({ name, url }) {
  const place = placeOf(url);
  return [
    place ? repositoryName(place.text) : el("span", { class: "repository" }, name),
    place && el("span", { class: "muted" }, name),
  ];
}

/** What a registration does now. */
export function doing({ link, busy }) {
  return t(link === "connected" ? (busy ? "status.job" : "status.idle") : `link.${link}`);
}

/**
 * A registration as a row that leads to its page. In a group of one address
 * only the server tells it from the others.
 */
export function registrationRow(registration, isInGroup = false) {
  const names = registrationName(registration);
  const [title, name] = isInGroup ? [registration.place.name, names[1]] : names;
  const { place = HERE } = registration;
  const href = place.href(`/registrations/${encodeURIComponent(registration.name)}`);
  const { link, busy, failure } = registration;
  return el(
    "li",
    { class: "row" },
    el("span", { class: `dot dot-${busy && link === "connected" ? "busy" : link}`, "aria-hidden": "true" }),
    el(
      "div",
      { class: "row-main" },
      el("p", { class: "row-name" }, el("a", { href }, title), name, !isInGroup && serverName(place)),
      failure && el("p", { class: "field-failure" }, failure),
    ),
    el("span", { class: "row-state muted" }, doing(registration)),
    icon("chevron"),
  );
}

export function facts(pairs) {
  const known = pairs.filter(([, value]) => value);
  return el(
    "dl",
    { class: "facts" },
    ...known.map(([key, value]) => el("div", {}, el("dt", {}, t(key)), el("dd", {}, value))),
  );
}

/** Whether a registration has lost GitHub or never reached it. */
export function hasProblem({ link }) {
  return ["failed", "disconnected", "reconnecting"].includes(link);
}

/**
 * The registrations with a problem first, the failed ones before the others,
 * then the ones that run a job and then the rest, each in the order given.
 * `urgent` is the number of those before the rest.
 */
export function ordered(registrations) {
  const rank = (one) => {
    if (one.failure || one.link === "failed") {
      return 0;
    }
    if (hasProblem(one)) {
      return 1;
    }
    return one.busy ? 2 : 3;
  };
  const sorted = registrations.toSorted((a, b) => rank(a) - rank(b));
  return { sorted, urgent: sorted.filter((one) => rank(one) < 3).length };
}

/** What the reader is told about all `registrations`: the text and its values. */
export function aboutAll(registrations) {
  const total = registrations.length;
  const count = registrations.filter(hasProblem).length;
  if (count > 0) {
    return { about: "status.problems", values: { count, total } };
  }
  const isFine = total > 0 && registrations.every(({ link }) => link === "connected");
  return isFine ? { about: "status.connected", values: {} } : null;
}

/** The states that the list can be filtered by. */
const STATES = ["failure", "success", "cancelled", "skipped", "running", "cut", "abandoned"];

/** The parts of a filter, in the order of the page. */
const PARTS = ["server", "state", "repository", "registration"];

/** The page and the filter that the query `query` of the address asks for. */
export function askedFor(query) {
  const values = new URLSearchParams(query);
  const page = Number(values.get("page"));
  const state = values.get("state");
  return {
    page: Number.isInteger(page) && page > 0 ? page : 1,
    server: values.get("server") ?? "",
    state: STATES.includes(state) ? state : "",
    repository: values.get("repository") ?? "",
    registration: values.get("registration") ?? "",
  };
}

/** The query for what `askedFor` gave; it leaves out what is not filtered. */
export function queryOf({ page, ...filter }) {
  const parts = PARTS.filter((part) => filter[part]).map((part) => [part, filter[part]]);
  return new URLSearchParams([...parts, ...(page > 1 ? [["page", page]] : [])]).toString();
}

function listAddress(asked) {
  const query = queryOf(asked);
  return query ? `#/jobs?${query}` : "#/jobs";
}

/** The lists that filter the jobs. A choice leads to the address of its list. */
class Filter {
  #asked;
  #selects;

  constructor(asked) {
    this.#asked = asked;
    this.#selects = new Map(PARTS.map((part) => [part, this.#select(part)]));
    this.#fill("server", isFleet() ? places().map(({ key }) => key) : [], (key) =>
      placeOfKey(key)?.name ?? key,
    );
    this.#fill("state", STATES, (state) => t(`state.${state}`));
    this.#fill("repository", []);
    this.#fill("registration", []);
    this.element = el("div", { class: "filter" }, ...this.#selects.values());
  }

  /** Offers the names that the jobs of the history have. */
  offer({ repositories, registrations }) {
    this.#fill("repository", repositories);
    this.#fill("registration", registrations);
  }

  #select(part) {
    const change = () => {
      const next = { ...this.#asked, page: 1, [part]: select.value };
      location.hash = listAddress(next);
    };
    const select = el("select", { id: `filter-${part}`, "aria-label": t(`jobs.${part}`), on: { change } });
    return select;
  }

  /** A list with one name only is no choice, unless it is in use. */
  #fill(part, names, textOf = (name) => name) {
    const chosen = this.#asked[part];
    const all = chosen && !names.includes(chosen) ? [chosen, ...names] : names;
    const options = [["", t(`jobs.${part}.all`)], ...all.map((name) => [name, textOf(name)])];
    const select = this.#selects.get(part);
    select.replaceChildren(
      ...options.map(([value, text]) => el("option", { value, selected: value === chosen }, text)),
    );
    select.hidden = !chosen && names.length < 2;
  }
}

function pager(page, asked) {
  const pages = Math.ceil(page.total / page.page_size);
  if (pages <= 1 && page.page === 1) {
    return null;
  }
  const link = (number, key, there) =>
    there
      ? el("a", { class: "button", href: listAddress({ ...asked, page: number }) }, t(key))
      : null;
  return el(
    "nav",
    { class: "pager", "aria-label": t("jobs.pages") },
    link(page.page - 1, "jobs.newer", page.page > 1),
    el("span", { class: "muted" }, t("jobs.page", { page: page.page, pages })),
    link(page.page + 1, "jobs.older", page.page < pages),
  );
}

function noMatch() {
  const all = el("a", { class: "button", href: "#/jobs" }, t("jobs.show_all"));
  return el("div", { class: "empty" }, el("p", {}, t("jobs.no_match")), all);
}

/** The jobs of a list of all servers that are shown. */
const TOGETHER = 50;

/** The time by which a job has its place in a list. */
const timeOf = ({ record }) => record?.finished_at ?? record?.started_at ?? "";

/**
 * The jobs of all `parts`, pairs of a server and its page of jobs: those that
 * run first and then those that ended last.
 */
export function merged(parts) {
  const jobs = parts.flatMap(([place, { jobs }]) => jobs.map((job) => ({ ...job, place })));
  return jobs.toSorted(
    (a, b) => Number(b.running) - Number(a.running) || timeOf(b).localeCompare(timeOf(a)),
  );
}

/** The names of all lists in `choices`, each one once. */
function united(choices) {
  const all = (key) => [...new Set(choices.flatMap((one) => one[key]))].sort();
  return { repositories: all("repositories"), registrations: all("registrations") };
}

/** Fills `filter` with the names that the servers of `chosen` have. */
function offerChoices(filter, chosen, signal) {
  repeat(signal, WAIT, async () => {
    const asked = chosen.map((place) => get(place.api("/job-choices"), signal));
    const answers = await Promise.allSettled(asked);
    // What another server does not tell is left out.
    if (answers[0].status === "rejected") {
      throw answers[0].reason;
    }
    filter.offer(united(answers.flatMap(({ value }) => value ?? [])));
    return false;
  });
}

/** The jobs of the server `place`, page by page. */
function jobsOf(place, asked, list, signal) {
  const isFiltered = PARTS.some((part) => part !== "server" && asked[part]);
  const query = queryOf({ ...asked, server: "" });
  repeat(signal, isFiltered ? WAIT_FILTERED : WAIT, async () => {
    const page = await get(place.api(`/jobs?${query}`), signal);
    const jobs = page.jobs.map((job) => ({ ...job, place }));
    const draw = (steps) => {
      const shown = isFiltered && page.total === 0 ? noMatch() : jobList(jobs, steps);
      refresh(list, shown, pager(page, asked));
    };
    // The steps of a list that is new take a while.
    draw(known(jobs));
    draw(await details(jobs, signal));
  });
}

/** The last jobs of every server in one list. */
function allJobs(asked, list, signal) {
  const isFiltered = PARTS.some((part) => asked[part]);
  const query = queryOf({ ...asked, page: 1 });
  const load = async (place) => {
    const page = await get(place.api(`/jobs?${query}`), signal);
    const jobs = page.jobs.map((job) => ({ ...job, place }));
    return { jobs, total: page.total, steps: await details(jobs, signal) };
  };
  gather(signal, isFiltered ? WAIT_FILTERED : WAIT, load, (parts, missing) => {
    const jobs = merged(parts);
    const steps = new Map(parts.flatMap(([, part]) => [...part.steps]));
    const total = parts.reduce((sum, [, part]) => sum + part.total, 0);
    const shown = jobs.slice(0, TOGETHER);
    refresh(
      list,
      missingLine(missing),
      isFiltered && total === 0 ? noMatch() : jobList(shown, steps),
      total > shown.length && el("p", { class: "muted older" }, t("jobs.older_of_server")),
    );
  });
}

/** The jobs that the query `query` of the address asks for. */
export function jobsView(root, signal, query) {
  const asked = askedFor(query);
  const filter = new Filter(asked);
  const list = el("div", {}, loading(t("loading")));
  show(root, el("h1", {}, t("menu.jobs")), filter.element, list);
  const place = isFleet() ? placeOfKey(asked.server) : HERE;
  if (asked.server && !place) {
    show(list, noMatch());
    return;
  }
  const chosen = place ? [place] : places().filter(({ isConnected }) => isConnected);
  offerChoices(filter, chosen, signal);
  if (place) {
    jobsOf(place, asked, list, signal);
  } else {
    allJobs(asked, list, signal);
  }
}
