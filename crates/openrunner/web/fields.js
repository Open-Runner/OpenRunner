/** Tells below a control why its value cannot be used. */

import { el } from "./dom.js";
import { t } from "./texts.js";

/** The text for each check that a control of this page can fail. */
const CHECKS = {
  valueMissing: "field.empty",
  typeMismatch: "field.address",
  tooShort: "field.short",
};

/** The text, and its values, for a control with the state `validity`. */
export function reasonOf(validity, count) {
  const check = Object.keys(CHECKS).find((name) => validity[name]);
  return [CHECKS[check] ?? "field.wrong", { count }];
}

/**
 * Shows `text` below `element` and gives it the look of a wrong value.
 * Returns what takes both back.
 */
export function markWrong(element, text) {
  const id = `${element.id || element.name}-failure`;
  const line = el("p", { class: "field-failure", role: "alert", id }, text);
  // Inside the label the text would become a part of the name.
  (element.closest("label") ?? element).after(line);
  element.setAttribute("aria-invalid", "true");
  element.setAttribute("aria-describedby", id);
  return () => {
    line.remove();
    element.removeAttribute("aria-invalid");
    element.removeAttribute("aria-describedby");
  };
}

const isWrong = (element) => element.willValidate && !element.validity.valid;

/**
 * Shows in the page what the browser finds wrong in a form, in place of the
 * window of the browser. Each text goes when its control changes or when
 * another choice in the form makes the value right.
 */
export function watchFields() {
  const marked = new Map();
  const unmark = (element) => {
    marked.get(element)?.();
    marked.delete(element);
  };
  const tell = (event) => {
    const element = event.target;
    event.preventDefault();
    unmark(element);
    marked.set(element, markWrong(element, t(...reasonOf(element.validity, element.minLength))));
    if ([...element.form.elements].find(isWrong) === element) {
      element.focus();
    }
  };
  const clean = ({ target }) => {
    for (const element of marked.keys()) {
      if (element === target || !element.isConnected || !isWrong(element)) {
        unmark(element);
      }
    }
  };
  // This event does not rise to the document, so it is caught on its way down.
  document.addEventListener("invalid", tell, { capture: true });
  document.addEventListener("input", clean);
  document.addEventListener("change", clean);
}
