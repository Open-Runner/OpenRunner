/** The last lines of the log of a running step. */

import { get } from "./api.js";
import { el } from "./dom.js";
import { pieceNode } from "./log.js";
import { LineReader } from "./log_lines.js";
import { t } from "./texts.js";

/** The lines that are shown. */
const LINES = 6;

/** An offset behind the end of each block of a log. */
const BEHIND = 2 ** 40;

/** Lines that only mark the parts of a log. */
const MARKS = ["endgroup", "end"];

/**
 * Returns a reader of the last `count` lines of the log at `path`. The first
 * call skips the blocks before the last one, so a long log is not read from
 * its start. Each call returns the lines that are the last ones now.
 */
export function tailReader(path, count, signal, read = get) {
  const reader = new LineReader();
  let last = [];
  let next = null;

  const part = (cursor) => read(`${path}?block=${cursor.block}&offset=${cursor.offset}`, signal);

  /** The start of the block that is still written. */
  const lastBlock = async () => {
    let block = 1;
    while ((await part({ block, offset: BEHIND })).more) {
      block += 1;
    }
    return { block, offset: 0 };
  };

  return async () => {
    next ??= await lastBlock();
    let more = true;
    while (more) {
      const { text, next: following, more: again } = await part(next);
      const lines = reader.push(text).filter(({ kind }) => !MARKS.includes(kind));
      last = [...last, ...lines].slice(-count);
      next = following;
      more = again;
    }
    return last;
  };
}

/** The end of the log of the step that runs, which follows the step. */
export class Tail {
  #signal;
  #step = null;
  #read = null;
  #shown = null;
  element = el("div", { class: "tail" }, el("p", { class: "muted" }, t("log.waiting")));

  constructor(signal) {
    this.#signal = signal;
  }

  /** Shows what the step `step` wrote last; null clears it. `logs` is where the
   * logs of its job are. */
  async update(logs, step) {
    if (step !== this.#step) {
      this.#step = step;
      this.#shown = null;
      const path = `${logs}/${encodeURIComponent(step)}`;
      this.#read = step && tailReader(path, LINES, this.#signal);
    }
    if (this.#read) {
      this.#show(await this.#read());
    }
  }

  #show(lines) {
    const last = lines.at(-1)?.number ?? 0;
    if (last === this.#shown) {
      return;
    }
    this.#shown = last;
    const nodes = lines.map(({ kind, pieces }) =>
      el("p", { class: `tail-line line-${kind}` }, el("span", { class: "text" }, ...pieces.map(pieceNode))),
    );
    const waiting = el("p", { class: "muted" }, t("log.waiting"));
    this.element.replaceChildren(...(nodes.length > 0 ? nodes : [waiting]));
  }
}
