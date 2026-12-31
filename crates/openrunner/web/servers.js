/** The servers that this page shows: the one that answers and its members. */

import { get, repeat } from "./api.js";
import { el } from "./dom.js";
import { t } from "./texts.js";

/** The least time between two looks at another server. */
const FAR_WAIT = 5000;

/** What stands for the server of this page in an address. */
const HERE_ID = "here";

/** What the server told of itself and its members last. */
let told = { name: "", servers: [] };

/** One server: where its data comes from and where its pages are. */
export class Place {
  #id;

  constructor(id = "") {
    this.#id = id;
  }

  /** The id of a member, or nothing for the server of this page. */
  get id() {
    return this.#id;
  }

  /** What stands for it in the filter of a page. */
  get key() {
    return this.#id || HERE_ID;
  }

  get isHere() {
    return this.#id === "";
  }

  /** What is known of a member; null for one that is not there any more. */
  get member() {
    return told.servers.find(({ id }) => id === this.#id) ?? null;
  }

  get name() {
    return this.isHere ? told.name : (this.member?.name ?? "");
  }

  get isConnected() {
    return this.isHere || Boolean(this.member?.connected);
  }

  /** Where the page asks for `path` of this server. */
  api(path) {
    return this.isHere ? `/api${path}` : `/api/servers/${encodeURIComponent(this.#id)}${path}`;
  }

  /** The address of the view `path` for this server. */
  href(path) {
    return this.isHere ? `#${path}` : `#/at/${encodeURIComponent(this.#id)}${path}`;
  }
}

export const HERE = new Place();

/** The name in a part of an address; none when it cannot be read. */
function decoded(part = "") {
  try {
    return decodeURIComponent(part);
  } catch {
    return "";
  }
}

/** The views that are about one server. */
const OF_ONE = ["jobs", "registrations", "add", "settings", "system"];

/** What the address `hash` names: the view, the thing in it and its server. */
export function addressOf(hash) {
  const [path, query] = hash.replace(/^#?\/?/, "").split("?");
  const parts = path.split("/");
  const isFar = parts[0] === "at" && OF_ONE.includes(parts[2]);
  const [section, part] = isFar ? parts.slice(2) : parts;
  const place = isFar ? new Place(decoded(parts[1])) : HERE;
  return { path, query, section, name: decoded(part), place };
}

/** Keeps the answer of the server; returns whether the members are others. */
export function keepServers(answer) {
  const names = ({ servers }) => JSON.stringify(servers.map(({ id, name }) => [id, name]));
  const isOther = names(told) !== names(answer);
  told = answer;
  return isOther;
}

/** Every server, the one of this page first. */
export function places() {
  return [HERE, ...told.servers.map(({ id }) => new Place(id))];
}

/** Whether there is more than one server to tell apart. */
export function isFleet() {
  return told.servers.length > 0;
}

/** The server that `key` stands for; null when there is none. */
export function placeOfKey(key) {
  return places().find((place) => place.key === key) ?? null;
}

/** The name of `place` for a row, when there is more than one server. */
export function serverName(place) {
  return isFleet() && el("span", { class: "server-name" }, place.name);
}

/** The line about the servers that give no answer; nothing without one. */
export function missingLine(missing) {
  const names = missing.map(({ name }) => name).join(", ");
  return missing.length > 0 && el("p", { class: "notice" }, t("servers.missing", { names }));
}

/**
 * Asks each server for its part with `load` and calls `changed` with the
 * parts that are there, as pairs of a server and what it gave, and with the
 * servers that give none. Each server has a loop of its own, so a slow one
 * holds no other one back.
 */
export function gather(signal, wait, load, changed) {
  const parts = new Map();
  const lost = new Set();
  const loops = new Set();
  const draw = () => {
    // The page begins with its own server.
    if (parts.has(HERE.key)) {
      const all = places();
      changed(
        all.filter(({ key }) => parts.has(key)).map((place) => [place, parts.get(place.key)]),
        all.filter((place) => !place.isConnected || lost.has(place.key)),
      );
    }
  };
  const read = async (place) => {
    parts.set(place.key, await load(place));
    lost.delete(place.key);
    draw();
  };
  const follow = (place) => {
    loops.add(place.key);
    const lose = (error) => {
      if (error) {
        lost.add(place.key);
        parts.delete(place.key);
        draw();
      }
    };
    const work = async () => {
      if (place.isConnected) {
        await read(place);
      } else if (parts.delete(place.key)) {
        draw();
      }
      return place.member !== null;
    };
    repeat(signal, Math.max(wait, FAR_WAIT), work, lose);
  };
  repeat(signal, wait, async () => {
    await read(HERE);
    // The members can change while the view is there.
    places().filter(({ key, isHere }) => !isHere && !loops.has(key)).forEach(follow);
  });
}

/** Follows the members and calls `changed` when there are other ones. */
export function followServers(signal, changed) {
  repeat(signal, FAR_WAIT, async () => {
    if (keepServers(await get("/api/servers", signal))) {
      changed();
    }
  });
}
