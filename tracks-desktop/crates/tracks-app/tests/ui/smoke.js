// Drives the real window: see README, "Scripted UI check".
// Each step reports "ok ..." or "FAIL ..."; the last line is the tally.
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
  const submit = async (form) => { form.requestSubmit(); await sleep(350); };
  const nav = async (label) => click($$("nav.top button").find((b) => b.textContent.trim() === label));
  const todo = (text) => $$("li.todo").find((li) => $(".description", li)?.textContent === text);
  const flash = () => $(".flash")?.textContent ?? "";
  const heading = () => $("main h2")?.textContent ?? "";

  try {
    check("app is up", await until(() => $("form.add-todo")));

    // Add a todo, creating a context and a project by typing new names.
    let form = $("form.add-todo");
    type($("[name=description]", form), "Smoke test todo");
    type($("[name=context]", form), "smoke context");
    type($("[name=project]", form), "Smoke project");
    await submit(form);
    check("add: notice shown", await until(() => flash().includes("Added")), flash());
    check("add: todo listed", await until(() => todo("Smoke test todo")));
    check("add: description cleared", $("[name=description]", form).value === "");
    check("add: context kept", $("[name=context]", form).value === "smoke context");
    check("add: context in sidebar", $$(".sidebar button").some((b) => b.textContent === "@smoke context"));
    check("add: project in sidebar", $$(".sidebar button").some((b) => b.textContent === "Smoke project"));

    // A rejected form says why and adds nothing.
    const before = $$("li.todo").length;
    type($("[name=description]", form), "   ");
    await submit(form);
    check("blank add: error shown", $(".flash.error")?.textContent.includes("blank"), flash());
    check("blank add: nothing added", $$("li.todo").length === before);

    // Extra fields: a show-from date in the future goes to the tickler.
    await click($$("form.add-todo button").find((b) => b.textContent.includes("Notes, tags")));
    check("more fields shown", $("form.add-todo [name=show_from]"));
    const future = new Date(Date.now() + 5 * 86400000).toISOString().slice(0, 10);
    type($("[name=description]", form), "Smoke deferred todo");
    type($("[name=tags]", form), "smoketag");
    type($("[name=notes]", form), "a note");
    type($("[name=show_from]", form), future);
    await submit(form);
    check("deferred add: goes to tickler", flash().includes("to the tickler"), flash());
    check("deferred add: not on home", !todo("Smoke deferred todo"));

    // Star.
    await click($("button.star", todo("Smoke test todo")));
    check("star: on", $("button.star", todo("Smoke test todo")).classList.contains("on"));
    await nav("Starred");
    check("star: on the starred screen", heading() === "Starred" && todo("Smoke test todo"));
    await nav("Home");

    // Edit.
    await click($$("button", todo("Smoke test todo")).find((b) => b.textContent === "Edit"));
    let editor = await until(() => $("li.todo.editing form"));
    check("edit: form opens with values", editor && $("[name=description]", editor).value === "Smoke test todo");
    type($("[name=description]", editor), "Smoke edited todo");
    type($("[name=tags]", editor), "smoketag, second");
    await submit(editor);
    check("edit: saved", todo("Smoke edited todo") && !$("li.todo.editing"), flash());
    check("edit: tags shown", $$(".tag", todo("Smoke edited todo")).map((t) => t.textContent).join() === "second,smoketag");

    // Tag screen.
    await click($$(".tag", todo("Smoke edited todo")).find((t) => t.textContent === "smoketag"));
    check("tag: screen lists both", heading().includes("smoketag") && todo("Smoke edited todo") && todo("Smoke deferred todo"), heading());

    // Tickler, dependencies.
    await nav("Tickler");
    check("tickler: deferred todo listed", todo("Smoke deferred todo"));
    await click($$("button", todo("Smoke deferred todo")).find((b) => b.textContent === "Edit"));
    editor = await until(() => $("li.todo.editing form"));
    const select = $("select[name=predecessor]", editor);
    const option = $$("option", select).find((o) => o.textContent.startsWith("Smoke edited todo"));
    check("depends: candidate offered", option);
    select.value = option.value;
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await sleep(100);
    await click($$("button", $("li.todo.editing")).find((b) => b.textContent === "Wait on it"));
    check("depends: chip shown in editor", await until(() => $$("li.todo.editing .chip").some((c) => c.textContent.includes("Smoke edited todo"))));
    await click($$("button", $("li.todo.editing")).find((b) => b.textContent === "Cancel"));
    check("depends: row says waiting", $(".waiting-on", todo("Smoke deferred todo"))?.textContent.includes("Smoke edited todo"));

    // Complete the predecessor: it is struck out and the waiting todo is released.
    await nav("Home");
    await click($("button.check", todo("Smoke edited todo")));
    check("complete: marked done", todo("Smoke edited todo")?.classList.contains("completed"));
    check("complete: says what was released", flash().includes("No longer waiting: Smoke deferred todo"), flash());
    await click($("button.check", todo("Smoke edited todo")));
    check("reopen: active again", todo("Smoke edited todo")?.classList.contains("active"));

    // Defer by a day from home.
    await click($$("button", todo("Smoke edited todo")).find((b) => b.textContent === "+1d"));
    check("defer: leaves home", !todo("Smoke edited todo"));
    await nav("Tickler");
    check("defer: in tickler", todo("Smoke edited todo")?.classList.contains("deferred"));

    // Delete asks first.
    const del = () => $$("button", todo("Smoke edited todo")).find((b) => b.textContent === "Delete");
    await click(del());
    await click($$(".confirm button", todo("Smoke edited todo")).find((b) => b.textContent === "No"));
    check("delete: No keeps it", todo("Smoke edited todo") && del());
    await click(del());
    await click($$(".confirm button", todo("Smoke edited todo")).find((b) => b.textContent === "Yes"));
    check("delete: Yes removes it", !todo("Smoke edited todo"));

    // Projects: add, reorder, open, edit, change state, delete.
    await nav("Projects");
    check("projects: screen", heading() === "Projects");
    form = $("main form");
    type($("[name=name]", form), "Smoke second project");
    await submit(form);
    const names = () => $$("section.entity-list")[0] ? $$("li.entity .name", $$("section.entity-list")[0]).map((b) => b.textContent) : [];
    check("projects: added at the bottom", names().at(-1) === "Smoke second project", names().join("|"));
    const line = (name) => $$("li.entity").find((li) => $(".name", li).textContent === name);
    await click($("button[title='Move up']", line("Smoke second project")));
    check("projects: moved up", names().at(-2) === "Smoke second project", names().join("|"));
    await click($$("section.entity-list h3 button")[0]);
    const sorted = [...names()].sort((a, b) => a.toLowerCase() < b.toLowerCase() ? -1 : 1);
    check("projects: sorted by name", names().join("|") === sorted.join("|"), names().join("|"));
    await click($(".name", line("Smoke second project")));
    check("project: screen opens", heading() === "Smoke second project");
    check("project: add form prefilled", $("form.add-todo [name=project]").value === "Smoke second project");
    await click($$(".screen-head button").find((b) => b.textContent === "Edit"));
    form = await until(() => $("main form.card:not(.add-todo)"));
    type($("[name=name]", form), "Smoke renamed project");
    type($("[name=description]", form), "Described by the smoke test");
    await submit(form);
    check("project: renamed", heading() === "Smoke renamed project", flash());
    check("project: description shown", $(".project-description")?.textContent === "Described by the smoke test");
    await click($$(".screen-head button").find((b) => b.textContent === "Hide"));
    check("project: hidden", $(".screen-head .badge").textContent === "hidden");
    await click($$(".screen-head button").find((b) => b.textContent === "Delete"));
    await click($$(".screen-head .confirm button").find((b) => b.textContent === "Yes"));
    check("project: deleted, back to list", heading() === "Projects" && !line("Smoke renamed project"));

    // Contexts: add, open from the sidebar, rename, delete.
    await nav("Contexts");
    form = $("main form");
    type($("[name=name]", form), "smoke second context");
    await submit(form);
    check("contexts: added", line("@smoke second context"));
    type($("[name=name]", form), "SMOKE SECOND CONTEXT");
    await submit(form);
    check("contexts: duplicate refused", $(".flash.error")?.textContent.includes("already exists"), flash());
    await click($$(".sidebar button").find((b) => b.textContent === "@smoke context"));
    check("context: screen opens", heading() === "@smoke context");
    check("context: add form prefilled", $("form.add-todo [name=context]").value === "smoke context");
    check("context: lists its todo", todo("Smoke deferred todo"));
    await click($$(".screen-head button").find((b) => b.textContent === "Rename"));
    form = await until(() => $(".screen-head form"));
    type($("[name=name]", form), "smoke renamed");
    await submit(form);
    check("context: renamed", heading() === "@smoke renamed", flash());
    await click($$(".screen-head button").find((b) => b.textContent === "Delete"));
    await click($$(".screen-head .confirm button").find((b) => b.textContent === "Yes"));
    check("context: deleted, back to list", heading() === "Contexts" && !line("@smoke renamed"));

    // ---- Phase 4 screens ----
    const pick = async (select, value) => {
      select.value = value;
      select.dispatchEvent(new Event("change", { bubbles: true }));
      await sleep(150);
    };
    const change = async (el, text) => {
      el.value = text;
      el.dispatchEvent(new Event("input", { bubbles: true }));
      el.dispatchEvent(new Event("change", { bubbles: true }));
      await sleep(200);
    };
    const button = (label, root = document) => $$("button", root).find((b) => b.textContent.trim() === label);

    // Recurring: add weekly, edit, stop, delete.
    await nav("Recurring");
    check("recurring: screen", heading() === "Recurring todos");
    await click(button("New recurring todo"));
    form = await until(() => $("form.recurring-form"));
    type($("[name=description]", form), "Smoke recurring");
    type($("[name=context]", form), "office");
    await pick($("[name=period]", form), "weekly");
    check("recurring: weekly shows weekdays", $("[name=weekday-1]", form));
    await submit(form);
    check("recurring: no weekday is refused", $(".flash.error")?.textContent.includes("weekday"), flash());
    await click($("[name=weekday-1]", form));
    await submit(form);
    const series = () => $$("li.series").find((li) => $(".description", li).textContent === "Smoke recurring");
    check("recurring: added", series()?.textContent.includes("Every week on Monday"), flash());
    await nav("Tickler");
    let generated = todo("Smoke recurring");
    if (!generated) { await nav("Home"); generated = todo("Smoke recurring"); }
    check("recurring: first todo generated", generated);
    await nav("Recurring");
    await click(button("Edit", series()));
    form = await until(() => $("form.recurring-form"));
    check("recurring: edit form filled", $("[name=period]", form).value === "weekly" && $("[name=weekday-1]", form).checked && !$("[name=weekday-2]", form).checked);
    type($("[name=every]", form), "2");
    await submit(form);
    check("recurring: edited", series()?.textContent.includes("Every 2 weeks on Monday"), flash());
    await click(button("Stop", series()));
    check("recurring: stopped", button("Restart", series()));
    await click(button("Delete", series()));
    await click($$(".confirm button", series()).find((b) => b.textContent === "Yes"));
    check("recurring: deleted", !series());

    // Notes: add with Markdown, edit, delete.
    await nav("Notes");
    form = $("form.add-note");
    type($("[name=body]", form), "Smoke **bold** note");
    await submit(form);
    check("notes: project is required", $(".flash.error")?.textContent.includes("choose a project"), flash());
    const projectOption = $$("option", $("[name=project]", form))[1];
    await pick($("[name=project]", form), projectOption.value);
    await submit(form);
    const note = () => $$("li.note").find((li) => li.textContent.includes("Smoke"));
    check("notes: added and rendered", $(".markdown strong", note())?.textContent === "bold", flash());
    const noteId = note().dataset.id;
    await click(button("Edit", note()));
    const noteEditor = $(`li.note[data-id="${noteId}"] form`);
    type($("textarea", noteEditor), "Smoke *changed* note");
    await submit(noteEditor);
    check("notes: edited", $(".markdown em", note())?.textContent === "changed");
    await click(button(projectOption.textContent, note()));
    check("notes: shown on the project screen", heading() === projectOption.textContent && note());
    await click(button("Delete", note()));
    await click($$(".confirm button", note()).find((b) => b.textContent === "Yes"));
    check("notes: deleted", !note());

    // Search from the bar.
    const box = $("form.search input");
    await nav("Home");
    const sample = $("li.todo .description").textContent;
    type(box, sample.toUpperCase());
    await submit($("form.search"));
    check("search: finds the todo ignoring case", heading().startsWith("Search") && todo(sample), heading());
    type(box, "zzzz-nothing");
    await submit($("form.search"));
    check("search: nothing found", $("main .footnote")?.textContent === "0 found.");

    // Calendar, review, done.
    await nav("Calendar");
    check("calendar: lists dated todos", heading() === "Calendar" && $$("li.todo").length > 0);
    await nav("Review");
    const dueSection = () => $$("section.entity-list")[0];
    const dueCount = () => $$("li.entity", dueSection()).length;
    const dueBefore = dueCount();
    check("review: projects due", dueBefore > 0);
    await click(button("Mark reviewed", dueSection()));
    check("review: marking moves the project", dueCount() === dueBefore - 1);
    await nav("Done");
    check("done: lists completed", heading() === "Done" && $$("li.todo.completed").length > 0);
    const firstDone = () => $$("section.todo-list").at(-1).querySelector("li.todo")?.dataset.id;
    const page1 = firstDone();
    await click(button("Older"));
    check("done: next page differs", $(".pager span").textContent.startsWith("Page 2") && firstDone() !== page1);

    // Statistics: charts, hover readout, drill-down.
    await nav("Stats");
    check("stats: ten charts", $$("figure.chart").length === 10, String($$("figure.chart").length));
    const monthly = $("figure[data-chart=monthly]");
    const hit = $$("rect.hit", monthly).at(-1);
    hit.dispatchEvent(new MouseEvent("mouseenter", { bubbles: false }));
    hit.dispatchEvent(new MouseEvent("mouseover", { bubbles: true }));
    await sleep(200);
    check("stats: hover readout", $(".readout", monthly).textContent.includes("Created"), $(".readout", monthly).textContent);
    const running = $("figure[data-chart=running-all]");
    $("rect.hit.pick", running).dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await sleep(300);
    check("stats: selecting a bar lists its todos", $(".drill") && $(".drill h3").textContent.includes("Open for 0 weeks"));
    await click($("details summary", monthly));
    check("stats: table view", $$("table tbody tr", monthly).length === 13);

    // Preferences save on change and take effect.
    await nav("Preferences");
    await change($("[name=date_format]"), "%Y-%m-%d");
    check("prefs: saved", flash().includes("Saved"), flash());
    await change($("[name=date_format]"), "%Q");
    check("prefs: bad format refused", $(".flash.error"), flash());
    await change($("[name=review_period]"), "0");
    check("prefs: zero review period refused", $(".flash.error"), flash());
    const sideHas = (title) => $$(".sidebar h4").some((h) => h.textContent === title);
    check("prefs: completed projects listed", sideHas("Completed projects"));
    await click($("[name=show_completed_projects_in_sidebar]"));
    check("prefs: sidebar follows", !sideHas("Completed projects"), flash());
    await nav("Done");
    check("prefs: date format applies", /Done \d{4}-\d{2}-\d{2}/.test($(".badge.done")?.textContent ?? ""), $(".badge.done")?.textContent);

    // Data: export, back up, change something, restore.
    await nav("Data");
    const dbPath = $("main .footnote").textContent.replace("Your data is in ", "");
    const dir = dbPath.slice(0, dbPath.lastIndexOf("/"));
    type($("[name=folder]"), dir);
    await sleep(150);
    await click(button("Export todos as CSV"));
    check("data: export", flash().includes("Todos written to " + dir), flash());
    await click(button("Export next actions as iCalendar"));
    check("data: ical", flash().includes(".ics"), flash());
    await click(button("Back up now"));
    check("data: backup", flash().includes("Backup written to " + dir), flash());
    const backupLine = () => $$("li.entity").find((li) => li.textContent.includes("tracks-backup-"));
    check("data: backup listed", await until(backupLine));
    type($("[name=folder]"), "/no/such/folder");
    await sleep(150);
    await click(button("Export notes as CSV"));
    check("data: bad folder refused", $(".flash.error")?.textContent.includes("not a folder"), flash());
    await nav("Home");
    form = $("form.add-todo");
    type($("[name=description]", form), "Made after the backup");
    type($("[name=context]", form), "office");
    await submit(form);
    check("data: todo made after backup", todo("Made after the backup"));
    await nav("Data");
    type($("[name=folder]"), dir);
    await until(backupLine);
    await click(button("Restore", backupLine()));
    await click($$(".confirm button", backupLine()).find((b) => b.textContent === "Yes"));
    check("data: restored", flash().includes("Restored") && flash().includes("before-restore-"), flash());
    await nav("Home");
    check("data: restore removed the later todo", !todo("Made after the backup"));

    // Keyboard navigation of the lists.
    const key = async (k) => {
      (document.activeElement ?? document.body).dispatchEvent(
        new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
      await sleep(250);
    };
    const selected = () => $("li.todo[data-kb]");
    document.activeElement?.blur();
    await key("j");
    const firstId = selected()?.dataset.id;
    check("keys: j selects the first todo", firstId && firstId === $("li.todo[data-id]").dataset.id);
    await key("j");
    check("keys: j moves down", selected() && selected().dataset.id !== firstId);
    await key("k");
    check("keys: k moves back up", selected()?.dataset.id === firstId);
    const wasStarred = $("button.star", selected()).classList.contains("on");
    await key("s");
    check("keys: s stars", await until(() => $("button.star", selected())?.classList.contains("on") === !wasStarred));
    await key("s");
    await key("e");
    check("keys: e opens the editor", await until(() => $("li.todo.editing form")));
    await click($$("li.todo.editing button").find((b) => b.textContent === "Cancel"));
    await key("n");
    check("keys: n goes to the add form", document.activeElement === $("form.add-todo [name=description]"));
    await key("j");
    check("keys: typing in a field is left alone", document.activeElement === $("form.add-todo [name=description]"));
    await key("Escape");
    check("keys: Escape leaves the field", document.activeElement !== $("form.add-todo [name=description]"));
    await key("/");
    check("keys: slash goes to search", document.activeElement === $("nav.top input[type=search]"));
    document.activeElement.blur();
    await key("G");
    const allRows = $$("li.todo[data-id]");
    check("keys: G selects the last todo", selected() === allRows[allRows.length - 1]);
    await key("g");
    await key("g");
    check("keys: gg selects the first todo", selected() === $("li.todo[data-id]"));
    await key("g");
    await key("p");
    check("keys: g p goes to Projects", await until(() => $("nav.top button.current")?.dataset.nav === "projects"));
    await key("g");
    await key("h");
    check("keys: g h goes Home", await until(() => $("nav.top button.current")?.dataset.nav === "home"));

    // Ctrl+e opens a multi-line field with the editor command.
    const ctrlE = (el) => el.dispatchEvent(
      new KeyboardEvent("keydown", { key: "e", ctrlKey: true, bubbles: true, cancelable: true }));
    const setEditor = async (command) => {
      await nav("Preferences");
      const input = $("[name=external_editor]");
      input.value = command;
      input.dispatchEvent(new Event("change", { bubbles: true }));
      await sleep(300);
      await nav("Home");
      if (!$("form.add-todo [name=notes]")) {
        await click($$("form.add-todo button").find((b) => b.textContent.includes("Notes, tags")));
      }
      return $("form.add-todo [name=notes]");
    };
    let notes = await setEditor("");
    type(notes, "written here");
    ctrlE(notes);
    check("editor: no command set is an error", await until(() => flash().includes("No editor command")), flash());
    check("editor: the field is released", await until(() => !notes.readOnly) && notes.value === "written here");
    notes = await setEditor(`sh -c 'printf "%s\\n" " and in the editor" >> "$0"'`);
    type(notes, "written here");
    ctrlE(notes);
    check("editor: the edited text comes back",
      await until(() => notes.value === "written here and in the editor"), JSON.stringify(notes.value));
    check("editor: the field is released again", !notes.readOnly && !notes.hasAttribute("data-external"));
    type($("form.add-todo [name=description]"), "Edited outside");
    type($("form.add-todo [name=context]"), "smoke context");
    await submit($("form.add-todo"));
    check("editor: the app saw the edited text", await until(() => todo("Edited outside")), flash());
    await setEditor("");

    // Dragging a project onto another reorders the list.
    await nav("Projects");
    const projectIds = () => $$("section.entity-list")[0] ? $$("li.entity", $$("section.entity-list")[0]).map((li) => li.dataset.id) : [];
    const beforeDrag = projectIds();
    const drag = (type, el) => el.dispatchEvent(
      new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: new DataTransfer() }));
    const rowsNow = $$("li.entity", $$("section.entity-list")[0]);
    drag("dragstart", rowsNow[0]);
    await sleep(200);
    drag("dragover", rowsNow[2]);
    await sleep(100);
    drag("drop", rowsNow[2]);
    await sleep(400);
    const expected = [beforeDrag[1], beforeDrag[2], beforeDrag[0], ...beforeDrag.slice(3)];
    check("drag: project takes the target's place", projectIds().join() === expected.join(), `${beforeDrag} -> ${projectIds()}`);

    // The remaining preferences.
    await nav("Preferences");
    check("heading shows today's date", /\d{4}/.test($("nav.top .today")?.textContent ?? ""), $("nav.top .today")?.textContent);
    const bg = () => getComputedStyle(document.documentElement).getPropertyValue("--bg").trim();
    await change($("[name=theme]"), "dark");
    check("prefs: dark theme", await until(() => bg() === "#1b1d21"), bg());
    await change($("[name=theme]"), "light");
    check("prefs: light theme", await until(() => bg() === "#f6f5f1"), bg());
    await change($("[name=theme]"), "system");
    await change($("[name=quick_add_hotkey]"), "Ctrl+NoSuchKey");
    check("prefs: bad key combination refused", $(".flash.error")?.textContent.includes("not a key combination"), flash());
    await change($("[name=backup_keep]"), "0");
    check("prefs: keeping no backups refused", $(".flash.error"), flash());
    await change($("[name=title_date_format]"), "%A %d %B");
    await change($("[name=locale]"), "de");
    const navLabels = () => $$("nav.top button").map((b) => b.textContent.trim());
    check("prefs: navigation in German", await until(() => navLabels().includes("Einstellungen")), navLabels().join());
    check("prefs: heading date in German", /(Montag|Dienstag|Mittwoch|Donnerstag|Freitag|Samstag|Sonntag)/.test($("nav.top .today").textContent), $("nav.top .today").textContent);
    await change($("[name=locale]"), "en");
    check("prefs: back to English", await until(() => navLabels().includes("Preferences")));
  } catch (error) {
    check("script ran to the end", false, String(error && error.stack || error));
  }
  dioxus.send(`${failed === 0 ? "PASSED" : "FAILED"}: ${passed} ok, ${failed} failed`);
  dioxus.send("exit");
})();
