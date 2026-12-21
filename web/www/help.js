// The ⓘ help of a form's fields: after each field's name a button that shows or hides a line
// under the field saying what it does, its default and when to change it. It is the WAI-ARIA
// Authoring Practices' disclosure pattern: a real <button> (Enter and Space work without a
// handler of ours) with aria-expanded and aria-controls naming the line, which the field's
// controls are described by (aria-describedby), so a screen reader says it with the field
// whether it is shown or not. Closed at first, and not remembered: the help is a reminder to
// open when needed, and kept open it would push the controls apart.
//
// A field asks for one in the HTML: the element that holds it has `data-help` (the sentence)
// and holds an element of class `name` (its name in words, which the button follows) and its
// controls. `addHelp(root)` does the rest, once per field, for fields written later too.

/// Fields given their help so far, for the lines' ids.
let made = 0;

/// Gives every field under `root` (itself too) that has `data-help` its ⓘ button and help
/// line, once: the button after the field's `.name`, the two in a `.name-line`, the line (a
/// <p class="help">, hidden) last in the field, and each input, select and textarea in the
/// field described by it, after anything that already describes it; a table is described
/// as a whole, not each of its cells, which would repeat the help at every one.
export function addHelp(root = document) {
  const fields = [...root.querySelectorAll("[data-help]")];
  if (root instanceof Element && root.matches("[data-help]")) fields.unshift(root);
  for (const field of fields) {
    if (field.dataset.helped) continue;
    const name = field.querySelector(".name");
    if (!name) throw new Error(`a field with data-help has no .name: ${field.dataset.help}`);
    const id = field.dataset.helpId ?? `help-${++made}`;
    const line = Object.assign(document.createElement("p"), { id, className: "help", hidden: true });
    line.append(...flagsWhole(field.dataset.help));
    const button = Object.assign(document.createElement("button"), { type: "button", className: "help-button" });
    // The name says which field's help it is; the "i" in its ring is a picture of a letter.
    button.setAttribute("aria-label", `About ${words(name)}`);
    button.setAttribute("aria-expanded", "false");
    button.setAttribute("aria-controls", id);
    const mark = Object.assign(document.createElement("span"), { className: "help-mark", textContent: "i" });
    mark.setAttribute("aria-hidden", "true");
    button.append(mark);
    button.addEventListener("click", () => show(button, line, line.hidden));
    const together = Object.assign(document.createElement("span"), { className: "name-line" });
    name.replaceWith(together);
    together.append(name, button);
    field.append(line);
    for (const control of field.querySelectorAll("table, input, select, textarea")) {
      if (control.tagName === "TABLE" || !control.closest("table")) describe(control, id);
    }
    field.dataset.helped = "true";
  }
}

/// Names `field`'s ⓘ again after its name's words changed (a size's unit, which follows the
/// source's wavelet), so the button says which field's help it is.
export function renameHelp(field) {
  const name = field.querySelector(".name");
  field.querySelector(".help-button")?.setAttribute("aria-label", `About ${words(name)}`);
}

/// Opens (`open` true) or closes the help `line` its `button` shows.
function show(button, line, open) {
  line.hidden = !open;
  button.setAttribute("aria-expanded", String(open));
}

/// `text` as nodes, each command-line flag ("--remote") in a span kept on one line: a browser
/// breaks a line after a hyphen, and "a run with --" over "remote" reads as something else.
function flagsWhole(text) {
  return text.split(/(--[a-z][a-z-]*)/).map((part, i) => (i % 2 ? Object.assign(document.createElement("span"), { className: "nowrap", textContent: part }) : part));
}

/// Adds `id` to what describes `control`, once.
function describe(control, id) {
  const ids = (control.getAttribute("aria-describedby") ?? "").split(/\s+/).filter(Boolean);
  if (!ids.includes(id)) control.setAttribute("aria-describedby", [...ids, id].join(" "));
}

/// A field's name as words, for the button's: its text without the controls' (a check box's
/// label holds the box), on one line.
function words(name) {
  return name.textContent.replace(/\s+/g, " ").trim();
}
