/** The readers of the page: they take text that a job wrote. */

import { aboutAccount } from "../accounts.js";
import assert from "node:assert/strict";
import { test } from "node:test";

import { post, Problems, repeat, report } from "../api.js";
import { nextTheme } from "../dom.js";
import { reasonOf as fieldReason } from "../fields.js";
import {
  answerOf,
  giveAnswer,
  hasChosen,
  installAddress,
} from "../github_app.js";
import { runAddress, summaryReader } from "../job.js";
import { LineReader, Outline, styled } from "../log_lines.js";
import { markdown } from "../markdown.js";
import { isLight } from "../log.js";
import { newVersions, reasonOf, sorted } from "../now.js";
import { latest, told } from "../operation.js";
import { linesOf, secretOf, ssoFailureOf, ssoState, toProvider } from "../access.js";
import { canUpdate, updateEach } from "../fleet.js";
import { askedFrom, chosenOf, requestOf, stateOfGroup, textFor, together } from "../registrations.js";
import { entriesOf, matches } from "../search.js";
import { addressOf, isFleet, keepServers, Place, placeOfKey, places } from "../servers.js";
import { aboutAll, askedFor, merged, ordered, placeOf, queryOf } from "../jobs.js";
import { changeOf, grouped, groupOf, partOf, refusedValue, risksOf, SETTINGS, stateFor } from "../settings.js";
import { focusOf, windowOf } from "../steps.js";
import { aboutUpdate, accountsOf, ruleOf, ruleValue } from "../system.js";
import { tailReader } from "../tail.js";
import { TEXTS, ago, clock, elapsed, errorText } from "../texts.js";

const TIME = "2026-01-02T03:04:05.1234567Z ";

function texts(line) {
  return line.pieces.map((piece) => piece.text).join("");
}

test("a line keeps its number over the parts of the log", () => {
  const reader = new LineReader();
  const first = reader.push(`${TIME}one\n${TIME}tw`);
  assert.deepEqual(first.map(texts), ["one"]);
  const second = reader.push("o\r\nno time\n");
  assert.deepEqual(second.map(texts), ["two", "no time"]);
  assert.deepEqual(
    second.map(({ number, time }) => [number, time]),
    [
      [2, "2026-01-02T03:04:05Z"],
      [3, null],
    ],
  );
});

test("a marker at the start gives a line its kind", () => {
  const kinds = [
    ["##[group]Run ls", "group", "Run ls"],
    ["##[endgroup]", "endgroup", ""],
    ["##[error]broken", "error", "broken"],
    ["##[warning]careful", "warning", "careful"],
    ["##[command]docker ps", "command", "docker ps"],
    ["##[unknown]x", "text", "##[unknown]x"],
    ["a ##[error]x", "text", "a ##[error]x"],
  ];
  for (const [message, kind, text] of kinds) {
    const [line] = new LineReader().push(`${TIME}${message}\n`);
    assert.equal(line.kind, kind, message);
    assert.equal(texts(line), text, message);
  }
});

const START = "##[start-action display=Say 100%25%3B[x%5D;id=comp.hello]";
const END = "##[end-action id=comp.hello;outcome=failure;conclusion=success;duration_ms=7]";

test("the lines around a step of a composite action are read", () => {
  const [start, end] = new LineReader().push(`${TIME}${START}\n${TIME}${END}\n`);
  assert.deepEqual([start.kind, start.id, texts(start)], ["start", "comp.hello", "Say 100%;[x]"]);
  assert.deepEqual(
    [end.kind, end.id, end.conclusion, end.milliseconds],
    ["end", "comp.hello", "success", 7],
  );
  // A name that was escaped twice is only read once.
  const [twice] = new LineReader().push(`${TIME}##[start-action display=%253B;id=a]\n`);
  assert.equal(texts(twice), "%3B");
});

// A job can write such a line only inside a message, and then without a time.
test("a line that is not whole or has no time is a text", () => {
  for (const line of [
    START,
    END,
    `${TIME}##[\\start-action display=x;id=a]`,
    `${TIME}##[start-action display=x]`,
    `${TIME}##[start-action display=x;id=a`,
    `${TIME}##[start-action id=a]`,
    `${TIME}##[end-action id=a;outcome=success;conclusion=success]`,
    `${TIME}##[end-action id=a;outcome=success;conclusion=__proto__;duration_ms=1]`,
    `${TIME}##[end-action id=a;outcome=success;conclusion=success;duration_ms=x]`,
    `${TIME}a ##[start-action display=x;id=a]`,
  ]) {
    const [read] = new LineReader().push(`${line}\n`);
    assert.equal(read.kind, "text", line);
    assert.equal(texts(read), line.replace(TIME, ""));
  }
});

test("a part of a log holds the parts inside it", () => {
  const place = (lines) => {
    const outline = new Outline();
    return lines.map((line) => {
      const { ends, begins } = outline.place(line);
      return begins ? `${ends}+` : ends;
    });
  };
  const start = (id) => ({ kind: "start", id });
  const end = (id) => ({ kind: "end", id });
  const [group, endgroup, text] = ["group", "endgroup", "text"].map((kind) => ({ kind }));
  assert.deepEqual(
    place([start("a"), group, text, endgroup, start("a.b"), end("a.b"), end("a"), text]),
    ["0+", "0+", 0, 1, "0+", 1, 1, 0],
  );
  // A group that was left open ends with the next group or step.
  assert.deepEqual(place([group, group, start("a"), group, end("a")]), ["0+", "1+", "1+", "0+", 2]);
  // An end without a start ends nothing, and one ends what is inside it.
  assert.deepEqual(place([end("a"), endgroup, start("a"), end("b")]), [0, 0, "0+", 0]);
  assert.deepEqual(place([start("a"), start("a.b"), end("a"), end("a.b")]), ["0+", "0+", 2, 0]);
  const deep = place(Array(1000).fill(start("a")));
  assert.ok(deep.filter((step) => step === "0+").length < 100);
});

test("a short time has milliseconds", () => {
  globalThis.document = { documentElement: { lang: "en" } };
  try {
    assert.deepEqual([0, 7, 999, 1000, 61000].map(elapsed), ["0ms", "7ms", "999ms", "1s", "1m 1s"]);
  } finally {
    delete globalThis.document;
  }
});

test("style codes color the text after them until a reset", () => {
  assert.deepEqual(styled("a\x1b[1;31mb\x1b[0mc"), [
    { text: "a", style: {} },
    { text: "b", style: { bold: true, fg: 1 } },
    { text: "c", style: {} },
  ]);
  const color = (codes) => styled(`\x1b[${codes}mx`)[0].style;
  assert.deepEqual(color("94"), { fg: 12 });
  assert.deepEqual(color("38;5;9"), { fg: 9 });
  // The color cube: 16 + 36 r + 6 g + b with the levels 0, 95, 135, ...
  assert.deepEqual(color("38;5;196"), { fg: "rgb(255, 0, 0)" });
  assert.deepEqual(color("48;5;232"), { bg: "rgb(8, 8, 8)" });
  assert.deepEqual(color("38;2;1;2;3"), { fg: "rgb(1, 2, 3)" });
  assert.deepEqual(color("38;2;1;2;3;1"), { fg: "rgb(1, 2, 3)", bold: true });
});

test("a wrong color is none and another escape sequence is not shown", () => {
  for (const codes of ["38;5;256", "38;5", "38;2;1;2", "38;2;1;2;999", "38"]) {
    const [piece] = styled(`\x1b[${codes}mx`);
    assert.equal(piece.style.fg ?? null, null, codes);
    assert.equal(piece.text, "x", codes);
  }
  const hidden = "\x1b[2K\x1b[1Ga\x1b]8;;https://example.com\x07b\x1b]0;title\x1b\\c";
  assert.equal(styled(hidden).map((piece) => piece.text).join(""), "abc");
});

test("the marks of a summary become elements", () => {
  assert.deepEqual(markdown("# A `b` #\n\nx **y** *z* ~~w~~"), [
    ["h1", {}, "A ", ["code", {}, "b"]],
    ["p", {}, "x ", ["strong", {}, "y"], " ", ["em", {}, "z"], " ", ["del", {}, "w"]],
  ]);
  assert.deepEqual(markdown("| a | b |\n|---|--:|\n| 1 | x \\| y |"), [
    [
      "div",
      { class: "table" },
      [
        "table",
        {},
        ["thead", {}, ["tr", {}, ["th", {}, "a"], ["th", { class: "right" }, "b"]]],
        ["tbody", {}, ["tr", {}, ["td", {}, "1"], ["td", { class: "right" }, "x | y"]]],
      ],
    ],
  ]);
  assert.deepEqual(markdown("- a\n  - b\n- [x] c\n\n1. d"), [
    ["ul", {}, ["li", {}, "a", ["ul", {}, ["li", {}, "b"]]], ["li", {}, "☑ c"]],
    ["ol", {}, ["li", {}, "d"]],
  ]);
  assert.deepEqual(markdown("```sh\n# no *mark*\n```\n> q"), [
    ["pre", {}, ["code", {}, "# no *mark*"]],
    ["blockquote", {}, ["p", {}, "q"]],
  ]);
  assert.deepEqual(markdown("snake_case_name and 2 * 3 * 4"), [
    ["p", {}, "snake_case_name and 2 * 3 * 4"],
  ]);
});

/** Every tag and every address in a tree. */
function parts(tree, found = { tags: new Set(), addresses: [] }) {
  if (typeof tree !== "string") {
    const [tag, attributes, ...children] = tree;
    found.tags.add(tag);
    if (attributes.href) {
      found.addresses.push(attributes.href);
    }
    children.forEach((child) => parts(child, found));
  }
  return found;
}

test("a summary is read in parts and goes on where it ended", async (context) => {
  let stored = "one\n";
  const asked = [];
  // Gives three characters at a time.
  context.mock.method(globalThis, "fetch", async (path) => {
    asked.push(path);
    const offset = Number(new URL(path, "http://localhost").searchParams.get("offset"));
    const text = stored.slice(offset, offset + 3);
    const body = { text, next: offset + text.length, more: text.length === 3 };
    return { ok: true, json: async () => body };
  });
  const read = summaryReader("/summary", new AbortController().signal);
  assert.equal(await read(), "one\n");
  stored += "\ntwo\n";
  asked.length = 0;
  assert.equal(await read(), "one\n\ntwo\n");
  assert.equal(asked[0], "/summary?offset=4");
});

test("the harmless HTML tags of a summary become elements", () => {
  // What `core.summary` writes for a heading and a table.
  const written =
    "<h1>Deleted</h1>\n<table><tr><th>Name</th></tr><tr><td>a &amp; b</td></tr></table>\n";
  assert.deepEqual(
    markdown(written).filter((node) => typeof node !== "string"),
    [
      ["h1", {}, "Deleted"],
      [
        "div",
        { class: "table" },
        ["table", {}, ["tr", {}, ["th", {}, "Name"]], ["tr", {}, ["td", {}, "a & b"]]],
      ],
    ],
  );
  // Markdown between the tags, and an empty line in a code block.
  assert.deepEqual(markdown("<DETAILS open><summary>More</summary>\n\n**b**\n\n</details>\n\nend"), [
    ["details", {}, ["summary", {}, "More"], ["p", {}, ["strong", {}, "b"]]],
    ["p", {}, "end"],
  ]);
  assert.deepEqual(markdown("<pre lang='sh'><code>a\n\nb</code></pre>"), [
    ["pre", {}, ["code", {}, "a\n\nb"]],
  ]);
  assert.deepEqual(markdown('x<br/>y <a class="z" href="https://example.com/?a=1&amp;b=2">**s**</a>'), [
    [
      "p",
      {},
      "x",
      ["br", {}],
      "y ",
      [
        "a",
        { href: "https://example.com/?a=1&b=2", target: "_blank", rel: "noopener noreferrer" },
        ["strong", {}, "s"],
      ],
    ],
  ]);
  // A tag in code, an escaped one and a type are no tags.
  const plain = markdown("`<b>` \\<b> Vec<String> &lt;i&gt;")[0];
  assert.deepEqual(plain[2], ["code", {}, "<b>"]);
  assert.equal(plain.slice(3).join(""), " <b> Vec<String> <i>");
  // A long table is one long line.
  const rows = "<tr><td>a</td></tr>".repeat(2000);
  const [long] = markdown(`<table>${rows}</table>`);
  assert.equal(long[2].slice(2).length, 2000);
});

test("tags without their other half harm nothing around them", () => {
  assert.deepEqual(markdown("</details></b>x\n\n- </div>\n- <p>y\n\n<b>z"), [
    "x",
    ["ul", {}, ["li", {}], ["li", {}, "y"]],
    ["p", {}, ["b", {}, "z"]],
  ]);
  const depth = (tree) =>
    typeof tree === "string" ? 0 : 1 + Math.max(0, ...tree.slice(2).map(depth));
  for (const unit of ["<b>", "<ul><li>", "<details>\n\n", "> <b>", "**<i>"]) {
    const deepest = Math.max(...markdown(unit.repeat(50000)).map(depth));
    assert.ok(deepest < 500, `${unit} is ${deepest} deep`);
  }
});

test("a summary makes no element of its own and only web links", () => {
  const hostile = [
    "<script>alert(1)</script>",
    '<img src=x onerror="alert(1)">',
    "[a](javascript:alert(1))",
    "[a](JaVaScRiPt:alert(1))",
    "[a](data:text/html,x)",
    "[a](//example.com)",
    "[a](/api/logout)",
    "![a](https://example.com/pixel.png)",
    "![a](javascript:alert(1))",
    "`<b>`",
    '<a href="javascript:alert(1)">a</a>',
    "<a href='&#106;avascript:alert(1)'>a</a>",
    "<a href=//example.com>a</a>",
    '<p style="position:fixed" onclick="alert(1)" id="x" class="y">a</p>',
    "<iframe src=https://example.com></iframe>",
    "<form action=https://example.com><input><button>a</button></form>",
    "<svg onload=alert(1)>",
    "<style>*{display:none}</style>",
    "<constructor>a</constructor><toString>",
  ];
  const known = ["p", "code"];
  for (const text of hostile) {
    for (const node of markdown(text)) {
      const { tags, addresses } = parts(node);
      assert.deepEqual([...tags].filter((tag) => !known.includes(tag)), [], text);
      assert.deepEqual(addresses, [], text);
      assert.deepEqual(typeof node === "string" ? {} : node[1], {}, text);
    }
  }
  const [linked] = markdown("[site](https://example.com/a) https://example.com/b");
  assert.deepEqual(parts(linked).addresses, ["https://example.com/a", "https://example.com/b"]);
  assert.deepEqual(linked[2][1], {
    href: "https://example.com/a",
    target: "_blank",
    rel: "noopener noreferrer",
  });
});

test("no text keeps the readers busy", () => {
  const size = 1024 * 1024;
  const units = [
    "*", "_", "`", "[", "![", "[![", "**a", "__a ", "~~", "|", "|-", "> ", "- ", "  - a\n",
    "#", "# ", "(", "\\", "https://", "[a](https://a ", "\n", " \n", "1. ", "a\n", "|a|\n|-|\n",
    "```\n", "> - ", "- a\n\n", "*a ", "_a_b", " ", "\t", "<", "- - ", "--- ", "[ ] ",
    "<b>", "</b>", "<b ", "<a href=", "<a href='x' ", "<p>", "<pre>\n\n", "<table><tr><td>", "&", "&#",
  ];
  const isQuick = (name, read) => {
    // The time of this process only; other programs also use the processor.
    const started = process.cpuUsage();
    read();
    const took = process.cpuUsage(started).user / 1000;
    assert.ok(took < 10000, `${JSON.stringify(name)} took ${Math.round(took)} ms`);
  };
  for (const unit of units) {
    isQuick(unit, () => markdown(unit.repeat(size / unit.length)));
  }
  for (const unit of ["\x1b", "\x1b[", "\x1b]", "\x1b[1;", "\x1b[31m", "##[", "1"]) {
    isQuick(unit, () => new LineReader().push(`${unit.repeat(size / unit.length)}\n`));
  }
  for (const unit of [";", "%", "%25", "=", "]", "id=", "##[start-action "]) {
    const line = `${TIME}##[start-action display=${unit.repeat(size / unit.length)};id=a]\n`;
    isQuick(`name of ${unit}`, () => new LineReader().push(line));
  }
  // Long lines that are nearly a mark: a pattern that tries each way to
  // split the repeated part takes the square of its length.
  for (const start of ["", "# ", "|", "- ", "> ", "-", "[a](", "**"]) {
    for (const unit of [" ", "#", "-", "- ", "|", "|-", "*", "_", "`", "[", "\\", ":"]) {
      for (const end of ["x", "-x", "|x"]) {
        const line = `${start}${unit.repeat(9900 / unit.length)}${end}\n`;
        isQuick(`${start}, ${unit}, ${end}`, () => markdown(line.repeat(size / line.length)));
      }
    }
  }
});

test("a small text makes no huge table", () => {
  const columns = 400;
  const text = `${"|a".repeat(columns)}|\n${"|-".repeat(columns)}|\n${"|b|\n".repeat(2000)}`;
  const size = (tree) =>
    typeof tree === "string" ? 1 : tree.slice(2).reduce((sum, child) => sum + size(child), 1);
  const [table] = markdown(text);
  assert.equal(table[1].class, "table");
  assert.ok(size(table) < text.length, `${size(table)} nodes of ${text.length} characters`);
});

test("the time of a line is the one of the reader", () => {
  const zone = process.env.TZ;
  process.env.TZ = "Asia/Kolkata";
  try {
    // UTC and 5 hours 30 minutes.
    assert.equal(clock("2026-01-02T03:04:05Z"), "08:34:05");
    assert.equal(clock("2026-99-99T99:99:99Z"), "2026-99-99T99:99:99Z");
  } finally {
    if (zone === undefined) {
      delete process.env.TZ;
    } else {
      process.env.TZ = zone;
    }
  }
});

/** The settings as the server shows them. */
const VIEW = {
  revision: "r1",
  settings: [
    { key: "label", kind: "text", value: "openrunner", locked: false },
    { key: "cache_max_size", kind: "size", value: "10GB", locked: false },
    { key: "history_max_days", kind: "days", value: 90, locked: false },
    { key: "max_concurrent_jobs", kind: "count", value: 0, locked: false },
    { key: "fork_pull_requests", kind: "switch", value: true, locked: false },
    { key: "log_level", kind: { choice: ["info", "debug"] }, value: "info", locked: true },
    { key: "auto_update", kind: "switch", value: false, locked: false },
    { key: "cache_server", kind: "optional_switch", value: null, locked: false },
  ],
  registrations: [
    {
      name: "a",
      execution_mode: "host",
      cpus: "2",
      memory: null,
      cache_server: "false",
      fork_pull_requests: null,
      keep_workspace: "true",
      keep_workspace_fork_pull_requests: null,
      extra_env: "A=1\nB=2",
    },
    {
      name: "__proto__",
      execution_mode: null,
      cpus: null,
      memory: null,
      cache_server: null,
      fork_pull_requests: null,
      keep_workspace: null,
      keep_workspace_fork_pull_requests: null,
      extra_env: null,
    },
  ],
  registrations_locked: ["execution_mode"],
};

/** What the controls hold: the values of `VIEW` with these changes. */
function held(settings = {}, registrations = {}) {
  const own = (name, values) => [name, new Map(Object.entries({ ...values, ...registrations[name] }))];
  return {
    settings: new Map(
      Object.entries({
        label: "openrunner",
        cache_max_size: "10GB",
        history_max_days: "90",
        max_concurrent_jobs: "0",
        fork_pull_requests: true,
        log_level: "info",
        auto_update: false,
        cache_server: "",
        ...settings,
      }),
    ),
    registrations: new Map([
      own("a", {
        execution_mode: "host",
        cpus: "2",
        memory: "",
        cache_server: "false",
        fork_pull_requests: "",
        keep_workspace: "true",
        keep_workspace_fork_pull_requests: "",
        extra_env: "A=1\nB=2",
      }),
      own("__proto__", {
        execution_mode: "",
        cpus: "",
        memory: "",
        cache_server: "",
        fork_pull_requests: "",
        keep_workspace: "",
        keep_workspace_fork_pull_requests: "",
        extra_env: "",
      }),
    ]),
  };
}

// The server keeps what a change does not name, refuses one that names a
// locked value, and takes days as a number and null to remove a value.
test("only what the reader changed goes to the server", () => {
  const sent = (...changes) => JSON.stringify(changeOf(VIEW, held(...changes)));
  assert.equal(sent(), '{"revision":"r1","settings":{},"registrations":{}}');
  assert.equal(
    sent({ label: "team", history_max_days: "30", fork_pull_requests: false }),
    '{"revision":"r1","settings":{"label":"team","history_max_days":30,"fork_pull_requests":false},"registrations":{}}',
  );
  assert.equal(
    sent({ max_concurrent_jobs: "2" }),
    '{"revision":"r1","settings":{"max_concurrent_jobs":2},"registrations":{}}',
  );
  assert.equal(
    sent({ auto_update: true }),
    '{"revision":"r1","settings":{"auto_update":true},"registrations":{}}',
  );
  assert.equal(
    sent({ cache_server: "false" }),
    '{"revision":"r1","settings":{"cache_server":false},"registrations":{}}',
  );
  const cacheOn = VIEW.settings.map((one) =>
    one.key === "cache_server" ? { ...one, value: true } : one,
  );
  assert.deepEqual(changeOf({ ...VIEW, settings: cacheOn }, held()).settings, {
    cache_server: null,
  });
  assert.equal(
    sent({ history_max_days: "", log_level: "debug" }),
    '{"revision":"r1","settings":{"history_max_days":null},"registrations":{}}',
  );
  assert.equal(
    sent({}, { a: { cpus: "", memory: "4GB", execution_mode: "auto" } }),
    '{"revision":"r1","settings":{},"registrations":{"a":{"cpus":null,"memory":"4GB"}}}',
  );
  assert.equal(
    sent({}, { a: { cache_server: "", fork_pull_requests: "true" } }),
    '{"revision":"r1","settings":{},"registrations":{"a":{"cache_server":null,"fork_pull_requests":"true"}}}',
  );
  assert.equal(
    sent({}, { a: { keep_workspace: "", keep_workspace_fork_pull_requests: "true" } }),
    '{"revision":"r1","settings":{},"registrations":{"a":{"keep_workspace":null,"keep_workspace_fork_pull_requests":"true"}}}',
  );
  assert.equal(
    sent({}, { a: { extra_env: "A=1\nB=3" } }),
    '{"revision":"r1","settings":{},"registrations":{"a":{"extra_env":"A=1\\nB=3"}}}',
  );
  assert.equal(
    sent({}, { a: { extra_env: "" } }),
    '{"revision":"r1","settings":{},"registrations":{"a":{"extra_env":null}}}',
  );
  assert.equal(
    sent({}, JSON.parse('{"__proto__":{"cpus":"1"}}')),
    '{"revision":"r1","settings":{},"registrations":{"__proto__":{"cpus":"1"}}}',
  );
});

// A server that is newer than the groups must not lose a setting.
test("each setting is on the page once, also one that no group names", () => {
  const settings = [...VIEW.settings, { key: "brand_new" }, { key: "__proto__" }];
  const groups = grouped(settings);
  const shown = groups.flatMap(([, found]) => found.map(({ key }) => key));
  assert.deepEqual([...shown].sort(), settings.map(({ key }) => key).sort());
  const [last, unknown] = groups.at(-1);
  assert.equal(last, "other");
  assert.deepEqual(
    unknown.map(({ key }) => key),
    ["brand_new", "__proto__"],
  );
  for (const [group] of groups) {
    assert.ok(`settings.group.${group}` in TEXTS.en, group);
  }
});

// One broken registration of a server with 36 must not need a search.
test("the registrations with a problem and with a job come first", () => {
  const many = Array.from({ length: 30 }, (_, i) => ({ name: `idle-${i}`, link: "connected" }));
  const registrations = [
    ...many,
    { name: "busy", link: "connected", busy: true },
    { name: "back", link: "reconnecting" },
    { name: "retried", link: "disconnected", failure: "x" },
    { name: "failed", link: "failed", failure: "x" },
  ];
  const { sorted, urgent } = ordered(registrations);
  const names = sorted.map(({ name }) => name);
  assert.deepEqual(names.slice(0, 5), ["retried", "failed", "back", "busy", "idle-0"]);
  assert.equal(urgent, 4);
  assert.equal(sorted.length, registrations.length);
  assert.deepEqual(aboutAll(registrations).values, { count: 3, total: 34 });
});

test("only connected registrations are told to be connected", () => {
  assert.equal(aboutAll([{ link: "connected" }]).about, "status.connected");
  assert.equal(aboutAll([{ link: "connected" }, { link: "waiting" }]), null);
  assert.equal(aboutAll([{ link: "starting" }]), null);
  assert.equal(aboutAll([]), null);
});

// The address is shared and typed by hand, and the server refuses a state
// that it does not know.
test("the filter of the jobs is in the address and a wrong part of it is left out", () => {
  const asked = { page: 2, server: "here", state: "failure", repository: "octo-org/api", registration: "a & b" };
  assert.deepEqual(askedFor(queryOf(asked)), asked);
  const none = { page: 1, server: "", state: "", repository: "", registration: "" };
  assert.equal(queryOf(none), "");
  for (const wrong of [undefined, "page=0&state=broken", "page=x&state=", "page=-1", "page=1.5"]) {
    assert.deepEqual(askedFor(wrong), none, wrong);
  }
});

test("a job of today tells how long ago it was and an older one its date", () => {
  const now = Date.parse("2026-01-02T12:00:00Z");
  globalThis.document = { documentElement: { lang: "en" } };
  try {
    assert.equal(ago("2026-01-02T11:55:00Z", now), "5 minutes ago");
    assert.equal(ago("2026-01-02T09:00:00Z", now), "3 hours ago");
    assert.match(ago("2025-12-24T09:00:30Z", now), /^Dec 2[345], 2025, \d+:00/);
    assert.equal(ago("no time", now), "no time");
  } finally {
    delete globalThis.document;
  }
});

test("a registration leads to its address on GitHub and nowhere else", () => {
  const url = "https://github.com/octo-org/repo";
  assert.deepEqual(placeOf(url), { text: "octo-org/repo", href: url });
  assert.deepEqual(placeOf("https://github.com/octo-org/"), {
    text: "octo-org",
    href: "https://github.com/octo-org/",
  });
  assert.equal(placeOf("https://octo.ghe.com/team/repo").text, "octo.ghe.com/team/repo");
  const plain = "http://gitea.example.com:3000/team/repo";
  assert.deepEqual(placeOf(plain), { text: "gitea.example.com:3000/team/repo", href: plain });
  assert.equal(placeOf(undefined), null);
  assert.equal(placeOf(""), null);
  for (const hostile of ["javascript:alert(1)", "data:text/html,x", "//evil.example", "x"]) {
    assert.deepEqual(placeOf(hostile), { text: hostile, href: null });
  }
});

// The server names the setting of the environment for a value of a
// registration, and it does not name the registration.
test("a refused value is found where it was typed", () => {
  const change = (settings, registrations = {}) => ({ settings, registrations });
  const label = { setting: "label" };
  assert.deepEqual(refusedValue("label", change({ label: "" }, { a: { cpus: "x" } })), label);
  assert.deepEqual(
    refusedValue("registration_limits", change({}, { a: { cpus: null, memory: "x" } })),
    { registration: "a", field: "memory" },
  );
  assert.deepEqual(refusedValue("extra_env", change({}, { b: { extra_env: "x" } })), {
    registration: "b",
    field: "extra_env",
  });
  const two = change({}, { a: { cpus: "x" }, b: { cpus: "1" } });
  assert.equal(refusedValue("registration_limits", two), null);
  assert.equal(refusedValue("data_dir", change({ label: "a" })), null);
  assert.equal(refusedValue("constructor", change({})), null);
});

// The server refuses a change that names the revision of an older file.
test("what was typed before another change of the file is not saved over it", () => {
  const kept = { view: VIEW, values: held({ label: "team" }) };
  const revisionSent = (view) => changeOf(stateFor(view, kept), kept.values).revision;
  assert.equal(revisionSent({ ...VIEW, revision: "r2" }), "r1");
  const restarted = { ...VIEW, needs_restart: [] };
  assert.equal(stateFor(restarted, kept), restarted);
  assert.equal(stateFor(restarted, null), restarted);
});

test("a change that can close the page to the reader is asked for", () => {
  assert.deepEqual(risksOf({ settings: { label: "x", web_listen: "127.0.0.1:8091" } }), []);
  assert.deepEqual(risksOf({ settings: { web_listen: "" } }), ["settings.ask.web_listen"]);
  assert.deepEqual(risksOf({ settings: { web_url: "" } }), ["settings.ask.web_url"]);
});

// These are refusals: the server had no error of its own.
test("each refused change has a text of its own", () => {
  for (const code of [
    "app_connected",
    "bad_request",
    "broken_file",
    "cannot_install",
    "cannot_serve",
    "cannot_start",
    "file_changed",
    "invalid_setting",
    "locked",
    "long_label",
    "no_new_version",
    "no_restart",
    "one_token",
    "operation_runs",
    "read_only",
    "restarting",
    "too_large",
    "unknown_registration",
    "wrong_state",
  ]) {
    assert.ok(`error.${code}` in TEXTS.en, code);
  }
});

// The server refuses a request with two tokens, and an unknown name in it.
test("a new registration is sent with one token and without what is empty", () => {
  const values = [
    ["url", "https://github.com/example-owner/example-repo"],
    ["kind", "token"],
    ["token", "t"],
    ["name", ""],
    ["labels", "gpu,large"],
    ["replace", false],
    ["ephemeral", true],
  ];
  const url = values[0][1];
  assert.deepEqual(requestOf(new Map(values)), { url, token: "t", labels: "gpu,large", ephemeral: true });
  const pat = requestOf(new Map([...values, ["kind", "pat"]]));
  assert.deepEqual([pat.pat, "token" in pat, "kind" in pat], ["t", false, false]);
  assert.deepEqual(requestOf(new Map()), {});
});

// What was typed for GitHub before the server was chosen is not shown then.
test("a registration on Gitea is sent without what only GitHub has", () => {
  const values = new Map([
    ["url", "https://gitea.example.com/a/b"],
    ["kind", "pat"],
    ["token", "t"],
    ["labels", "linux:host"],
    ["runner_group", "team"],
    ["work", "w"],
    ["no_default_labels", true],
    ["disable_update", true],
    ["replace", true],
  ]);
  const sent = (server) => requestOf(new Map([["server_type", server], ...values]));
  assert.deepEqual(sent("gitea"), {
    server_type: "gitea",
    url: "https://gitea.example.com/a/b",
    labels: "linux:host",
    replace: true,
    pat: "t",
  });
  assert.equal(sent("github").runner_group, "team");
});

// Only a runner that was made on Forgejo has a UUID, and it has its name
// there already. A PAT makes a runner, which needs a name and no UUID.
test("a registration on Forgejo is sent with the parts of its token only", () => {
  const values = [
    ["url", "https://forgejo.example.com/a/b"],
    ["token", "t"],
    ["uuid", "u"],
    ["name", "n"],
    ["runner_group", "team"],
  ];
  const sent = (server_type, kind) =>
    requestOf(new Map([["server_type", server_type], ["kind", kind], ...values]));
  const url = values[0][1];
  assert.deepEqual(sent("forgejo", "token"), { server_type: "forgejo", url, uuid: "u", token: "t" });
  assert.deepEqual(sent("forgejo", "pat"), { server_type: "forgejo", url, name: "n", pat: "t" });
  for (const server of ["github", "gitea"]) {
    assert.equal("uuid" in sent(server, "token"), false, server);
    assert.equal(sent(server, "token").name, "n", server);
  }
});

// Each part of the form tells about the server that was chosen.
test("a part of the form has the text of its server or the one of all", () => {
  globalThis.document = { documentElement: { lang: "en" } };
  try {
    const { en } = TEXTS;
    const about = (server, key) => textFor(server, `add.about.${key}`);
    assert.equal(about("github", "url"), en["add.about.url"]);
    assert.equal(about("github", "token"), en["add.about.token"]);
    for (const [server, name] of [["gitea", "Gitea"], ["forgejo", "Forgejo"]]) {
      assert.equal(about(server, "url"), en["add.about.url.own"]);
      assert.equal(about(server, "token"), en[`add.about.token.${server}`]);
      assert.equal(about(server, "ephemeral"), en["add.about.ephemeral"]);
      assert.ok(about(server, "replace").includes(`${name} removes`), server);
    }
  } finally {
    delete globalThis.document;
  }
});

// A job of github.com has no address of a server in its record. Everything
// in the record can come from a job, so only the address of a page is a link.
test("a job leads to its run on the server that gave it", () => {
  const record = { repository: "octo-org/repo", run_id: "7" };
  const run = "octo-org/repo/actions/runs/7";
  assert.equal(runAddress(record), `https://github.com/${run}`);
  for (const server_url of ["https://gitea.example.com/git", "http://192.0.2.7:3000"]) {
    assert.equal(runAddress({ ...record, server_url }), `${server_url}/${run}`);
  }
  // The address of a run on Forgejo has its number in the repository.
  const onForgejo = {
    ...record,
    run_number: "2",
    server_type: "forgejo",
    server_url: "https://forgejo.example.com",
  };
  const address = "https://forgejo.example.com/octo-org/repo/actions/runs/2";
  assert.equal(runAddress(onForgejo), address);
  assert.equal(runAddress({ ...onForgejo, run_number: "2/../8" }), null);
  for (const server_url of ["javascript:alert(1)//", "data:text/html,x", "//evil.example", ""]) {
    assert.equal(runAddress({ ...record, server_url }), null, server_url);
  }
  assert.equal(runAddress({ ...record, repository: "../x" + "/y" }), null);
  assert.equal(runAddress({ ...record, run_id: "7/../8" }), null);
});

/** What the reader is told in English about an operation of the server. */
function toldInEnglish(more) {
  const operation = { id: 1, kind: "add", name: "a", state: "failed", code: null, on_github: null };
  globalThis.document = { documentElement: { lang: "en" } };
  try {
    return told({ ...operation, ...more });
  } finally {
    delete globalThis.document;
  }
}

test("the reader is told how each operation goes and why it failed", () => {
  for (const code of [
    "app_connected",
    "bad_release",
    "broken_registration",
    "code_refused",
    "files_left",
    "gitea_failed",
    "gitea_unreachable",
    "github_failed",
    "github_unreachable",
    "internal",
    "leftover",
    "name_taken",
    "no_group",
    "no_labels",
    "not_installed",
    "not_saved",
    "not_trusted",
    "old_stays",
    "release_refused",
    "release_unreachable",
    "settings_kept",
    "taken_on_github",
    "token_refused",
    "wrong_gitea_url",
    "wrong_label",
    "wrong_name",
    "wrong_url",
  ]) {
    const text = TEXTS.en[`operation.code.${code}`];
    assert.ok(text && toldInEnglish({ code }).endsWith(text), code);
  }
  for (const state of ["running", "done", "failed"]) {
    assert.ok(toldInEnglish({ kind: "connect", state }).startsWith(TEXTS.en[`operation.connect.${state}`].replace("{name}", "a")));
  }
  for (const kind of ["add", "remove", "update"]) {
    for (const state of ["running", "done", "failed"]) {
      const text = TEXTS.en[`operation.${kind}.${state}`].replace("{name}", "a");
      assert.equal(toldInEnglish({ kind, state }), text);
    }
  }
});

// Only the reader can remove what GitHub alone has, and no token helps to
// remove what GitHub does not have any more.
test("the reader is told what only they can do", () => {
  // GitHub registers an App before the server gets its key.
  const connect = (state, code) => toldInEnglish({ kind: "connect", state, code });
  for (const code of ["code_refused", "github_unreachable", "internal"]) {
    assert.ok(connect("failed", code).endsWith(TEXTS.en["app.left"]), code);
  }
  for (const state of ["running", "done"]) {
    assert.ok(!connect(state, null).includes(TEXTS.en["app.left"]), state);
  }
  assert.ok(!toldInEnglish({ kind: "add" }).includes(TEXTS.en["app.left"]));
  const left = toldInEnglish({ code: "not_saved", on_github: { name: "runner-1", id: 36 } });
  assert.match(left, /GitHub.*runner-1.*36/);
  const onGitea = toldInEnglish({ code: "not_saved", on_gitea: { name: "runner-1", id: 8 } });
  assert.match(onGitea, /server.*runner-1.*8/);
  for (const code of ["no_uuid", "no_runner_token", "other_server", "not_ephemeral"]) {
    assert.ok(toldInEnglish({ kind: "add", state: "failed", code }).length > 60, code);
  }
  const refused = (kind) => toldInEnglish({ kind, code: "token_refused" });
  assert.ok(refused("remove").endsWith(TEXTS.en["operation.only_files"]));
  assert.ok(!refused("add").includes(TEXTS.en["operation.only_files"]));
});

// The page asks again and again, and an answer may be on its way while the
// reader starts something.
test("an answer from before the start of an operation is left out", () => {
  const [first, second] = [{ id: 1, state: "done" }, { id: 2, state: "running" }];
  assert.equal(latest(second, first), second);
  assert.equal(latest(second, null), second);
  assert.equal(latest(first, second), second);
  const ended = { id: 2, state: "done" };
  assert.equal(latest(second, ended), ended);
  assert.equal(latest(null, null), null);
});

// GitHub sends the browser back with `?code=…&state=…`; anybody can open the
// page with another query.
test("only a whole answer of GitHub is taken from the address", () => {
  assert.deepEqual(answerOf("?code=abc&state=s-_1"), { code: "abc", state: "s-_1" });
  assert.deepEqual(answerOf("?state=s&x=1&code=a%20b"), { code: "a b", state: "s" });
  for (const other of ["", "?", "?code=abc", "?state=s", "?code=&state=s", "?code=abc&state=", "?page=2"]) {
    assert.equal(answerOf(other), null, other);
  }
});

// GitHub takes the code for an hour, so a server that carries out another
// operation gets the answer again. Another refusal is final.
test("the answer of GitHub waits only for a server that is busy", async () => {
  const answer = { code: "abc", state: "s" };
  const refusal = (code) => Object.assign(new Error(code), { code });
  const given = async (results, tries) => {
    const seen = { posts: [], waits: 0, told: 0 };
    const send = async (path, body) => {
      seen.posts.push([path, body]);
      const result = results[Math.min(seen.posts.length, results.length) - 1];
      if (result) {
        throw refusal(result);
      }
    };
    const wait = async () => {
      seen.waits += 1;
    };
    const waiting = () => {
      seen.told += 1;
    };
    const refused = await giveAnswer(answer, { wait, waiting, tries, send });
    return [refused, seen.posts.length, seen.waits, seen.told];
  };

  assert.deepEqual(await given(["operation_runs", "operation_runs", null], 5), [null, 3, 2, 2]);
  assert.deepEqual(await given(["wrong_state"], 5), ["wrong_state", 1, 0, 0]);
  assert.deepEqual(await given(["operation_runs", "signed_out"], 5), ["signed_out", 2, 1, 1]);
  // A server that stays busy is asked once and then `tries` times more.
  assert.deepEqual(await given(["operation_runs"], 2), ["operation_runs", 3, 2, 2]);
  const posts = [];
  const send = async (...call) => posts.push(call);
  await giveAnswer(answer, { wait: null, waiting: null, tries: 0, send });
  assert.deepEqual(posts, [["/api/github-app/created", answer]]);
});

// GitHub adds installation_id and setup_action to the setup URL.
test("only the way back from the choice of repositories leads to a new read", () => {
  assert.equal(hasChosen("?installation_id=1&setup_action=install"), true);
  assert.equal(hasChosen("?installation_id=1&setup_action=update"), true);
  for (const other of ["", "?", "?code=abc&state=s", "?page=2"]) {
    assert.equal(hasChosen(other), false, other);
  }
});

test("the reader goes on to the choice of repositories only with a connected App", async () => {
  const install = "https://github.com/apps/example-app/installations/new";
  const running = { state: "running" };
  const goes = async (operations, apps, tries = 5) => {
    let waits = 0;
    const read = async (path) =>
      path === "/api/operation"
        ? { operation: operations[Math.min(waits, operations.length - 1)] }
        : { accounts: apps };
    const wait = async () => {
      waits += 1;
    };
    return [await installAddress({ wait, tries, read }), waits];
  };
  const old = { state: "connected", owner: "example-owner", install: "https://github.com/apps/old" };
  const apps = [old, { state: "connected", owner: "example-org", install }];
  const done = { state: "done", name: "example-org" };
  // The other accounts of the server are not the new one.
  assert.deepEqual(await goes([running, running, done], apps), [install, 2]);
  assert.deepEqual(await goes([done], [old]), [null, 0]);
  assert.deepEqual(await goes([{ state: "failed", name: "example-org" }], apps), [null, 0]);
  assert.deepEqual(await goes([running], apps, 3), [null, 3]);
});

test("each account tells of its own repositories, also when they were not read", () => {
  const app = { id: "7", state: "connected", slug: "example-app", owner: "example-owner", install: "" };
  const at = "2026-01-02T03:04:05.000Z";
  const told = (read) => aboutAccount({ ...app, read });
  assert.equal(aboutAccount(app).about, "accounts.unread");
  assert.deepEqual(told({ at, repositories: 0, failure: null }), {
    about: "accounts.repositories",
    values: { count: 0 },
    dot: "connected",
    isBad: false,
  });
  const failed = told({ at, repositories: null, failure: "<b>401</b>" });
  assert.deepEqual([failed.about, failed.values.reason, failed.isBad], ["accounts.failed", "<b>401</b>", true]);
  // The App is installed nowhere, which is not the same as no repository.
  const nowhere = told({ at, repositories: null, failure: null });
  assert.deepEqual([nowhere.about, nowhere.isBad], ["accounts.nowhere", false]);
  // A status of another state must not be read as a read of the App.
  const broken = aboutAccount({ id: "first", state: "broken", reason: "why", read: { at, repositories: 1 } });
  assert.deepEqual([broken.about, broken.values.reason, broken.isBad], ["accounts.broken", "why", true]);
});

test("a new version is offered only where the service can install it", () => {
  const found = { new_version: "2.0.0", can_update: true };
  assert.equal(aboutUpdate({ new_version: null, can_update: true }, null), "update.none");
  assert.equal(aboutUpdate(found, null), "update.about");
  assert.equal(aboutUpdate({ ...found, can_update: false }, null), "update.impossible");
  assert.equal(aboutUpdate(found, { state: "failed" }), "update.about");
  assert.equal(aboutUpdate(found, { state: "running" }), null);
  assert.equal(aboutUpdate({ ...found, new_version: null }, { state: "done" }), null);
});

// State is never shown by color alone, and a group shows only its worst one.
test("a repository on several servers tells its worst state in words", () => {
  const one = (link, busy = false, failure = null) => ({ name: link, url: null, link, busy, failure });
  const fine = one("connected");
  globalThis.document = { documentElement: { lang: "en" } };
  try {
    const states = [
      [[fine, one("connected", true), one("failed", false, "no key")], "failed", "link.failed"],
      [[fine, one("disconnected")], "disconnected", "link.disconnected"],
      [[fine, one("connected", true)], "busy", "status.job"],
      [[fine, fine], "connected", "status.idle"],
    ];
    for (const [group, dot, text] of states) {
      assert.deepEqual(stateOfGroup(group), { dot, text: TEXTS.en[text] });
    }
  } finally {
    delete globalThis.document;
  }
});

test("a new version is told once for all servers that do not have it yet", () => {
  const part = (name, version, restarting = false) => [{ name }, { status: { new_version: version, restarting } }];
  const parts = [part("a", "3.0.0"), part("b", null), part("c", "3.0.0"), part("d", "3.1.0"), part("e", "3.0.0", true)];
  const told = newVersions(parts).map(([version, found]) => [version, found.map(({ name }) => name)]);
  assert.deepEqual(told, [["3.0.0", ["a", "c"]], ["3.1.0", ["d"]]]);
  assert.deepEqual(newVersions([part("b", null)]), []);
});

// WCAG 2.2: black and white have the same contrast at a luminance of 0.179.
test("the text on a background of a log is the one that can be read", () => {
  for (const color of ["rgb(255, 255, 255)", "rgb(255, 255, 0)", "rgb(0, 255, 0)", "rgb(118, 118, 118)"]) {
    assert.equal(isLight(color), true, color);
  }
  for (const color of ["rgb(0, 0, 0)", "rgb(0, 0, 255)", "rgb(128, 0, 0)", "rgb(117, 117, 117)"]) {
    assert.equal(isLight(color), false, color);
  }
});

test("the page has a text of its own for each check of a control", () => {
  const checks = { valueMissing: "empty", typeMismatch: "address", tooShort: "short", badInput: "wrong" };
  for (const [check, name] of Object.entries(checks)) {
    const [key, values] = fieldReason({ [check]: true, valid: false }, 12);
    assert.equal(key, `field.${name}`);
    assert.ok(TEXTS.en[key] && TEXTS.tr[key], key);
    assert.deepEqual(values, { count: 12 });
  }
  // An empty control is told to be filled in, also when it has another fault.
  assert.equal(fieldReason({ tooShort: true, valueMissing: true }, 12)[0], "field.empty");
});

test("each text is there in both languages with the same values", () => {
  const values = (text) => (text.match(/\{\w+\}/g) ?? []).sort();
  assert.deepEqual(Object.keys(TEXTS.tr).sort(), Object.keys(TEXTS.en).sort());
  for (const [key, text] of Object.entries(TEXTS.en)) {
    assert.deepEqual(values(TEXTS.tr[key]), values(text), key);
  }
});

/** A job as the list has it, with the parts that a test names. */
function listed(id, conclusion, record = {}) {
  const same = { repository: "octo-org/a", workflow: "CI", name: "test", ref: "refs/heads/example" };
  return { id, running: false, record: { ...same, conclusion, ...record } };
}

// The first page asks for a look only at what is still broken.
test("a job that went wrong needs a look until it goes well", () => {
  const ids = (jobs) => jobs.map(({ id }) => id);
  const broken = sorted([listed(4, "failure"), listed(3, "success"), listed(2, "failure")]);
  assert.deepEqual([ids(broken.bad), ids(broken.rest)], [[4], [3, 2]]);
  assert.deepEqual(ids(sorted([listed(2, "success"), listed(1, "failure")]).bad), []);
  // Another repository, workflow, job or branch says nothing about this one.
  for (const other of [{ repository: "octo-org/b" }, { workflow: "x" }, { name: "x" }, { ref: "x" }]) {
    assert.deepEqual(ids(sorted([listed(2, "success", other), listed(1, "failure")]).bad), [1]);
  }
  for (const [conclusion, needs] of [["abandoned", 1], [null, 1], ["cancelled", 0], ["skipped", 0]]) {
    assert.equal(sorted([listed(1, conclusion)]).bad.length, needs, conclusion);
  }
  const unreadable = { id: 9, running: false, record: null };
  assert.deepEqual(ids(sorted([unreadable, { ...listed(1, null), running: true }]).rest), [9]);
});

test("the reason of a failure is its first error or the step where it ended", () => {
  const steps = [
    { name: "one", conclusion: "success" },
    { name: "two", conclusion: "failure" },
    { name: "three", conclusion: "skipped" },
  ];
  const reason = (record) => reasonOf({ running: false, record: { errors: [], steps, ...record } });
  assert.deepEqual(reason({ errors: ["  first\nsecond", "other"] }), { error: "first" });
  assert.deepEqual(reason({}), { step: "two" });
  assert.deepEqual(reason({ steps: [] }), {});
});

test("a long line of steps has names around the step that counts", () => {
  assert.equal(focusOf(["success", "running", "pending"]), 1);
  assert.equal(focusOf(["success", "failure", "skipped", "success"]), 1);
  assert.equal(focusOf(["success", "success"]), 1);
  assert.deepEqual(windowOf(7, 3, 7), [0, 7]);
  assert.deepEqual(windowOf(30, 0, 7), [0, 7]);
  assert.deepEqual(windowOf(30, 29, 7), [23, 30]);
  assert.deepEqual(windowOf(30, 15, 7), [12, 19]);
});

// A log can have many blocks of 2 MiB, and the page needs only its end.
test("the end of a log is read without the blocks before it", async () => {
  const line = (text) => `${TIME}${text}\n`;
  const blocks = ["", line("old").repeat(9), line("older"), line("a") + line("##[group]b") + line("##[endgroup]")];
  const asked = [];
  const read = async (path) => {
    const values = new URL(path, "http://localhost").searchParams;
    const [block, offset] = [Number(values.get("block")), Number(values.get("offset"))];
    const text = blocks[block].slice(offset);
    const isLast = block === blocks.length - 1;
    asked.push([block, text.length]);
    const next = isLast ? { block, offset: offset + text.length } : { block: block + 1, offset: 0 };
    return { text, next, more: !isLast };
  };
  const tail = tailReader("/log", 2, new AbortController().signal, read);
  assert.deepEqual((await tail()).map(texts), ["a", "b"]);
  // Nothing of the blocks before the last one was sent.
  assert.deepEqual(asked.filter(([block]) => block < 3).map(([, length]) => length), [0, 0]);
  blocks[3] += line("c");
  blocks.push(line("d"));
  assert.deepEqual((await tail()).map(texts), ["c", "d"]);
});

const REGISTRATIONS = [
  { name: "srv-api", url: "https://github.com/octo-org/api", link: "connected", busy: true },
  { name: "srv-ızgara", url: "https://github.com/octo-org/grid", link: "connected", busy: false },
  { name: "srv-web", url: "https://github.com/octo-org/web", link: "failed", busy: false },
];

test("the search finds registrations, repositories and settings", () => {
  globalThis.document = { documentElement: { lang: "tr" } };
  try {
    const choices = { repositories: ["octo-org/api"] };
    const entries = entriesOf({ registrations: REGISTRATIONS }, choices);
    const found = (query) => matches(entries, query).map(({ kind, href }) => [kind, href]);
    assert.deepEqual(found("api").slice(0, 2), [
      ["registration", "#/registrations/srv-api"],
      ["jobs", "#/jobs?repository=octo-org%2Fapi"],
    ]);
    // Any order of the words, and either form of the Turkish letters.
    assert.deepEqual(found("izgara octo"), [["registration", "#/registrations/srv-%C4%B1zgara"]]);
    const cache = ["setting", "#/settings?group=storage&key=cache_server"];
    assert.deepEqual(found("cache sunucusu")[0], cache);
    assert.deepEqual(found("cache_server")[0], cache);
    assert.deepEqual(found("  "), []);
    assert.deepEqual(found("nothing-like-this"), []);
  } finally {
    delete globalThis.document;
  }
});

/** The members of the center in the tests. */
const FAR = new Place("m 1");
const MEMBERS = {
  name: "center",
  servers: [
    { id: "m 1", name: "build-1", connected: true, rule: { kind: "all" } },
    { id: "m2", name: "build-2", connected: false, rule: { kind: "private" } },
  ],
};

test("an address names one server and the others stay as they were", () => {
  for (const hash of ["#/jobs/7", "#/registrations/a%2Fb?x=1", "", "#/servers", "#/at/m2/unknown/7"]) {
    assert.ok(addressOf(hash).place.isHere, hash);
  }
  assert.equal(addressOf("#/registrations/a%2Fb?x=1").name, "a/b");
  const { place, section, name, query } = addressOf(`${FAR.href("/jobs/7")}?a=b`);
  assert.deepEqual([place.id, section, name, query], ["m 1", "jobs", "7", "a=b"]);
  // A wrong address must not break the page.
  assert.equal(addressOf("#/at/%/jobs/%").place.isHere, true);
  assert.equal(FAR.api("/jobs/7"), "/api/servers/m%201/jobs/7");
  assert.equal(new Place().api("/jobs/7"), "/api/jobs/7");
});

test("the servers of a center are told apart by their names", () => {
  assert.equal(isFleet(), false);
  try {
    assert.equal(keepServers(MEMBERS), true);
    // Only other members or names draw the page again.
    const later = structuredClone(MEMBERS);
    later.servers[1].connected = true;
    assert.equal(keepServers(later), false);
    assert.deepEqual(places().map(({ name }) => name), ["center", "build-1", "build-2"]);
    assert.equal(placeOfKey("here").isHere, true);
    assert.equal(placeOfKey("m2").isConnected, true);
    assert.equal(placeOfKey("gone"), null);
  } finally {
    keepServers({ name: "", servers: [] });
  }
});

test("the jobs of all servers are in one list, the running ones first", () => {
  const at = (id, finished_at, running = false) => ({ id, running, record: { finished_at } });
  const parts = [
    ["one", { jobs: [at("r1", null, true), at("a", "2026-01-02T03:00:00.000Z")] }],
    ["two", { jobs: [at("r2", null, true), at("b", "2026-01-02T04:00:00.000Z")] }],
  ];
  const all = merged(parts);
  assert.deepEqual(all.slice(2).map(({ id, place }) => [id, place]), [["b", "two"], ["a", "one"]]);
  assert.ok(all.slice(0, 2).every(({ running }) => running));
});

test("a repository on two servers is one row and one result", () => {
  const [api, ...rest] = REGISTRATIONS;
  const far = { ...api, name: "build-1-api", url: `${api.url.toUpperCase()}/`, place: FAR };
  const groups = together([api, ...rest, far]);
  assert.deepEqual(groups.map((group) => group.map(({ name }) => name)), [
    ["srv-api", "build-1-api"],
    ["srv-ızgara"],
    ["srv-web"],
  ]);
  assert.equal(together([{ name: "x", url: null }, { name: "y", url: null }]).length, 2);
  globalThis.document = { documentElement: { lang: "en" } };
  try {
    const entries = entriesOf({ registrations: [api, far] }, { repositories: [] });
    const [found] = matches(entries, "build-1-api");
    assert.equal(found.href, "#/registrations?q=octo-org%2Fapi");
    const [alone] = matches(entriesOf({ registrations: [far] }, { repositories: [] }), "build-1");
    assert.equal(alone.href, "#/at/m%201/registrations/build-1-api");
  } finally {
    delete globalThis.document;
  }
});

test("a rule is chosen from what the servers have and nothing is typed", () => {
  for (const rule of [{ kind: "all" }, { kind: "private" }, { kind: "account", account: "octo-org" }]) {
    assert.deepEqual(ruleOf(ruleValue(rule)), rule);
  }
  const rule = { kind: "account", account: "an-owner" };
  assert.deepEqual(accountsOf(REGISTRATIONS, rule), ["an-owner", "octo-org"]);
  assert.deepEqual(accountsOf([{ url: null }, { url: "https://github.com/octo-org" }], { kind: "all" }), []);
});

test("only a server that can install a newer version is updated with the others", () => {
  const status = { new_version: "2.0.0", can_update: true, restarting: false };
  assert.equal(canUpdate({ status, operation: null }), true);
  for (const more of [{ new_version: null }, { can_update: false }, { restarting: true }]) {
    assert.equal(canUpdate({ status: { ...status, ...more }, operation: null }), false);
  }
  assert.equal(canUpdate({ status, operation: { state: "running" } }), false);
});

test("a server that refuses its update does not hold the others back", async () => {
  const started = [];
  const start = async ({ name }) => {
    if (name === "linux-1") {
      throw Object.assign(new Error("refused"), { code: "cannot_install" });
    }
    started.push(name);
  };
  const refused = await updateEach([{ name: "linux-1" }, { name: "mac-1" }, { name: "win-1" }], start);
  assert.deepEqual(started, ["mac-1", "win-1"]);
  assert.deepEqual(refused, [{ name: "linux-1", code: "cannot_install" }]);
});

test("the list of registrations is limited by a group and a text", () => {
  const names = (query) => chosenOf(REGISTRATIONS, askedFrom(query)).map(({ name }) => name);
  assert.deepEqual(names(""), ["srv-web", "srv-api", "srv-ızgara"]);
  assert.deepEqual(names("show=problems"), ["srv-web"]);
  assert.deepEqual(names("show=busy&q=OCTO-ORG/A"), ["srv-api"]);
  // Anybody can write the address.
  assert.deepEqual(askedFrom("show=constructor&q="), { group: "all", text: "" });
});

test("a form changes the server or one registration only", () => {
  const mode = { key: "execution_mode", kind: { choice: ["auto", "host"] }, value: "auto" };
  const registrations = [{ name: "a" }, { name: "b" }];
  const view = { revision: "r", settings: [mode], registrations_locked: ["cpus"], registrations };
  const server = partOf(view);
  assert.deepEqual([server.settings, server.registrations], [[mode], []]);
  const one = partOf(view, "b");
  assert.deepEqual([one.settings, one.registrations, one.modes], [[], [{ name: "b" }], ["auto", "host"]]);
  // What was typed before is a part already.
  assert.deepEqual(partOf(one, "b"), one);
  // Only a server itself may change what its jobs start.
  assert.deepEqual(one.registrations_locked, ["cpus"]);
  assert.deepEqual(partOf(view, "b", FAR).registrations_locked, ["cpus", "extra_env"]);
  // The page of another server stays open whatever its own page does.
  const closing = { settings: { web_url: "", web_listen: "" } };
  assert.deepEqual([risksOf(closing).length, risksOf(closing, FAR)], [2, []]);
});

test("each setting has a name in both languages and a group", () => {
  for (const key of [...SETTINGS, "cpus", "memory", "extra_env"]) {
    for (const language of ["en", "tr"]) {
      assert.ok(TEXTS[language][`settings.name.${key}`], `${language} ${key}`);
    }
  }
  assert.equal(groupOf("cache_server"), "storage");
  assert.equal(groupOf("unknown"), "other");
});

test("the button of the theme always changes what is shown", () => {
  const cases = [
    ["system", false, "dark"],
    ["dark", false, "system"],
    ["light", false, "dark"],
    ["system", true, "light"],
    ["light", true, "system"],
    ["dark", true, "light"],
  ];
  for (const [chosen, isDark, next] of cases) {
    assert.equal(nextTheme(chosen, isDark), next, `${chosen} ${isDark}`);
  }
});

test("only a known reason of a failed SSO login is told", () => {
  // The names that the server puts into the address.
  for (const reason of ["not_allowed", "no_email", "cancelled", "expired", "failed"]) {
    assert.equal(ssoFailureOf(`?sso=${reason}`), `sso.${reason}`);
  }
  for (const query of ["", "?sso=", "?sso=other", "?sso=constructor", "?code=a"]) {
    assert.equal(ssoFailureOf(query), null, query);
  }
});

test("the list of who may sign in has one entry for each line", () => {
  assert.deepEqual(linesOf(" example.com \n\na@example.org, b@example.org;"), [
    "example.com",
    "a@example.org",
    "b@example.org",
  ]);
  assert.deepEqual(linesOf(" \n"), []);
});

test("an empty client secret keeps the saved one and a typed one replaces it", () => {
  assert.equal(secretOf("", true), null);
  assert.equal(secretOf("", false), "");
  assert.equal(secretOf("new", true), "new");
});

test("the SSO row names what the admin has to do first", () => {
  const access = { sso: null, sso_is_broken: false, redirect: "https://runner.example.com/sso/callback" };
  assert.deepEqual(ssoState(access), ["access.sso.off"]);
  assert.deepEqual(ssoState({ ...access, redirect: null }), ["access.sso.no_url"]);
  assert.deepEqual(ssoState({ ...access, sso_is_broken: true }), ["access.sso.broken"]);
  const sso = { issuer: "https://sso.example.com" };
  assert.deepEqual(ssoState({ ...access, sso }), ["access.sso.on", sso]);
});

/** What the page shows while `work` runs on it; each answer of the server is `ok`. */
async function onPage(ok, work) {
  const problems = new Problems();
  const fetch = globalThis.fetch;
  globalThis.window = new EventTarget();
  globalThis.document = { hidden: false };
  globalThis.fetch = async () => ({ ok, json: async () => ({ error: "internal" }) });
  globalThis.window.addEventListener("problem", ({ detail }) => problems.hear(detail));
  try {
    await work(problems);
  } finally {
    globalThis.fetch = fetch;
    delete globalThis.window;
    delete globalThis.document;
  }
}

test("the error of an action stays over the polls, until the next action", () =>
  onPage(true, async (problems) => {
    const poll = (work) => repeat(new AbortController().signal, 0, work);
    report({ code: "internal" });
    await poll(async () => false);
    assert.equal(problems.code, "internal");
    await post("/api/accounts/remove", {});
    assert.equal(problems.code, null);
  }));

test("the error of a poll goes when a poll works again", () =>
  onPage(true, async (problems) => {
    const seen = [];
    let runs = 0;
    await repeat(new AbortController().signal, 0, async () => {
      seen.push(problems.code);
      runs += 1;
      if (runs === 1) {
        throw Object.assign(new Error(), { code: "offline" });
      }
      return false;
    });
    assert.deepEqual([...seen, problems.code], [null, "offline", null]);
  }));

test("a page at a refused address does not send the reader to the log", () => {
  globalThis.document = { documentElement: { lang: "en" } };
  try {
    assert.ok(!errorText("wrong_origin").includes("log"));
    assert.ok(errorText("wrong_origin").includes("https://"));
  } finally {
    delete globalThis.document;
  }
});

/** What a login through the provider does with the page and a new tab. */
async function login({ keepsPage, allowsTab = true, ok = true }) {
  const tab = { opener: "this page", location: null, isClosed: false, close: () => (tab.isClosed = true) };
  const fetch = globalThis.fetch;
  const address = "https://sso.example.com/authorize";
  let left = null;
  globalThis.fetch = async () => ({ ok, json: async () => (ok ? { address } : { error: "sso_off" }) });
  try {
    const stays = await toProvider(keepsPage, {
      open: () => (allowsTab ? tab : null),
      leave: (to) => (left = to),
    });
    return { stays, left, tab };
  } catch (error) {
    return { error: error.code, left, tab };
  } finally {
    globalThis.fetch = fetch;
  }
}

test("a login through the provider keeps a page with work in it", async () => {
  const address = "https://sso.example.com/authorize";
  const kept = await login({ keepsPage: true });
  assert.deepEqual([kept.stays, kept.left, kept.tab.location], [true, null, address]);
  // The provider could send this page to another one.
  assert.equal(kept.tab.opener, null);
  const first = await login({ keepsPage: false });
  assert.deepEqual([first.stays, first.left, first.tab.location], [false, address, null]);
  const blocked = await login({ keepsPage: true, allowsTab: false });
  assert.deepEqual([blocked.stays, blocked.left], [false, address]);
  const refused = await login({ keepsPage: true, ok: false });
  assert.deepEqual([refused.error, refused.left, refused.tab.isClosed], ["sso_off", null, true]);
});
