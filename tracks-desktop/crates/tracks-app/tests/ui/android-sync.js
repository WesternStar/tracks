// Sync on Android, through a folder: see README, "Android".
//
// Before running: the command-line tool has synced a todo "Pick up the parcel
// (from the desktop)" into the folder the app syncs through. The script adds a
// todo on the phone and syncs it out; afterwards the command line should have
// "Call the dentist from the phone".
(async () => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
  let passed = 0, failed = 0;
  const check = (name, ok, detail = "") => {
    ok ? passed++ : failed++;
    dioxus.send(`${ok ? "ok  " : "FAIL"} ${name}${ok || !detail ? "" : " :: " + detail}`);
  };
  const until = async (fn, ms = 5000) => {
    const end = Date.now() + ms;
    while (Date.now() < end) {
      try { const v = fn(); if (v) return v; } catch (_) {}
      await sleep(100);
    }
    return null;
  };
  const type = (el, text) => {
    el.value = text;
    el.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const nav = async (label) => {
    $$("nav.top button").find((b) => b.textContent.trim() === label).click();
    await sleep(500);
  };
  const todo = (text) => $$("li.todo").find((li) => $(".description", li)?.textContent === text);
  const card = () => $("section.sync")?.textContent ?? "";

  try {
    check("app is up", await until(() => $("form.add-todo"), 20000));
    check("the desktop's todo is here", await until(() => todo("Pick up the parcel (from the desktop)"), 20000));
    check("no sidebar on a phone", getComputedStyle($(".sidebar")).display === "none");

    const form = $("form.add-todo");
    type($("[name=description]", form), "Call the dentist from the phone");
    type($("[name=context]", form), "phone");
    form.requestSubmit();
    check("a todo is added on the phone", await until(() => todo("Call the dentist from the phone")));

    await nav("Data");
    check("the sync card names the folder", await until(() => card().includes("Syncing through the folder")), card());
    check("the new todo is synced by itself", await until(() => card().includes("Last synced at"), 20000), card());
    await sleep(8000);
    $$("section.sync button").find((b) => b.textContent.trim() === "Sync now")?.click();
    check("Sync now syncs", await until(() => card().includes("Last synced at"), 20000), card());
    await nav("Home");
  } catch (error) {
    check("script ran to the end", false, String(error && error.stack || error));
  }
  dioxus.send(`${failed === 0 ? "PASSED" : "FAILED"}: ${passed} ok, ${failed} failed`);
})();
