/** The search field at the top of each page. */

import { get, reportPoll } from "./api.js";
import { el, icon } from "./dom.js";
import { placeOf } from "./jobs.js";
import { together } from "./registrations.js";
import { HERE, places } from "./servers.js";
import { ACCESS, groupOf, SETTINGS } from "./settings.js";
import { settingName, t } from "./texts.js";

/** The results that are shown at most. */
const MOST = 9;

/** A text without the difference between capital and small letters. */
function plain(text) {
  return text.toLocaleLowerCase("en").replaceAll("ı", "i").replaceAll("i̇", "i");
}

/** The registrations of one address, which can be on more than one server. */
function registrationEntry(group) {
  const [{ name, url, place = HERE }] = group;
  const text = placeOf(url)?.text ?? name;
  const query = new URLSearchParams({ q: text });
  return {
    kind: "registration",
    text,
    also: group.map((one) => one.name).join(" "),
    href:
      group.length > 1
        ? `#/registrations?${query}`
        : place.href(`/registrations/${encodeURIComponent(name)}`),
  };
}

/** The registrations of every server that answers. */
async function allRegistrations(signal) {
  const asked = places().filter(({ isConnected }) => isConnected);
  const answers = await Promise.allSettled(
    asked.map(async (place) => {
      const { registrations } = await get(place.api("/status"), signal);
      return registrations.map((one) => ({ ...one, place }));
    }),
  );
  if (answers[0].status === "rejected") {
    throw answers[0].reason;
  }
  return answers.flatMap(({ value }) => value ?? []);
}

/** What `status` and `choices` have, as entries that the reader can look for. */
export function entriesOf(status, choices) {
  return [
    ...together(status.registrations).map(registrationEntry),
    ...choices.repositories.map((repository) => ({
      kind: "jobs",
      text: repository,
      also: "",
      href: `#/jobs?${new URLSearchParams({ repository })}`,
    })),
    ...SETTINGS.map((key) => ({
      kind: "setting",
      text: settingName(key),
      also: key,
      href: `#/settings?${new URLSearchParams({ group: groupOf(key), key })}`,
    })),
    ...["password", "sso.title", "mcp"].map((name) => ({
      kind: "setting",
      text: t(`access.${name}`),
      also: t("settings.group.access"),
      href: `#/settings?${new URLSearchParams({ group: ACCESS })}`,
    })),
  ];
}

/**
 * The entries that hold each word of `query`; those whose text begins with it
 * come first. None for an empty query.
 */
export function matches(entries, query) {
  const words = plain(query).split(/\s+/).filter(Boolean);
  if (words.length === 0) {
    return [];
  }
  const found = entries.filter(({ text, also }) => {
    const all = plain(`${text} ${also}`);
    return words.every((word) => all.includes(word));
  });
  const begins = ({ text }) =>
    plain(text)
      .split("/")
      .some((part) => part.startsWith(words[0]));
  return [...found.filter(begins), ...found.filter((one) => !begins(one))].slice(0, MOST);
}

/** The field with its list of results. `signal` ends its shortcut. */
export function searchField(signal) {
  let entries = [];
  let links = [];
  let chosen = -1;
  const list = el("div", { class: "results", id: "results", role: "listbox", hidden: true });
  const input = el("input", {
    type: "search",
    role: "combobox",
    placeholder: t("search.label"),
    "aria-label": t("search.label"),
    "aria-controls": "results",
    "aria-expanded": "false",
    "aria-autocomplete": "list",
    autocomplete: "off",
    spellcheck: "false",
  });

  const open = (isOpen) => {
    list.hidden = !isOpen;
    input.setAttribute("aria-expanded", String(isOpen));
  };
  const choose = (index) => {
    chosen = index;
    links.forEach((link, at) => link.setAttribute("aria-selected", String(at === index)));
    if (links[index]) {
      input.setAttribute("aria-activedescendant", links[index].id);
      links[index].scrollIntoView({ block: "nearest" });
    } else {
      input.removeAttribute("aria-activedescendant");
    }
  };
  const draw = () => {
    links = matches(entries, input.value).map(({ kind, text, href }, index) =>
      el(
        "a",
        { href, id: `result-${index}`, role: "option", tabindex: "-1", "aria-selected": "false" },
        el("span", { class: "result-text" }, text),
        el("span", { class: "muted" }, t(`search.${kind}`)),
      ),
    );
    const isAsked = input.value.trim() !== "";
    // A list of choices can hold nothing else, so this is one that cannot be chosen.
    const none = { class: "muted", role: "option", "aria-disabled": "true", "aria-selected": "false" };
    list.replaceChildren(...(links.length > 0 ? links : [el("p", none, t("search.none"))]));
    open(isAsked);
    choose(links.length > 0 ? 0 : -1);
  };
  const close = () => {
    input.value = "";
    open(false);
  };
  const load = async () => {
    try {
      const [registrations, choices] = await Promise.all([
        allRegistrations(signal),
        get("/api/job-choices", signal),
      ]);
      entries = entriesOf({ registrations }, choices);
      if (input.value) {
        draw();
      }
    } catch (error) {
      if (!signal.aborted) {
        reportPoll(error);
      }
    }
  };
  const keys = {
    ArrowDown: () => choose((chosen + 1) % links.length),
    ArrowUp: () => choose((chosen - 1 + links.length) % links.length),
    Enter: () => links[chosen]?.click(),
    Escape: () => (input.value ? close() : input.blur()),
  };
  input.addEventListener("focus", load);
  input.addEventListener("input", draw);
  input.addEventListener("keydown", (event) => {
    const isMove = event.key.startsWith("Arrow");
    if (Object.hasOwn(keys, event.key) && !(isMove && links.length === 0)) {
      event.preventDefault();
      keys[event.key]();
    }
  });
  // The click on a result must come before the list goes.
  list.addEventListener("mousedown", (event) => event.preventDefault());
  list.addEventListener("click", (event) => {
    if (event.target.closest("a")) {
      close();
      input.blur();
    }
  });
  input.addEventListener("blur", () => open(false));
  document.addEventListener(
    "keydown",
    (event) => {
      const isTyping = event.target.closest?.("input, textarea, select, dialog");
      if (event.key === "/" && !isTyping && !event.ctrlKey && !event.metaKey && !event.altKey) {
        event.preventDefault();
        input.focus();
      }
    },
    { signal },
  );
  return el("div", { class: "search", role: "search" }, icon("search"), input, list);
}
