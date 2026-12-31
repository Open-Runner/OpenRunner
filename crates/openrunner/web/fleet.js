/** The page of all servers, and the code with which another one joins. */

import { get, post } from "./api.js";
import { ask } from "./ask.js";
import { el, icon, refresh, show } from "./dom.js";
import { gather, places } from "./servers.js";
import { ago, dateTime, errorText, t } from "./texts.js";

const WAIT = 3000;

/** The steps for the other server, with the code that it asks for. */
function codeSteps({ code, url }, close) {
  const line = (text) => el("code", { class: "command" }, text);
  return [
    el("p", {}, el("strong", {}, t("servers.add"))),
    ...(url
      ? [
          el("p", {}, t("servers.code.command")),
          line(`openrunner join ${url}`),
          el("p", {}, t("servers.code.code")),
          line(code),
          el("p", { class: "muted" }, t("servers.code.about")),
        ]
      : [el("p", { class: "notice" }, t("servers.code.no_url"))]),
    el(
      "div",
      { class: "ask-buttons" },
      el("button", { type: "button", class: "button primary", on: { click: close } }, t("servers.code.done")),
    ),
  ];
}

/** Asks for the password of this page and shows the code then. */
function askForCode(signal) {
  const failure = el("p", { class: "failure", role: "alert", hidden: true });
  const attributes = { id: "code-password", type: "password", autocomplete: "current-password" };
  const password = el("input", { ...attributes, required: true });
  const button = el("button", { class: "button primary" }, t("servers.code.make"));
  const close = () => dialog.close();
  const submit = async (event) => {
    event.preventDefault();
    failure.hidden = true;
    button.disabled = true;
    try {
      const answer = await post("/api/servers/code", { password: password.value });
      dialog.replaceChildren(el("div", { class: "code-steps" }, ...codeSteps(answer, close)));
    } catch (error) {
      failure.textContent = errorText(error.code);
      failure.hidden = false;
      button.disabled = false;
      password.select();
    }
  };
  const back = el("button", { type: "button", class: "button", on: { click: close } }, t("ask.back"));
  const dialog = el(
    "dialog",
    { class: "ask", "aria-label": t("servers.add") },
    el(
      "form",
      { on: { submit } },
      el("p", {}, el("strong", {}, t("servers.add"))),
      el("label", { for: "code-password" }, t("servers.code.password")),
      password,
      failure,
      el("div", { class: "ask-buttons" }, back, button),
    ),
  );
  dialog.addEventListener("close", () => dialog.remove());
  signal.addEventListener("abort", close, { once: true });
  document.body.append(dialog);
  dialog.showModal();
}

/** The button that starts to add a server; `kind` is its look. */
export function addButton(signal, kind) {
  const click = () => askForCode(signal);
  return el("button", { type: "button", class: kind, on: { click } }, t("servers.add"));
}

/** What a server does now, or since when it is away. */
function doingOf(place, status) {
  if (status) {
    const count = status.registrations.filter(({ busy }) => busy).length;
    return count === 0 ? t("status.idle") : t("servers.jobs", { count });
  }
  const seen = place.member?.seen_at;
  return seen ? t("servers.away", { ago: ago(seen) }) : t("servers.never");
}

function serverRow(place, status) {
  const about = status ?? place.member?.about;
  const dot = status ? (status.registrations.some(({ busy }) => busy) ? "busy" : "connected") : "failed";
  const seen = place.member?.seen_at;
  return el(
    "li",
    { class: "row" },
    el("span", { class: `dot dot-${dot}`, "aria-hidden": "true" }),
    el(
      "p",
      { class: "row-main row-name" },
      el("a", { href: place.href("/system") }, place.name),
      about && el("span", { class: "muted" }, `${about.os} ${about.architecture}`),
      about && el("span", { class: "muted" }, about.version),
    ),
    status?.new_version && el("span", { class: "update-mark" }, t("servers.new", { version: status.new_version })),
    el("span", { class: "row-state muted", title: !status && seen ? dateTime(seen) : null }, doingOf(place, status)),
    icon("chevron"),
  );
}

/** Whether a server can install a newer version now. */
export function canUpdate({ status, operation }) {
  return Boolean(status.new_version && status.can_update && !status.restarting && operation?.state !== "running");
}

/** Shows every server. */
/** Starts the update of each place with `start` and tells which ones refused it. */
export async function updateEach(started, start) {
  const answers = await Promise.allSettled(started.map(start));
  return answers.flatMap(({ reason }, index) =>
    reason ? [{ name: started[index].name, code: reason.code }] : [],
  );
}

export function fleetView(root, signal) {
  const list = el("ul", { class: "rows" });
  const failures = el("div", {});
  let open = [];
  const updateAll = async () => {
    const names = open.map(({ name }) => name).join(", ");
    if (!(await ask(t("servers.update.question", { names }), t("servers.update"), signal))) {
      return;
    }
    button.disabled = true;
    const refused = await updateEach(open, (place) => post(place.api("/update"), {}));
    show(
      failures,
      ...refused.map(({ name, code }) => el("p", { class: "failure" }, `${name}: ${errorText(code)}`)),
    );
    button.disabled = false;
  };
  const button = el(
    "button",
    { type: "button", class: "button", hidden: true, on: { click: updateAll } },
    t("servers.update"),
  );
  const head = el(
    "header",
    { class: "page-head" },
    el("h1", {}, t("menu.servers")),
    el("div", { class: "head-buttons" }, button, addButton(signal, "button primary")),
  );
  const load = async (place) => {
    const [status, answer] = await Promise.all([
      get(place.api("/status"), signal),
      get(place.api("/operation"), signal),
    ]);
    return { status, operation: answer.operation };
  };
  gather(signal, WAIT, load, (parts) => {
    const known = new Map(parts.map(([{ key }, part]) => [key, part]));
    open = parts.filter(([, part]) => canUpdate(part)).map(([place]) => place);
    button.hidden = open.length === 0;
    refresh(list, ...places().map((place) => serverRow(place, known.get(place.key)?.status)));
    if (!root.contains(list)) {
      show(root, head, failures, list);
    }
  });
}
