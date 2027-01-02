/**
 * Who may open this page: the admin with a password, and people through a
 * login provider. Each change needs the word of the reader again, which is the
 * password, or for a person of the provider a new login there.
 */

import { get, post, report } from "./api.js";
import { ask } from "./ask.js";
import { el, show } from "./dom.js";
import { errorText, t, TEXTS } from "./texts.js";

/** The settings of the server that the rows are about. */
const PASSWORD_KEYS = ["web_admin_user", "web_admin_password_hash"];
const MCP_KEY = "mcp_token_hash";

/**
 * The text for the reason in `query`, the one of the address that a login
 * through the provider came back to; null without a known reason, since
 * everybody can write an address.
 */
export function ssoFailureOf(query) {
  const key = `sso.${new URLSearchParams(query).get("sso")}`;
  return Object.hasOwn(TEXTS.en, key) ? key : null;
}

/**
 * Starts a login through the provider. With `keepsPage` it goes on in another
 * tab, so this page loses nothing. Resolves to whether this page stays; it
 * goes when the browser opens no tab.
 */
export async function toProvider(keepsPage, { open, leave }) {
  // The browser allows a new tab only right after the click.
  const tab = keepsPage ? open() : null;
  try {
    const { address } = await post("/api/sso/start", {});
    if (!tab) {
      leave(address);
      return false;
    }
    // The provider must not reach this page.
    tab.opener = null;
    tab.location = address;
    return true;
  } catch (error) {
    tab?.close();
    throw error;
  }
}

/** The entries of a list with one on each line. */
export function linesOf(text) {
  return text
    .split(/[\n,;]/)
    .map((line) => line.trim())
    .filter(Boolean);
}

/** What the page sends for the client secret: null keeps the one there is. */
export function secretOf(typed, hasSecret) {
  return typed === "" && hasSecret ? null : typed;
}

/**
 * Resolves to the login of this page when the reader can go on with a change.
 * A person who has not signed in again goes to the provider first and comes
 * back to `place`; null then, and when the reader goes back.
 */
export async function readyToChange(signal, place) {
  const access = await get("/api/access", signal);
  if (!access.is_person || access.is_confirmed) {
    return access;
  }
  if (await ask(t("access.confirm"), t("access.confirm.go"), signal, "button primary")) {
    const { address } = await post("/api/access/confirm", { place });
    window.dispatchEvent(new CustomEvent("leave", { detail: address }));
  }
  return null;
}

/** An input or another control with its name above it. */
export function field(name, text, attributes, tag = "input") {
  const id = `field-${name}`;
  const control = el(tag, { id, spellcheck: "false", ...attributes });
  if (attributes.value !== undefined) {
    control.value = attributes.value;
  }
  return { control, element: el("div", { class: "field" }, el("label", { for: id }, text), control) };
}

/** Opens a dialog with `content`; `signal` closes it. */
function open(title, content, signal) {
  const dialog = el("dialog", { class: "ask ask-form", "aria-label": title }, content);
  dialog.addEventListener("close", () => dialog.remove());
  signal.addEventListener("abort", () => dialog.close(), { once: true });
  document.body.append(dialog);
  dialog.showModal();
  return dialog;
}

const heading = (title) => el("p", {}, el("strong", {}, title));

/**
 * Asks for the values of `parts` and for the password of the admin, unless the
 * reader of `access` is a person. `send` gets the password and returns what
 * the dialog shows then; without it the dialog closes. `names` are the
 * controls behind the names in a refusal.
 */
export function askWithWord({ title, action, parts = [], names = {}, send, access }, signal) {
  const word = !access.is_person && field("word", t("access.word"), {
    type: "password",
    autocomplete: "current-password",
    required: true,
  });
  const failure = el("p", { class: "failure", role: "alert", hidden: true });
  const button = el("button", { class: "button primary" }, action);
  const close = () => dialog.close();
  const fail = (error) => {
    if (error.code === "signed_out") {
      close();
      report(error);
      return;
    }
    failure.textContent = errorText(error.code, names[error.key]?.name);
    failure.hidden = false;
    const wrong = error.code === "wrong_password" ? word.control : names[error.key]?.control;
    wrong?.focus();
    wrong?.select?.();
  };
  const submit = async (event) => {
    event.preventDefault();
    failure.hidden = true;
    button.disabled = true;
    try {
      const result = await send(word ? word.control.value : null);
      if (result) {
        dialog.replaceChildren(el("div", { class: "code-steps" }, heading(title), ...result, closing(close)));
      } else {
        close();
      }
    } catch (error) {
      fail(error);
    }
    button.disabled = false;
  };
  const back = el("button", { type: "button", class: "button", on: { click: close } }, t("ask.back"));
  const form = el(
    "form",
    { on: { submit }, autocomplete: "off" },
    heading(title),
    ...parts,
    word && word.element,
    failure,
    el("div", { class: "ask-buttons" }, back, button),
  );
  const dialog = open(title, form, signal);
}

function closing(close) {
  return el(
    "div",
    { class: "ask-buttons" },
    el("button", { type: "button", class: "button primary", on: { click: close } }, t("access.close")),
  );
}

const line = (text) => el("code", { class: "command" }, text);

function passwordDialog(access, done, signal) {
  const user = field("user", t("login.user"), { autocomplete: "username", value: access.admin ?? "", required: true });
  const next = field("new", t("access.password.new", { count: access.min_password }), {
    type: "password",
    autocomplete: "new-password",
    minlength: access.min_password,
    required: true,
  });
  const send = async (password) => {
    await post("/api/access/password", { password, user: user.control.value, new: next.control.value });
    done();
  };
  const names = { web_admin_user: { name: t("login.user"), control: user.control } };
  const parts = [user.element, next.element];
  askWithWord({ title: t("access.password"), action: t("access.password.save"), parts, names, send, access }, signal);
}

function tokenDialog(access, done, signal) {
  const send = async (password) => {
    const { token } = await post("/api/access/mcp-token", { password });
    done();
    return [
      access.mcp_url && el("p", {}, t("access.mcp.address")),
      access.mcp_url && line(access.mcp_url),
      el("p", {}, t("access.mcp.token")),
      line(token),
      el("p", { class: "muted" }, t("access.mcp.once")),
    ].filter(Boolean);
  };
  const parts = access.has_mcp_token ? [el("p", {}, t("access.mcp.replaces"))] : [];
  askWithWord({ title: t("access.mcp"), action: t("access.mcp.make"), parts, send, access }, signal);
}

function ssoDialog(access, done, signal) {
  const now = access.sso;
  const text = (name) => t(`access.sso.${name}`);
  const issuer = field("issuer", text("issuer"), {
    type: "url",
    placeholder: "https://sso.example.com",
    value: now?.issuer ?? "",
    required: true,
  });
  const client = field("client-id", text("client_id"), { value: now?.client_id ?? "", required: true });
  const secret = field("client-secret", text("client_secret"), {
    type: "password",
    autocomplete: "new-password",
    placeholder: now?.has_secret ? text("kept") : null,
  });
  const allowed = field(
    "allowed",
    text("allowed"),
    { rows: "3", placeholder: "example.com\nperson@example.com", value: now?.allowed.join("\n") ?? "", required: true },
    "textarea",
  );
  const send = async (password) => {
    const sso = {
      issuer: issuer.control.value,
      client_id: client.control.value,
      client_secret: secretOf(secret.control.value, now?.has_secret),
      allowed: linesOf(allowed.control.value),
    };
    await post("/api/access/sso", { password, sso });
    done();
  };
  const address = (name, value) => el("div", { class: "field" }, el("p", {}, text(name)), line(value));
  const addresses = [address("redirect", access.redirect), address("logout_notice", access.logout_notice)];
  const named = { issuer, client_id: client, client_secret: secret, allowed };
  const names = Object.fromEntries(
    Object.entries(named).map(([name, { control }]) => [name, { name: text(name), control }]),
  );
  const parts = [...addresses, issuer.element, client.element, secret.element, allowed.element];
  askWithWord({ title: text("title"), action: text("save"), parts, names, send, access }, signal);
}

/** Asks before `path` takes something away. */
function removal(path, text) {
  return (access, done, signal) => {
    const send = async (password) => {
      await post(path, { password });
      done();
    };
    const parts = [el("p", {}, t(`${text}.about`))];
    askWithWord({ title: t(text), action: t(text), parts, send, access }, signal);
  };
}

function row(name, about, ...buttons) {
  return el(
    "div",
    { class: "setting" },
    el("div", {}, el("p", { class: "setting-name" }, name), about && el("p", { class: "muted" }, about)),
    el("div", { class: "setting-buttons" }, ...buttons),
  );
}

/** What stands below the name of the login through a provider, for `t`. */
export function ssoState({ sso, sso_is_broken: isBroken, redirect }) {
  if (isBroken) {
    return ["access.sso.broken"];
  }
  if (!redirect) {
    return ["access.sso.no_url"];
  }
  return sso ? ["access.sso.on", { issuer: sso.issuer }] : ["access.sso.off"];
}

const isLocked = (access, keys) => keys.some((key) => access.locked.includes(key));

/** The row of the password; `button` makes a button that opens a dialog. */
function passwordRow(access, button) {
  const name = t("access.password");
  return isLocked(access, PASSWORD_KEYS)
    ? row(name, t("settings.locked"))
    : row(name, access.admin ?? t("access.password.none"), button(t("access.change"), passwordDialog));
}

function ssoRow(access, button) {
  const remove = removal("/api/access/sso/remove", "access.sso.remove");
  return row(
    t("access.sso.title"),
    t(...ssoState(access)),
    (access.sso || access.sso_is_broken) && button(t("access.sso.remove"), remove),
    access.redirect && button(t(access.sso ? "access.change" : "access.sso.set_up"), ssoDialog),
  );
}

function mcpRow(access, button) {
  const name = t("access.mcp");
  if (isLocked(access, [MCP_KEY])) {
    return row(name, t("settings.locked"));
  }
  const remove = removal("/api/access/mcp-token/remove", "access.mcp.remove");
  return row(
    name,
    t(access.has_mcp_token ? "access.mcp.on" : "access.mcp.off"),
    access.has_mcp_token && button(t("access.mcp.remove"), remove),
    button(t("access.mcp.make"), tokenDialog),
  );
}

/** The part of the settings about the login of this page. */
export function accessPart(signal) {
  const rows = el("div", {});
  const failure = el("p", { class: "failure", role: "alert", hidden: true });
  const load = async () => {
    try {
      draw(await get("/api/access", signal));
    } catch (error) {
      if (!signal.aborted) {
        report(error);
      }
    }
  };
  const button = (text, dialog) => {
    const click = async () => {
      failure.hidden = true;
      try {
        const access = await readyToChange(signal, "settings");
        if (access) {
          dialog(access, load, signal);
        }
      } catch (error) {
        if (error.code === "signed_out") {
          report(error);
          return;
        }
        failure.textContent = errorText(error.code);
        failure.hidden = false;
      }
    };
    return el("button", { type: "button", class: "button", on: { click } }, text);
  };
  const draw = (access) => {
    show(rows, ...[passwordRow, ssoRow, mcpRow].map((make) => make(access, button)));
  };
  load();
  return el("section", { class: "settings" }, el("h2", {}, t("settings.group.access")), failure, rows);
}
