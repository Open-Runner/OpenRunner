/** Shows the log of one step and follows it while the step runs. */

import { get, repeat } from "./api.js";
import { el, icon } from "./dom.js";
import { LineReader, Outline } from "./log_lines.js";
import { stateIcon } from "./steps.js";
import { clock, elapsed, t } from "./texts.js";

const WAIT = 1500;

/** The lines that are shown before the reader asks for more. */
const LINES_AT_ONCE = 20000;

/** An error further down than this many lines gets a button that leads to it. */
const LINES_IN_SIGHT = 20;

/** The lines of one block, which the browser lays out only when seen. */
const BLOCK_LINES = 200;

/** The style of a color: 0 to 15 are classes, which the theme colors. */
function paint(element, name, color) {
  if (typeof color === "number") {
    element.classList.add(`${name}-${color}`);
  } else if (color) {
    element.style[name === "fg" ? "color" : "backgroundColor"] = color;
  }
}

/** How bright one part of a color is for the eye, from 0 to 1. */
function brightness(part) {
  const value = Number(part) / 255;
  return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
}

/** Whether black can be read better than white on `color`, a text like `rgb(1, 2, 3)`. */
export function isLight(color) {
  const parts = color.slice("rgb(".length, -1).split(",");
  const [red, green, blue] = parts.map(brightness);
  return 0.2126 * red + 0.7152 * green + 0.0722 * blue > 0.179;
}

/** A part of a line with its colors. */
export function pieceNode({ text, style }) {
  const marks = ["bold", "faint", "italic", "underline"].filter((mark) => style[mark]);
  if ((style.bg ?? null) !== null) {
    marks.push("painted");
  }
  if (typeof style.bg === "string") {
    marks.push(isLight(style.bg) ? "on-light" : "on-dark");
  }
  if (marks.length === 0 && (style.fg ?? null) === null) {
    return text;
  }
  const span = el("span", { class: marks.join(" ") }, text);
  paint(span, "fg", style.fg);
  paint(span, "bg", style.bg);
  return span;
}

function lineNode(line) {
  return el(
    "div",
    { class: `line line-${line.kind}` },
    el("span", { class: "number" }, String(line.number)),
    line.time && el("time", { datetime: line.time }, clock(line.time)),
    el("span", { class: "text" }, ...line.pieces.map(pieceNode)),
  );
}

/**
 * Shows in the first line of a step that the step runs. The result takes how
 * the step ended and its time.
 */
function stepState(node) {
  const state = el("span", { class: "line-state" }, stateIcon("running"));
  const time = el("span", { class: "line-took" });
  node.querySelector(".text").before(state);
  node.append(time);
  return (conclusion, milliseconds) => {
    state.replaceChildren(stateIcon(conclusion));
    time.textContent = milliseconds === undefined ? "" : elapsed(milliseconds);
  };
}

/**
 * The lines of a log, with a part to open for each group and a part that is
 * open for each step of a composite action.
 */
class Lines {
  #reader = new LineReader();
  #outline = new Outline();
  /** The log and the parts that are open in it, each inside the one before. */
  #open;
  #block = null;
  /** The first line that is an error. */
  #error = null;

  constructor(root) {
    this.#open = [{ lines: root, depth: 0 }];
  }

  /** The first line that is an error, when it is far from the first line. */
  get farError() {
    return this.#error;
  }

  /** Adds the lines that `text` completes and returns their count. */
  add(text) {
    const lines = this.#reader.push(text);
    for (const line of lines) {
      this.#place(line);
    }
    return lines.length;
  }

  /** Marks the steps that did not end; the log has no more lines. */
  close() {
    this.#open.forEach((part) => part.finish?.("cut"));
  }

  #place(line) {
    const { ends, begins } = this.#outline.place(line);
    const ended = this.#leave(ends);
    if (begins) {
      this.#begin(line);
    } else if (ended && line.kind === "end") {
      ended.finish(line.conclusion, line.milliseconds);
    } else if (line.kind !== "endgroup") {
      const node = lineNode(line);
      this.#append(node);
      if (line.kind === "error" && line.number > LINES_IN_SIGHT) {
        this.#error ??= node;
      }
    }
  }

  #begin(line) {
    const isStep = line.kind === "start";
    const parent = this.#open.at(-1);
    const depth = parent.depth + (isStep ? 1 : 0);
    const lines = el("div", { class: "group-lines" });
    lines.style.setProperty("--depth", String(depth));
    const node = lineNode(line);
    const title = el("summary", {}, icon("chevron"), node);
    parent.lines.append(el("details", { class: "group", open: isStep }, title, lines));
    this.#open.push({ lines, depth, finish: isStep ? stepState(node) : null });
    this.#block = null;
  }

  /** Leaves the last `count` parts and returns the outer one of them. */
  #leave(count) {
    if (count === 0) {
      return null;
    }
    this.#block = null;
    const [outer, ...inside] = this.#open.splice(-count);
    inside.forEach((part) => part.finish?.("cut"));
    return outer;
  }

  #append(node) {
    if (this.#block === null || this.#block.childElementCount >= BLOCK_LINES) {
      this.#block = el("div", { class: "lines" });
      this.#open.at(-1).lines.append(this.#block);
    }
    this.#block.append(node);
  }
}

/** Opens the groups around the line `node` and brings it into sight. */
function reveal(node) {
  for (let part = node.closest("details"); part; part = part.parentElement.closest("details")) {
    part.open = true;
  }
  node.tabIndex = -1;
  node.focus({ preventScroll: true });
  node.scrollIntoView({ block: "center" });
}

function isAtEnd() {
  const page = document.documentElement;
  return page.scrollHeight - page.scrollTop - page.clientHeight < 80;
}

/**
 * Shows the log at `path` in `container` until `signal` ends it. `ended`
 * tells whether the step writes no more, and `follows` whether the page
 * should stay at the end of the log.
 */
export function showLog(container, path, signal, { ended, follows }) {
  const root = el("div", { class: "log-lines" });
  const lines = new Lines(root);
  const notice = el("p", { class: "log-notice" }, t("log.waiting"));
  const jump = el("button", { type: "button", class: "button", hidden: true }, t("log.first_error"));
  jump.addEventListener("click", () => reveal(lines.farError));
  container.append(jump, root, notice);
  let next = { block: 1, offset: 0 };
  let shown = 0;
  let allowed = LINES_AT_ONCE;

  const askForMore = () => {
    const more = el("button", { type: "button", class: "button" }, t("log.more"));
    more.addEventListener("click", () => {
      allowed = shown + LINES_AT_ONCE;
      more.remove();
      read();
    });
    container.append(more);
  };

  /** Adds the next part; returns whether more is there already. */
  const readPart = async () => {
    const atEnd = follows() && isAtEnd();
    const part = await get(`${path}?block=${next.block}&offset=${next.offset}`, signal);
    shown += lines.add(part.text);
    jump.hidden = !lines.farError;
    next = part.next;
    if (atEnd) {
      window.scrollTo(0, document.documentElement.scrollHeight);
    }
    return part.more;
  };

  /** Reads what is there; returns whether to look again later. */
  const readOn = async () => {
    // Asked before the read, so that the last lines are not missed.
    const last = ended();
    let more = await readPart();
    while (more && shown < allowed) {
      more = await readPart();
    }
    notice.textContent = t(last ? "log.empty" : "log.waiting");
    notice.hidden = more || (last && shown > 0);
    if (more) {
      askForMore();
    } else if (last) {
      lines.close();
    }
    return !more && !last;
  };
  const read = () => repeat(signal, WAIT, readOn);
  read();
}
