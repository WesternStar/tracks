// Keyboard control. Loaded once by the app shell.
//
// In the todo lists:
//
//   j / ArrowDown   next todo          k / ArrowUp   previous todo
//   gg              first todo         G             last todo
//   Ctrl+d          ten down           Ctrl+u        ten up
//   x or Space      done / not done    s             star
//   e or Enter      edit               d             delete (asks first)
//   1               defer a day        7             defer a week
//   n               new todo           /             search
//   g then a letter go to a screen: h home, s starred, p projects,
//                   c contexts, t tickler, r recurring, d done, n notes
//   Escape          leave a field, or clear the selection
//
// The selected row carries a data-kb attribute, which the app's own
// rendering never touches.
//
// Ctrl+e in a multi-line field opens it in the user's editor: see editor.js.
(function () {
  if (window.__tracksKeys) return;
  window.__tracksKeys = true;
  let index = -1;
  // A "g" waiting for its second key, in the lists.
  let chord = false;

  const rows = () => Array.from(document.querySelectorAll("li.todo[data-id]"));
  const typing = (el) =>
    el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT" || el.isContentEditable);

  function current() {
    const list = rows();
    const marked = list.findIndex((row) => row.hasAttribute("data-kb"));
    if (marked >= 0) index = marked;
    return { list, row: marked >= 0 ? list[marked] : null };
  }

  function select(list, to) {
    list.forEach((row) => row.removeAttribute("data-kb"));
    if (list.length === 0 || to < 0) {
      index = -1;
      return;
    }
    index = Math.min(to, list.length - 1);
    list[index].setAttribute("data-kb", "");
    list[index].scrollIntoView({ block: "nearest" });
  }

  function press(row, selector) {
    const button = row && row.querySelector(selector);
    if (button) button.click();
    return Boolean(button);
  }

  function focus(selector) {
    const field = document.querySelector(selector);
    if (field) field.focus();
    return Boolean(field);
  }

  const SCREENS = { h: "home", s: "starred", p: "projects", c: "contexts", t: "tickler", r: "recurring", d: "done", n: "notes" };

  function listKey(event) {
    const { list, row } = current();
    // A row that has gone, because it was completed or deleted, leaves the
    // selection on whatever took its place.
    const at = row ? index : Math.min(index, list.length - 1);
    if (event.ctrlKey) {
      if (event.key === "d") select(list, Math.max(at, 0) + (row ? 10 : 9));
      else if (event.key === "u") select(list, Math.max(at - 10, 0));
      else return false;
      return true;
    }
    if (chord) {
      chord = false;
      if (event.key === "g") {
        select(list, 0);
        return true;
      }
      const screen = SCREENS[event.key];
      return Boolean(screen) && press(document, `nav.top button[data-nav=${screen}]`);
    }
    switch (event.key) {
      case "j":
      case "ArrowDown":
        select(list, row ? at + 1 : Math.max(at, 0));
        return true;
      case "k":
      case "ArrowUp":
        select(list, row ? Math.max(at - 1, 0) : Math.max(at, 0));
        return true;
      case "g":
        chord = true;
        return true;
      case "G":
        select(list, list.length - 1);
        return true;
      case "x":
      case " ":
        return press(row, "button.check");
      case "s":
        return press(row, "button.star");
      case "e":
      case "Enter":
        return press(row, "button.edit");
      case "d":
        return press(row, "button.delete");
      case "1":
        return press(row, "button.defer1");
      case "7":
        return press(row, "button.defer7");
      case "n":
        return focus(".add-todo input[name=description]");
      case "/":
        return focus("nav.top input[type=search]");
      case "Escape":
        select(list, -1);
        return true;
      default:
        return false;
    }
  }

  document.addEventListener("keydown", (event) => {
    if (typing(event.target)) {
      if (event.key === "Escape") event.target.blur();
      return;
    }
    if (event.metaKey || event.altKey) return;
    if (listKey(event)) event.preventDefault();
  });
})();
