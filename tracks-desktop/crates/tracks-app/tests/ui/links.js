// Checks that links sent by a second start of the app reach the running one.
// See README, "Scripted UI check". While this runs, start the app twice more
// on the same database: once with `tracks:tickler`, then with
// `tracks:add?description=From+a+link&context=errand&tags=linked`.
(async () => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const $ = (sel) => document.querySelector(sel);
  let passed = 0, failed = 0;
  const check = (name, ok, detail = "") => {
    ok ? passed++ : failed++;
    dioxus.send(`${ok ? "ok  " : "FAIL"} ${name}${ok || !detail ? "" : " :: " + detail}`);
  };
  const until = async (fn, ms) => {
    const end = Date.now() + ms;
    while (Date.now() < end) {
      try { const v = fn(); if (v) return v; } catch (_) {}
      await sleep(100);
    }
    return null;
  };
  const value = (name) => $(`form.add-todo [name=${name}]`)?.value;
  check("app is up", await until(() => $("form.add-todo"), 5000));
  dioxus.send("ready");
  check("link: screen opened", await until(() => $("main h2")?.textContent === "Tickler", 20000), $("main h2")?.textContent);
  check("link: add form filled", await until(() => $("main h2")?.textContent === "Home" && value("description") === "From a link", 20000), value("description"));
  check("link: context and tags carried", value("context") === "errand" && value("tags") === "linked", `${value("context")} / ${value("tags")}`);
  check("link: nothing saved", ![...document.querySelectorAll("li.todo .description")].some((d) => d.textContent === "From a link"));
  dioxus.send(`${failed === 0 ? "PASSED" : "FAILED"}: ${passed} ok, ${failed} failed`);
  dioxus.send("exit");
})();
