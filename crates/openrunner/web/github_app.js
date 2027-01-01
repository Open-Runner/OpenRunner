/** What GitHub sends the browser back with, and where it goes on from there. */

import { get, post } from "./api.js";
import { isRunning } from "./operation.js";

/**
 * What GitHub sent the browser back with in the query `search` of the
 * address, or null when it is not the whole answer.
 */
export function answerOf(search) {
  const values = new URLSearchParams(search);
  const [code, state] = [values.get("code"), values.get("state")];
  return code && state ? { code, state } : null;
}

/**
 * Whether GitHub sent the browser back with the query `search` after the
 * owner chose the repositories. Anyone can write that query, so its values
 * are never used: it only leads to a new read.
 */
export function hasChosen(search) {
  return new URLSearchParams(search).has("installation_id");
}

/**
 * The address that chooses the repositories of the App that the server now
 * takes. Asks again after `wait()`, `tries` times at most, while the server
 * works on it. Resolves to null when the server did not get the App.
 */
export async function installAddress({ wait, tries, read = get }) {
  for (let left = tries; left > 0; left -= 1) {
    const { operation } = await read("/api/operation");
    if (!isRunning(operation)) {
      const { accounts } = await read("/api/status");
      const isNew = ({ owner }) => operation?.state === "done" && owner === operation.name;
      return accounts.find(isNew)?.install ?? null;
    }
    await wait();
  }
  return null;
}

/**
 * Gives the server the `answer` of GitHub. A server that carries out another
 * operation only delays it, because the code stays good for an hour: the
 * answer is given again after `wait()`, `tries` times at most, and
 * `waiting()` tells the reader each time. Resolves to the code of the
 * refusal, or to null.
 */
export async function giveAnswer(answer, { wait, waiting, tries, send = post }) {
  for (let left = tries; ; left -= 1) {
    try {
      await send("/api/github-app/created", answer);
      return null;
    } catch (error) {
      if (error.code !== "operation_runs" || left === 0) {
        return error.code;
      }
      waiting();
      await wait();
    }
  }
}
