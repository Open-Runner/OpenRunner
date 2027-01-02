/** The page of one registration: what it does, its jobs and its settings. */

import { get, post, repeat } from "./api.js";
import { el, nameTab, refresh, show } from "./dom.js";
import { doing, hasProblem, jobList, placeOf, registrationName } from "./jobs.js";
import { isRunning, latest, showResult } from "./operation.js";
import {
  box,
  control,
  fail,
  failureLine,
  isGitHub,
  readAll,
  requestOf,
  textFor,
  tokenControls,
} from "./registrations.js";
import { isFleet, serverName } from "./servers.js";
import { settingsForm } from "./settings.js";
import { details, known } from "./steps.js";
import { t } from "./texts.js";

const WAIT = 3000;

/** The jobs of the registration that are shown. */
const RECENT = 5;

/** The part with the token for a removal. Only GitHub has a token for it. */
function removalToken(server, controls) {
  const [kind, token] = ["kind", "token"].map((key) => controls.get(key).element);
  const onlyPat = !isGitHub(server);
  if (onlyPat) {
    controls.get("kind").write("pat");
  }
  const choice = [el("label", { for: kind.id }, t("token.kind")), kind];
  return el(
    "fieldset",
    {},
    ...(onlyPat ? [] : choice),
    el("label", { for: token.id }, t(onlyPat ? "token.pat" : "token")),
    token,
    el("p", { class: "muted" }, textFor(server, "remove.about.token")),
  );
}

/** Asks for the token and removes the registration; `signal` ends it. */
export function askToRemove({ name, busy, server_type: server }, place, signal, started) {
  const failure = failureLine();
  const local = control(el("input", { type: "checkbox", id: "remove-local" }));
  const controls = new Map(tokenControls("remove", "token.removal"));
  const secret = removalToken(server, controls);
  local.element.addEventListener("change", () => {
    secret.disabled = local.read();
  });
  const button = el("button", { class: "button danger" }, t("registrations.remove"));
  const submit = async (event) => {
    event.preventDefault();
    failure.hidden = true;
    button.disabled = true;
    const values = local.read() ? new Map() : readAll(controls);
    const body = { registration: name, local: local.read(), ...requestOf(values) };
    try {
      const { operation } = await post(place.api("/registrations/remove"), body);
      dialog.close();
      started(operation);
    } catch (error) {
      button.disabled = false;
      fail(failure, error);
    }
  };
  const back = () => dialog.close();
  const dialog = el(
    "dialog",
    { class: "ask", "aria-labelledby": "question" },
    el(
      "form",
      { on: { submit } },
      el("p", { id: "question" }, el("strong", {}, t("remove.question", { name }))),
      el("p", {}, t("remove.about")),
      busy && el("p", { class: "notice" }, t("remove.busy")),
      secret,
      box("remove.local", "remove.about.local", local),
      failure,
      el(
        "div",
        { class: "ask-buttons" },
        el("button", { type: "button", class: "button", on: { click: back } }, t("ask.back")),
        button,
      ),
    ),
  );
  dialog.addEventListener("close", () => dialog.remove());
  signal.addEventListener("abort", back, { once: true });
  document.body.append(dialog);
  dialog.showModal();
}

function head(registration, place) {
  const server = serverName(place);
  const [title, name] = registrationName(registration);
  const address = placeOf(registration.url);
  const { link, busy, failure, job } = registration;
  const does = doing(registration);
  return [
    el("h1", {}, title),
    el(
      "p",
      { class: "registration-about" },
      el("span", {
        class: `dot dot-${busy && link === "connected" ? "busy" : link}`,
        "aria-hidden": "true",
      }),
      job ? el("a", { href: place.href(`/jobs/${job}`) }, does) : el("span", {}, does),
      name,
      server,
      address?.href && el("a", { href: address.href, target: "_blank", rel: "noopener noreferrer" }, t("registration.open")),
    ),
    failure && el("p", { class: hasProblem(registration) ? "failure" : "notice" }, failure),
  ];
}

/** The last jobs of the registration `name` of the server `place` in `root`. */
function showJobs(root, name, place, signal) {
  const query = new URLSearchParams({ registration: name });
  const all = new URLSearchParams([...(isFleet() ? [["server", place.key]] : []), ...query]);
  // The filter reads the record of each job, so it is asked for less often.
  repeat(signal, 10000, async () => {
    const page = await get(place.api(`/jobs?${query}`), signal);
    const jobs = page.jobs.slice(0, RECENT).map((job) => ({ ...job, place }));
    const draw = (steps) =>
      refresh(
        root,
        el("h2", {}, t("status.recent")),
        jobList(jobs, steps),
        page.total > jobs.length &&
          el("a", { class: "more", href: `#/jobs?${all}` }, t("registration.all_jobs")),
      );
    draw(known(jobs));
    draw(await details(jobs, signal));
  });
}

/**
 * Shows the registration `name` of the server `place` with what was typed in its settings before,
 * `kept`. Returns the function that gives what is typed and not saved.
 */
export function registrationView(root, signal, { name, place }, kept = null) {
  const result = el("p", { class: "result", role: "status", hidden: true });
  const info = el("div", {});
  const jobs = el("section", {});
  const settings = settingsForm(signal, { registration: name, place }, kept);
  const back = el("a", { class: "back", href: "#/registrations" }, t("menu.registrations"));
  let operation = null;
  let registration = null;
  const remove = el(
    "button",
    {
      type: "button",
      class: "button danger",
      on: { click: () => askToRemove(registration, place, signal, update) },
    },
    t("registration.remove"),
  );
  const update = (next) => {
    operation = next;
    const isOurs = operation?.kind === "remove" && operation.name === name;
    showResult(result, isOurs ? operation : null);
    remove.disabled = isRunning(operation);
  };
  const top = el("header", { class: "page-head" }, info, remove);
  nameTab(name);
  repeat(signal, WAIT, async () => {
    const [status, answer] = await Promise.all([
      get(place.api("/status"), signal),
      get(place.api("/operation"), signal),
    ]);
    update(latest(operation, answer.operation));
    registration = status.registrations.find((one) => one.name === name);
    if (!registration) {
      const text = el("p", { class: "empty" }, t("error.unknown_registration"));
      show(root, back, el("h1", {}, name), result, text);
      return isRunning(operation);
    }
    refresh(info, ...head(registration, place));
    if (!root.contains(top)) {
      const own = el("section", {}, el("h2", {}, t("registration.settings")), settings.element);
      show(root, back, top, result, jobs, own);
      showJobs(jobs, name, place, signal);
    }
    return true;
  });
  return settings.unsaved;
}
