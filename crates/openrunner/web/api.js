/** The calls to the server and the loops that repeat them. */

/** A call that failed; `code` names the reason and `key` the setting, if any. */
export class ApiError extends Error {
  constructor(code, key) {
    super(code);
    this.code = code;
    this.key = key;
  }
}

async function call(path, options) {
  let response;
  let body;
  try {
    response = await fetch(path, { credentials: "same-origin", ...options });
    body = await response.json();
  } catch (error) {
    if (error.name === "AbortError") {
      throw error;
    }
    throw new ApiError("offline");
  }
  if (!response.ok) {
    throw new ApiError(body.error ?? "internal", body.key);
  }
  return body;
}

export function get(path, signal) {
  return call(path, { signal });
}

/** Asks for a change. The failure of the action before it is old news then. */
function send(method, path, body) {
  report(null);
  return call(path, {
    method,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
}

export function post(path, body) {
  return send("POST", path, body);
}

export function put(path, body) {
  return send("PUT", path, body);
}

function tell(error, isPoll) {
  const code = error === null ? null : (error.code ?? "internal");
  globalThis.window?.dispatchEvent(new CustomEvent("problem", { detail: { code, isPoll } }));
}

/** Tells the page that something the reader did failed. */
export function report(error) {
  tell(error, false);
}

/** Tells the page that a read which is repeated failed, or with null that it works. */
export function reportPoll(error) {
  tell(error, true);
}

/** The failures of the page. A read that works says nothing about a failed action. */
export class Problems {
  #poll = null;
  #action = null;

  hear({ code, isPoll }) {
    if (isPoll) {
      this.#poll = code;
    } else {
      this.#action = code;
    }
  }

  /** Forgets all of them, for another view. */
  clear() {
    this.#poll = null;
    this.#action = null;
  }

  /** The one to show, or null. */
  get code() {
    return this.#poll ?? this.#action;
  }
}

function sleep(wait, signal) {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, wait);
    signal.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
  });
}

/** Resolves when the reader looks at the page. */
function seen(signal) {
  if (!document.hidden) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    document.addEventListener("visibilitychange", resolve, { once: true, signal });
    signal.addEventListener("abort", resolve, { once: true });
  });
}

/**
 * Runs `work` until it returns false or `signal` ends it, with `wait`
 * milliseconds between two runs and none while the page is hidden. A failure
 * goes to `tell`, as null does after a run that worked, and the work is tried
 * again.
 */
export async function repeat(signal, wait, work, tell = reportPoll) {
  while (!signal.aborted) {
    try {
      const again = await work();
      tell(null);
      if (again === false) {
        return;
      }
    } catch (error) {
      if (signal.aborted) {
        return;
      }
      tell(error);
    }
    await sleep(wait, signal);
    await seen(signal);
  }
}
