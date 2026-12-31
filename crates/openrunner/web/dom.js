/** Builds elements. A text is only ever added as text, never as markup. */

const SVG = "http://www.w3.org/2000/svg";

/** The strokes of each icon in a box of 16 by 16. */
const ICONS = {
  check: "M4 8.5l2.7 2.7L12 5.8",
  cross: "M5 5l6 6M11 5l-6 6",
  dash: "M4.5 8h7",
  ring: "M8 1.8a6.2 6.2 0 1 0 6.2 6.2",
  mark: "M8 4.2v4.6M8 11.4v.4",
  circle: "M8 3.6a4.4 4.4 0 1 0 0 8.8 4.4 4.4 0 0 0 0-8.8",
  chevron: "M6 4l4 4-4 4",
  search: "M10.6 10.6L14 14M12 7A5 5 0 1 1 2 7a5 5 0 0 1 10 0",
  down: "M4 6l4 4 4-4",
  sun: "M8 5.2a2.8 2.8 0 1 0 0 5.6 2.8 2.8 0 0 0 0-5.6M8 1.2v1.4M8 13.4v1.4M1.2 8h1.4M13.4 8h1.4M3.2 3.2l1 1M11.8 11.8l1 1M12.8 3.2l-1 1M4.2 11.8l-1 1",
  moon: "M13.4 9.6A5.8 5.8 0 0 1 6.4 2.6a5.8 5.8 0 1 0 7 7",
};

function setAttribute(element, name, value) {
  if (name === "on") {
    for (const [event, listener] of Object.entries(value)) {
      element.addEventListener(event, listener);
    }
  } else if (value !== null && value !== undefined && value !== false) {
    element.setAttribute(name, value === true ? "" : value);
  }
}

/**
 * Makes an element. `attributes.on` holds the event listeners; a child is a
 * node, a text or nothing.
 */
export function el(tag, attributes = {}, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    setAttribute(element, name, value);
  }
  // One by one, because a call takes only so many arguments.
  for (const child of children.flat()) {
    if (child || child === 0) {
      element.append(child);
    }
  }
  return element;
}

/** Makes the elements of a tree of `[tag, attributes, ...children]` and texts. */
export function build(tree) {
  if (typeof tree === "string") {
    return document.createTextNode(tree);
  }
  const [tag, attributes, ...children] = tree;
  return el(tag, attributes, ...children.map(build));
}

/** An icon that only decorates the text beside it. */
export function icon(name) {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", `icon icon-${name}`);
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", ICONS[name]);
  svg.append(path);
  return svg;
}

/**
 * The other one of the light and the dark theme. A choice that is the same as
 * the one of the system follows the system again.
 */
export function nextTheme(chosen, isSystemDark) {
  const system = isSystemDark ? "dark" : "light";
  const shown = chosen === "system" ? system : chosen;
  const next = shown === "dark" ? "light" : "dark";
  return next === system ? "system" : next;
}

/** Names the page in the title of the browser tab. */
export function nameTab(text) {
  document.title = `${text} - OpenRunner`;
}

/** What stands in a page until its data is there; `text` comes only after a while. */
export function loading(text) {
  return el("p", { class: "loading muted", role: "status" }, text);
}

/**
 * Replaces what `container` shows and keeps the focus on the link that had
 * it.
 */
export function show(container, ...children) {
  const focused = container.contains(document.activeElement)
    ? document.activeElement.getAttribute("href")
    : null;
  container.replaceChildren(...children.flat().filter(Boolean));
  if (focused) {
    container.querySelector(`a[href="${CSS.escape(focused)}"]`)?.focus();
  }
}

/** Shows `children`, unless `container` looks like them already. */
export function refresh(container, ...children) {
  const next = el("div", {}, ...children.flat().filter(Boolean));
  if (next.innerHTML !== container.innerHTML) {
    show(container, ...next.childNodes);
  }
}

/** Changes the address of the page and leaves the view as it is. */
export function replaceAddress(hash) {
  history.replaceState(null, "", hash);
  window.dispatchEvent(new CustomEvent("moved"));
}
