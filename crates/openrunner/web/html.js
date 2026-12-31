/**
 * The HTML tags that a summary may use. A job writes them, so a tag only
 * names an element of a fixed list: the page makes the element itself and
 * takes no attribute but the web address of a link. A tag outside of the list
 * stays text.
 */

/** Tags that are deeper than this are left out. */
const MAX_OPEN = 32;

const TAG_PARTS = String.raw`<(?<shut>\/?)(?<tag>[a-zA-Z][a-zA-Z0-9]{0,14})(?<rest>\s[^<>]{0,2000}|\/)?>`;

const ENTITY_PARTS = String.raw`&(?<entity>amp|lt|gt|quot|apos|nbsp|#\d{1,7}|#[xX][\da-fA-F]{1,6});`;

/** The parts of a pattern that `tagMark` and `entityMark` read. */
export const HTML_MARKS = [TAG_PARTS, ENTITY_PARTS];

const TAG = new RegExp(TAG_PARTS, "g");
const ENTITY = new RegExp(ENTITY_PARTS, "g");
const HREF = /\shref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"']+))/i;
const WEB_ADDRESS = /^https?:\/\/\S{1,2000}$/;

/** Tags that start a part of their own when a line begins with them. */
const BLOCKS = [
  "blockquote", "center", "details", "div", "h1", "h2", "h3", "h4", "h5", "h6", "hr", "li",
  "ol", "p", "pre", "summary", "table", "tbody", "td", "tfoot", "th", "thead", "tr", "ul",
];
const START = new RegExp(String.raw`^ {0,3}<\/?(?:${BLOCKS.join("|")})(?:[\s/>]|$)`, "i");

/** Tags without an element: only what is in them is shown. */
const CLEAR = new Set(["center", "div", "span"]);
const EMPTY = new Set(["br", "hr"]);
const KNOWN = new Set([
  ...BLOCKS.filter((tag) => !CLEAR.has(tag)),
  ...["a", "b", "br", "code", "del", "em", "i", "kbd", "s", "strong", "sub", "sup"],
]);

const NAMED = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: "\u00a0" };

/** The character of an entity; one that names none stays as it is. */
export function entityMark({ entity }) {
  if (!entity.startsWith("#")) {
    return NAMED[entity];
  }
  const code = Number(entity.replace(/^#[xX]/, "0x").replace("#", ""));
  const isCharacter = code > 0 && code <= 0x10ffff && (code < 0xd800 || code > 0xdfff);
  return isCharacter ? String.fromCodePoint(code) : `&${entity};`;
}

function decoded(text) {
  return text.replace(ENTITY, (...found) => entityMark(found.at(-1)));
}

/** A link to `url`; a link inside of another one is only its text. */
export function link(url, children) {
  const flat = children.flatMap((child) => (child[0] === "a" ? child.slice(2) : [child]));
  return ["a", { href: url, target: "_blank", rel: "noopener noreferrer" }, ...flat];
}

function address(rest) {
  const found = HREF.exec(rest);
  const url = decoded(found?.slice(1).find((value) => value !== undefined) ?? "");
  return WEB_ADDRESS.test(url) ? url : null;
}

/** What a tag is: a mark for `nest`, an element without content, or text. */
export function tagMark({ shut, tag, rest = "" }) {
  const name = tag.toLowerCase();
  if (CLEAR.has(name)) {
    return "";
  }
  if (EMPTY.has(name)) {
    return [name, {}];
  }
  if (!KNOWN.has(name)) {
    return `<${shut}${tag}${rest}>`;
  }
  return shut ? { closes: name } : { opens: name, url: name === "a" ? address(rest) : null };
}

/** The nodes that take the place of an element with all its content. */
function finished({ name, url, children }) {
  if (name === "a") {
    return url ? [link(url, children)] : children;
  }
  const node = [name, {}, ...children];
  return [name === "table" ? ["div", { class: "table" }, node] : node];
}

/**
 * `nodes` with the marks of `tagMark` turned into elements. An element that
 * is never closed ends with the last node, and a closing tag without its
 * opening one is left out.
 */
export function nest(nodes) {
  const root = { name: "", children: [] };
  const open = [root];
  const add = (node) => {
    if (node !== "") {
      open.at(-1).children.push(node);
    }
  };
  const closeTo = (depth) => {
    while (open.length > depth) {
      finished(open.pop()).forEach(add);
    }
  };
  for (const node of nodes) {
    if (node.closes) {
      const at = open.findLastIndex(({ name }) => name === node.closes);
      closeTo(at > 0 ? at : open.length);
    } else if (!node.opens) {
      add(node);
    } else if (open.length <= MAX_OPEN) {
      open.push({ name: node.opens, url: node.url, children: [] });
    }
  }
  closeTo(1);
  return root.children;
}

/** Whether `line` starts a part in HTML. */
export function startsHtml(line) {
  return START.test(line);
}

/** Whether a `pre` is open after `line`, since its text can have empty lines. */
function keepsOpen(line, isOpen) {
  const text = line.toLowerCase();
  const [opened, closed] = [text.lastIndexOf("<pre"), text.lastIndexOf("</pre")];
  return opened === closed ? isOpen : opened > closed;
}

/** The part in HTML at `at`, up to an empty line, as texts and marks. */
export function html(lines, at) {
  if (!startsHtml(lines[at])) {
    return null;
  }
  let end = at;
  let isOpen = false;
  while (end < lines.length && (isOpen || lines[end].trim() !== "")) {
    isOpen = keepsOpen(lines[end], isOpen);
    end += 1;
  }
  const text = lines.slice(at, end).join("\n");
  const nodes = [];
  let from = 0;
  for (const found of text.matchAll(TAG)) {
    nodes.push(decoded(text.slice(from, found.index)), tagMark(found.groups));
    from = found.index + found[0].length;
  }
  nodes.push(decoded(text.slice(from)));
  return { nodes, next: end };
}
