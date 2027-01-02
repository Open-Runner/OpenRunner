// A table that is wider than the page scrolls in a box of its own. The box
// takes the focus while it does, so that the arrow keys can move it.
function markTables() {
  for (const box of document.querySelectorAll(".md-typeset__scrollwrap")) {
    if (box.scrollWidth > box.clientWidth) {
      box.tabIndex = 0;
    } else {
      box.removeAttribute("tabindex");
    }
  }
}

window.addEventListener("load", markTables);
window.addEventListener("resize", markTables);
