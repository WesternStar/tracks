// Ctrl+e in a multi-line field hands its text to the app, which opens it in
// the user's editor. The field is locked until the app answers with the new
// text, or with null when there is nothing to take back.
if (!window.__tracksEditor) {
  window.__tracksEditor = true;
  let waiting = null;
  document.addEventListener("keydown", (event) => {
    const field = event.target;
    if (!event.ctrlKey || event.key !== "e" || field.tagName !== "TEXTAREA") return;
    event.preventDefault();
    if (waiting) return;
    waiting = field;
    field.readOnly = true;
    field.setAttribute("data-external", "");
    dioxus.send(field.value);
  });
  while (true) {
    const reply = await dioxus.recv();
    const field = waiting;
    waiting = null;
    if (!field) continue;
    field.readOnly = false;
    field.removeAttribute("data-external");
    if (typeof reply === "string" && field.isConnected) {
      field.value = reply;
      field.dispatchEvent(new Event("input", { bubbles: true }));
      field.focus();
    }
  }
}
