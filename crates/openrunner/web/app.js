/** The frame of the page: the login, the top bar and the choice of the view. */

import { ssoFailureOf, toProvider } from "./access.js";
import { accountsView } from "./accounts.js";
import { get, post, Problems, repeat, report } from "./api.js";
import { ask } from "./ask.js";
import { el, icon, loading, nameTab, nextTheme, show } from "./dom.js";
import { watchFields } from "./fields.js";
import { fleetView } from "./fleet.js";
import { answerOf, giveAnswer, hasChosen, installAddress } from "./github_app.js";
import { jobView } from "./job.js";
import { jobsView } from "./jobs.js";
import { nowView } from "./now.js";
import { registrationView } from "./registration.js";
import { additionView, registrationsView } from "./registrations.js";
import { searchField } from "./search.js";
import { addressOf, followServers, isFleet, keepServers } from "./servers.js";
import { settingsView } from "./settings.js";
import { systemView } from "./system.js";
import { errorText, language, t, TEXTS } from "./texts.js";

const MENU = [
  ["#/", "menu.now"],
  ["#/jobs", "menu.jobs"],
  ["#/registrations", "menu.registrations"],
  ["#/accounts", "menu.accounts"],
  ["#/settings", "menu.settings"],
];

/** The last entry: this server, or all of them. */
const lastEntry = () => (isFleet() ? ["#/servers", "menu.servers"] : ["#/system", "menu.system"]);

/** The entries of the menu for pages that it does not name. */
const PARENTS = { add: "registrations" };

/** The answer of GitHub is given again each 2 s, for 5 minutes at most. */
const ANSWER_WAIT = 2000;
const ANSWER_TRIES = 150;

const app = document.getElementById("app");
const notice = el("p", { class: "notice", role: "alert", hidden: true });

/** Ends the calls of the view that is shown. */
let view = new AbortController();
/** Draws the page again after the language has changed. */
let draw = start;
/**
 * Gives what the reader typed in the view and did not save, or null. It
 * outlives the end of the session, so that the next login finds it.
 */
let unsaved = () => null;
/** The path of the view that `unsaved` is about. */
let unsavedPath = "";
/**
 * What GitHub sent the browser back with after it registered an App. The
 * code in it is a secret, so the address loses it at once.
 */
let created = answerOf(location.search);
/** Whether GitHub sent the browser back after the choice of repositories. */
let chosen = hasChosen(location.search);
/** A text that the notice shows until the reader goes to another view. */
let lasting = null;
const problems = new Problems();
/** Whether a session was open in this page, which then has work to keep. */
let wasSignedIn = false;
/** Why a login through the provider failed, until the page has told it. */
let ssoFailure = ssoFailureOf(location.search);
if (ssoFailure) {
  history.replaceState(null, "", location.pathname);
}
if (created || chosen) {
  history.replaceState(null, "", `${location.pathname}#/accounts`);
}

function say(text) {
  notice.textContent = text ?? "";
  notice.hidden = !text;
}

/** Resolves to whether the view can go: nothing is lost or the reader agrees. */
async function canLeave() {
  return !unsaved() || ask(t("settings.ask.leave"), t("settings.leave"), view.signal);
}

window.addEventListener("beforeunload", (event) => {
  if (unsaved()) {
    event.preventDefault();
  }
});

// Another part of the page wants to go to the address `detail`.
window.addEventListener("leave", async ({ detail }) => {
  if (await canLeave()) {
    unsaved = () => null;
    location.assign(detail);
  }
});

watchFields();

window.addEventListener("problem", ({ detail }) => {
  if (detail.code === "signed_out") {
    loginPage();
  } else {
    problems.hear(detail);
    say(problems.code ? errorText(problems.code) : lasting);
  }
});

/** Keeps a choice; the page has it at once, also when that fails. */
async function prefer(choice) {
  try {
    await post("/api/preferences", choice);
  } catch (error) {
    report(error);
  }
}

/** A button beside the others that changes how the page looks or reads. */
function switchButton(name, attributes, click, ...content) {
  const all = { type: "button", id: `switch-${name}`, class: "switch", ...attributes };
  return el("button", { ...all, on: { click } }, ...content);
}

/** The buttons that change the theme and the language, each with one click. */
function switches() {
  const page = document.documentElement;
  const changeTheme = () => {
    const isDark = matchMedia("(prefers-color-scheme: dark)").matches;
    const theme = nextTheme(page.dataset.theme, isDark);
    page.dataset.theme = theme;
    prefer({ theme });
  };
  const next = language() === "tr" ? "en" : "tr";
  const changeLanguage = () => {
    page.lang = next;
    prefer({ language: next });
    draw();
    document.getElementById("switch-language")?.focus();
  };
  const theme = t("theme.change");
  // Both are in the language that the button leads to. The name for a screen
  // reader holds the visible text, which a voice command says.
  const name = TEXTS[next]["language.use"];
  const code = next.toUpperCase();
  return el(
    "div",
    { class: "switches" },
    switchButton("theme", { "aria-label": theme, title: theme }, changeTheme, icon("sun"), icon("moon")),
    switchButton(
      "language",
      { "aria-label": `${code}, ${name}`, title: name, lang: next },
      changeLanguage,
      code,
    ),
  );
}

/**
 * Opens a session and asks for it, since a browser may not keep its cookie:
 * the error says so then.
 */
async function signIn(user, password) {
  await post("/api/login", { user, password });
  try {
    return await get("/api/session");
  } catch (error) {
    throw error.code === "signed_out" ? new Error(t("login.cookie")) : error;
  }
}

/** Keeps what was typed for the next login, but no token. */
function dropSecret() {
  const kept = unsaved();
  delete kept?.secret;
  unsaved = () => kept;
}

/** The logo, which only decorates the text beside it. */
function logo(size) {
  return el("img", { src: "/favicon.svg", alt: "", width: size, height: size });
}

/** Whether the server lets people in through a provider at this address. */
async function hasSso() {
  try {
    return (await get("/api/sso")).origin === location.origin;
  } catch (error) {
    say(errorText(error.code));
    return false;
  }
}

/** The way in through the provider, above the one with the password. */
function ssoLogin(failure) {
  const click = async () => {
    button.disabled = true;
    try {
      const stays = await toProvider(wasSignedIn || created !== null, {
        open: () => window.open("about:blank"),
        leave: (address) => location.assign(address),
      });
      if (stays) {
        hint.hidden = false;
        button.disabled = false;
        enterWhenSignedIn();
      }
    } catch (error) {
      failure.textContent = errorText(error.code);
      failure.hidden = false;
      button.disabled = false;
    }
  };
  const button = el("button", { type: "button", class: "button primary", on: { click } }, t("login.sso"));
  const hint = el("p", { class: "muted", role: "status", hidden: true }, t("login.sso.tab"));
  return [button, hint, el("p", { class: "login-or" }, el("span", {}, t("login.or")))];
}

/** Goes on with this page when a login in another tab opened a session. */
function enterWhenSignedIn() {
  view.abort();
  view = new AbortController();
  const look = async () => {
    await enter((await get("/api/session", view.signal)).user);
    return false;
  };
  // Until then each look is refused.
  repeat(view.signal, ANSWER_WAIT, look, () => {});
}

async function loginPage() {
  view.abort();
  bar.abort();
  dropSecret();
  window.onhashchange = null;
  draw = loginPage;
  problems.clear();
  say(null);
  nameTab(t("login.submit"));
  const isSso = await hasSso();
  const user = el("input", { name: "user", autocomplete: "username", required: true });
  const password = el("input", {
    name: "password",
    type: "password",
    autocomplete: "current-password",
    required: true,
  });
  const button = el("button", { class: isSso ? "button" : "button primary" }, t("login.submit"));
  const failure = el("p", { class: "failure", role: "alert", hidden: true });
  const submit = async (event) => {
    event.preventDefault();
    button.disabled = true;
    button.textContent = t("login.busy");
    failure.hidden = true;
    try {
      await enter((await signIn(user.value, password.value)).user);
    } catch (error) {
      failure.textContent = error.code ? errorText(error.code) : error.message;
      failure.hidden = false;
      password.value = "";
      password.focus();
    }
    button.disabled = false;
    button.textContent = t("login.submit");
  };
  const form = el(
    "form",
    { class: "login", on: { submit } },
    logo(64),
    el("h1", {}, t("login.title")),
    isSso && ssoLogin(failure),
    el("label", {}, t("login.user"), user),
    el("label", {}, t("login.password"), password),
    failure,
    button,
  );
  if (ssoFailure) {
    failure.textContent = t(ssoFailure);
    failure.hidden = false;
    ssoFailure = null;
  }
  show(app, el("main", { class: "login-page" }, notice, form, switches()));
  if (!isSso) {
    user.focus();
  }
}

async function signOut() {
  if (!(await canLeave())) {
    return;
  }
  try {
    const { address } = await post("/api/logout", {});
    unsaved = () => null;
    wasSignedIn = false;
    // The provider of the login sends the browser back to this page.
    if (address) {
      location.assign(address);
    } else {
      loginPage();
    }
  } catch (error) {
    report(error);
  }
}

const VIEWS = {
  "": ({ main }) => nowView(main, view.signal),
  jobs: ({ main, name, place, query }) =>
    name
      ? jobView(main, view.signal, encodeURIComponent(name), place)
      : jobsView(main, view.signal, query),
  registrations: ({ main, name, place, query, kept }) =>
    name
      ? registrationView(main, view.signal, { name, place }, kept)
      : registrationsView(main, view.signal, query),
  accounts: ({ main }) => accountsView(main, view.signal),
  add: ({ main, place, kept }) => additionView(main, view.signal, place, kept),
  settings: ({ main, place, query, kept }) => settingsView(main, view.signal, { place, query }, kept),
  servers: ({ main }) => fleetView(main, view.signal),
  system: ({ main, place }) => systemView(main, view.signal, place),
};

/** The menu entry of the section `section`, marked as the one that is open. */
function mark(links, section) {
  let current = null;
  const parent = section === "system" && isFleet() ? "servers" : PARENTS[section];
  for (const link of links) {
    if (link.getAttribute("href") === `#/${parent ?? section}`) {
      link.setAttribute("aria-current", "page");
      current = link;
    } else {
      link.removeAttribute("aria-current");
    }
  }
  return current;
}

/**
 * Shows the view of the address in `main` and marks its menu entry. `kept` is
 * what `unsaved` gave before the page was drawn again.
 */
function route(main, links, kept) {
  view.abort();
  view = new AbortController();
  unsaved = () => null;
  lasting = null;
  problems.clear();
  say(null);
  const { path, query, section, name, place } = addressOf(location.hash);
  const isKnown = Object.hasOwn(VIEWS, section);
  const title = mark(links, section)?.textContent ?? t("error.not_found");
  nameTab(title);
  if (!isKnown) {
    show(main, el("p", { class: "empty" }, t("error.not_found")));
    return;
  }
  // The name of a page about one thing is not known yet.
  main.replaceChildren(...(name ? [] : [el("h1", {}, title)]), loading(t("loading")));
  const own = path === unsavedPath ? kept : null;
  unsavedPath = path;
  const typed = VIEWS[section]({ main, name, place, query, kept: own });
  unsaved = typeof typed === "function" ? typed : () => null;
}

/**
 * Calls `follow` for each new address of the page. When the reader stays with
 * what is not saved, the address of the view comes back instead.
 */
function followAddress(follow) {
  let shown = location.hash;
  let asking = false;
  window.addEventListener("moved", () => (shown = location.hash), { signal: bar.signal });
  return async () => {
    // The open question is about each address that comes until its answer.
    if (asking) {
      return;
    }
    asking = true;
    const leaves = await canLeave();
    asking = false;
    if (!leaves) {
      history.replaceState(null, "", shown);
    } else if (location.hash !== shown) {
      shown = location.hash;
      follow();
    }
  };
}

/** The menu of the signed in `user`, which closes with a click elsewhere. */
function account(user, signal) {
  const docs = { href: t("menu.docs.address"), target: "_blank", rel: "noopener" };
  const menu = el(
    "details",
    { class: "account" },
    el("summary", {}, el("span", {}, user), icon("down")),
    el(
      "div",
      { class: "account-menu" },
      el("a", docs, t("menu.docs")),
      el("button", { type: "button", class: "button", on: { click: signOut } }, t("logout")),
    ),
  );
  document.addEventListener(
    "click",
    ({ target }) => {
      if (!menu.contains(target)) {
        menu.open = false;
      }
    },
    { signal },
  );
  menu.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && menu.open) {
      menu.open = false;
      menu.querySelector("summary").focus();
    }
  });
  return menu;
}

/** Ends what listens for the top bar that is shown. */
let bar = new AbortController();

/**
 * Keeps the heights of the top bar and of the menu for the styles until
 * `signal` ends it, because both grow when their content needs more lines.
 */
function keepHeights(top, menu, signal) {
  const { style } = document.documentElement;
  const watch = new ResizeObserver(() => {
    style.setProperty("--top", `${top.offsetHeight}px`);
    style.setProperty("--menu", `${menu.offsetHeight}px`);
  });
  watch.observe(top);
  watch.observe(menu);
  signal.addEventListener("abort", () => watch.disconnect(), { once: true });
}

/** The top bar and the view for the signed in `user`. */
function frame(user) {
  wasSignedIn = true;
  view.abort();
  bar.abort();
  bar = new AbortController();
  // It takes the focus when the reader goes to another view.
  const main = el("main", { id: "main", tabindex: "-1" });
  const links = [...MENU, lastEntry()].map(([href, key]) => el("a", { href }, t(key)));
  const menu = el("nav", { class: "menu", "aria-label": t("menu.label") }, ...links);
  const top = el(
    "header",
    { class: "top" },
    el("a", { class: "brand", href: "#/" }, logo(28), "OpenRunner"),
    menu,
    searchField(bar.signal),
    switches(),
    account(user, bar.signal),
  );
  show(app, top, el("div", { class: "content" }, notice, main));
  keepHeights(top, menu, bar.signal);
  const follow = followAddress(() => {
    const focused = main.contains(document.activeElement) && document.activeElement.id;
    route(main, links);
    window.scrollTo(0, 0);
    // The filter of the jobs is there again after a choice in it.
    const again = focused && document.getElementById(focused);
    (again || main).focus({ preventScroll: true });
  });
  window.onhashchange = follow;
  draw = () => frame(user);
  route(main, links, unsaved());
  followServers(bar.signal, () => draw());
}

/**
 * Shows the page of the signed in `user`. What GitHub sent the browser back
 * with goes to the server, once.
 */
async function enter(user) {
  const answer = created;
  const wantsRead = chosen;
  created = null;
  chosen = false;
  keepServers(await get("/api/servers"));
  frame(user);
  if (ssoFailure) {
    lasting = t(ssoFailure);
    ssoFailure = null;
    say(lasting);
  }
  if (answer) {
    await connect(answer);
  } else if (wantsRead) {
    await post("/api/github-app/read", {});
  }
}

const answerWait = () => new Promise((resolve) => setTimeout(resolve, ANSWER_WAIT));

/**
 * Gives the server the `answer` of GitHub and goes on to the choice of the
 * repositories, unless the reader has typed something here by then. The page
 * tells when the server refused the answer.
 */
async function connect(answer) {
  const refused = await giveAnswer(answer, {
    wait: answerWait,
    waiting: () => {
      lasting = t("app.waiting");
      say(lasting);
    },
    tries: ANSWER_TRIES,
  });
  if (refused === "signed_out") {
    created = answer;
    loginPage();
    return;
  }
  lasting = refused && errorText(refused);
  say(lasting);
  if (refused) {
    return;
  }
  const install = await installAddress({ wait: answerWait, tries: ANSWER_TRIES });
  if (install && !unsaved()) {
    location.assign(install);
  }
}

async function start() {
  try {
    await enter((await get("/api/session")).user);
  } catch (error) {
    if (error.code === "signed_out") {
      loginPage();
    } else {
      show(app, notice);
      say(errorText(error.code));
      setTimeout(start, 3000);
    }
  }
}

start();
