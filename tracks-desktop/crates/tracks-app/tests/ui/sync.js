// Sync in the real window, through a folder: see README, "Scripted UI check".
//
// Before running: another device (the command-line tool) has synced a todo
// "From the phone" into the folder named by TRACKS_SYNC_FOLDER, and this
// app's database is new. Afterwards, sync the other device again: it should
// have "From the desktop".
(async () => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
  let passed = 0, failed = 0;
  const check = (name, ok, detail = "") => {
    ok ? passed++ : failed++;
    dioxus.send(`${ok ? "ok  " : "FAIL"} ${name}${ok || !detail ? "" : " :: " + detail}`);
  };
  const until = async (fn, ms = 3000) => {
    const end = Date.now() + ms;
    while (Date.now() < end) {
      try { const v = fn(); if (v) return v; } catch (_) {}
      await sleep(40);
    }
    return null;
  };
  const type = (el, text) => {
    el.value = text;
    el.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const click = async (el) => { el.click(); await sleep(250); };
  const nav = async (label) => click($$("nav.top button").find((b) => b.textContent.trim() === label));
  const todo = (text) => $$("li.todo").find((li) => $(".description", li)?.textContent === text);
  const card = () => $("section.sync")?.textContent ?? "";

  try {
    check("app is up", await until(() => $("form.add-todo")));
    check("the other device's todo arrives at start", await until(() => todo("From the phone"), 10000));

    const form = $("form.add-todo");
    type($("[name=description]", form), "From the desktop");
    type($("[name=context]", form), "phone");
    form.requestSubmit();
    check("a todo is added here", await until(() => todo("From the desktop")));

    await nav("Data");
    check("the sync card names the folder", await until(() => card().includes("Syncing through the folder")), card());
    // An edit is synced a few seconds after it is made, without asking.
    check("the edit is synced by itself", await until(() => card().includes("Last synced at"), 15000), card());
    const now = $$("section.sync button").find((b) => b.textContent.trim() === "Sync now");
    check("there is a Sync now button", now);
    await click(now);
    check("Sync now syncs", await until(() => card().includes("Last synced at"), 10000), card());
  } catch (error) {
    check("script ran to the end", false, String(error && error.stack || error));
  }
  dioxus.send(`${failed === 0 ? "PASSED" : "FAILED"}: ${passed} ok, ${failed} failed`);
  dioxus.send("exit");
})();
