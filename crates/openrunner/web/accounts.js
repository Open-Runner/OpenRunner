/** The page of the GitHub accounts that the server is connected with. */

import { get, post, repeat, report } from "./api.js";
import { ask } from "./ask.js";
import { el, refresh, show } from "./dom.js";
import { isRunning, latest, showResult } from "./operation.js";
import { dateTime, errorText, t } from "./texts.js";

const WAIT = 3000;
/** Where the owner deletes an App that no server uses any more. */
const APPS = "https://github.com/settings/apps";

/**
 * What the reader is told about the repositories of `account`: the text and
 * its values, the color of the dot, and whether it is a problem. A read
 * without a failure and without a number found the App installed nowhere.
 */
export function aboutAccount(account) {
  if (account.state !== "connected") {
    const values = { reason: account.reason };
    return { about: "accounts.broken", values, dot: "failed", isBad: true };
  }
  const { read } = account;
  if (!read) {
    return { about: "accounts.unread", values: {}, dot: "waiting", isBad: false };
  }
  if (read.failure) {
    return { about: "accounts.failed", values: { reason: read.failure }, dot: "failed", isBad: true };
  }
  if (read.repositories === null) {
    return { about: "accounts.nowhere", values: {}, dot: "waiting", isBad: false };
  }
  const values = { count: read.repositories };
  return { about: "accounts.repositories", values, dot: "connected", isBad: false };
}

/** Leaves the page for GitHub with the form that registers the App. */
function send({ action, manifest }) {
  const field = el("input", { type: "hidden", name: "manifest", value: manifest });
  const form = el("form", { method: "post", action, hidden: true }, field);
  document.body.append(form);
  form.submit();
}

/** Asks which account is added and goes to GitHub with it. */
function askForAccount(signal, isFirst) {
  const failure = el("p", { class: "failure", role: "alert", hidden: true });
  const kind = (value, text, isChosen) => {
    const on = { change: () => update() };
    const input = el("input", { type: "radio", name: "kind", value, checked: isChosen, on });
    return [input, el("label", { class: "choice" }, input, text)];
  };
  const [own, ownLabel] = kind("own", t("accounts.own"), isFirst);
  const [other, otherLabel] = kind("organization", t("accounts.organization"), !isFirst);
  const name = el("input", {
    name: "organization",
    "aria-label": t("accounts.organization.name"),
    placeholder: t("accounts.organization.name"),
    autocomplete: "off",
    autocapitalize: "off",
    spellcheck: "false",
  });
  const update = () => {
    name.hidden = !other.checked;
    name.required = other.checked;
    failure.hidden = true;
  };
  const button = el("button", { class: "button primary" }, t("accounts.go"));
  const submit = async (event) => {
    event.preventDefault();
    button.disabled = true;
    failure.hidden = true;
    try {
      const body = other.checked ? { organization: name.value } : {};
      send(await post("/api/github-app/connect", body));
    } catch (error) {
      button.disabled = false;
      if (error.code === "signed_out") {
        dialog.close();
        report(error);
        return;
      }
      failure.textContent = errorText(error.code);
      failure.hidden = false;
    }
  };
  const close = () => dialog.close();
  const back = el("button", { type: "button", class: "button", on: { click: close } }, t("ask.back"));
  const dialog = el(
    "dialog",
    { class: "ask", "aria-label": t("accounts.add") },
    el(
      "form",
      { on: { submit } },
      el("p", {}, el("strong", {}, t("accounts.add"))),
      el("div", { class: "choices" }, ownLabel, otherLabel),
      name,
      el("p", { class: "muted" }, t("accounts.about")),
      failure,
      el("div", { class: "ask-buttons" }, back, button),
    ),
  );
  update();
  dialog.addEventListener("close", () => dialog.remove());
  signal.addEventListener("abort", close, { once: true });
  document.body.append(dialog);
  dialog.showModal();
  (own.checked ? own : name).focus();
}

/** The name of `account`; one whose file is broken does not tell it. */
const nameOf = (account) => account.owner ?? t("accounts.unknown");

function accountRow(account) {
  const { about, values, dot, isBad } = aboutAccount(account);
  const name = nameOf(account);
  const at = account.read?.at;
  const choose = account.install && {
    class: "button",
    href: account.install,
    rel: "noreferrer",
    "aria-label": `${t("accounts.choose")}: ${name}`,
  };
  const remove = { type: "button", class: "button danger", "data-id": account.id };
  return el(
    "li",
    { class: "account-row" },
    el("span", { class: `dot dot-${dot}`, "aria-hidden": "true" }),
    el(
      "div",
      { class: "row-main" },
      el("strong", {}, name),
      el(
        "p",
        { class: isBad ? "reason" : "muted", title: at ? t("accounts.read", { at: dateTime(at) }) : null },
        t(about, values),
      ),
    ),
    el(
      "div",
      { class: "account-buttons" },
      choose && el("a", choose, t("accounts.choose")),
      account.id && el("button", { ...remove, "aria-label": `${t("accounts.remove")}: ${name}` }, t("accounts.remove")),
    ),
  );
}

/** Shows the connected accounts. */
export function accountsView(root, signal) {
  const result = el("p", { class: "result", role: "status", hidden: true });
  const list = el("div", {});
  let accounts = [];
  let operation = null;

  const add = (kind) => {
    const click = () => askForAccount(signal, accounts.length === 0);
    return el("button", { type: "button", class: kind, on: { click } }, t("accounts.add"));
  };
  const addOne = add("button primary");
  const head = el("header", { class: "page-head" }, el("h1", {}, t("menu.accounts")), addOne);

  const tellRemoved = (name) => {
    const link = el("a", { href: APPS, target: "_blank", rel: "noopener" }, t("accounts.removed.link"));
    result.replaceChildren(t("accounts.removed", { name }), " ", link);
    result.classList.remove("failed");
    result.hidden = false;
  };
  const removeOne = async (account) => {
    const name = nameOf(account);
    if (!(await ask(t("accounts.remove.question", { name }), t("accounts.remove"), signal))) {
      return;
    }
    try {
      await post("/api/accounts/remove", { id: account.id });
      removed = true;
      tellRemoved(name);
      await load();
    } catch (error) {
      report(error);
    }
  };
  /** Whether the line tells of a removal, which is later than each operation. */
  let removed = false;
  list.addEventListener("click", ({ target }) => {
    const account = accounts.find(({ id }) => id === target.dataset.id);
    if (account) {
      removeOne(account);
    }
  });

  const load = async () => {
    const [status, answer] = await Promise.all([
      get("/api/status", signal),
      get("/api/operation", signal),
    ]);
    accounts = status.accounts;
    operation = latest(operation, answer.operation);
    const isNews = operation?.kind === "connect";
    if (!removed || isRunning(operation)) {
      removed = false;
      showResult(result, isNews ? operation : null);
    }
    const isMember = status.center.state === "joined";
    addOne.hidden = isMember;
    addOne.disabled = isRunning(operation);
    refresh(
      list,
      isMember && el("p", { class: "notice news" }, t("accounts.member", { url: status.center.url })),
      accounts.length > 0 && el("ul", { class: "accounts" }, ...accounts.map(accountRow)),
      accounts.length === 0 && !isMember && el("p", { class: "empty" }, t("accounts.none")),
    );
    if (!root.contains(list)) {
      show(root, head, result, list);
    }
  };
  repeat(signal, WAIT, load);
}
