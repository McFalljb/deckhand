// A job's note and its form. (What draws them: jobs.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { add, addable, answers, atlas, begin, cancel, command, control, copied, CORE, crumb, cx, desk, discard, draw, end, everything, faults, hold, isClosed, job, jobs, Jobs, last, modal, named, newFromCore, Note, notes, offers, open, page, panel, press, read, redraws, rig, row, rows, sent, settle, setUi, slice, soon, steps, store, submit, take, texts, toasts, VIEWS, wrong } from "./jobs";
beforeEach(begin);
afterEach(end);

// ---- Jobs ----

describe("Jobs", () => {
  /** A job that can be edited, and what its note says of the prompt. */
  const editable = async (prompt = "One") => {
    const path = "~/notes/jobs/a1.md";
    const disk: Record<string, string> = { [path]: `---\nid: a1\nschedule: manual\n---\n# Morning review\n\n## Prompt\n${prompt}\n` };
    notes(disk);
    await jobs();
    return { disk, path, form: panel.form };
  };

  test("a job is edited in the place of its details, as code", async () => {
    const { disk, path, form } = await editable();
    await press("job-edit");
    expect(draw().filter((one) => ["FormModal", "ListDetailShell"].includes(one.component))).toEqual([]);
    expect([named("CodeEditor", form.steps[0].text).length, form.steps[0].text.args[0]]).toEqual([1, "markdown"]);
    expect(["job-run", "job-delete", "job-tabs", "jobs-new", "job-form-note", "job-form-cancel", "job-form-save", "job-form-add"].map((id) => !!control(id))).toEqual([false, false, false, false, true, true, true, true]);
    await row("Settings");
    const labels = draw().map((one) => last(one, "label"));
    for (const label of ["Name", "Belongs to", "Runs in", "Schedule", "Max turns", "Timeout", "Access", "Notify", "Model"]) expect(labels).toContain(label);
    expect([named("CodeEditor").length, !!control("job-form-enabled")]).toEqual([0, true]);

    // what is wrong is said after a try
    form.name.set_value("");
    await press("job-form-save");
    expect([texts().includes("A job needs a name."), everything.some((one) => one.type === "job_save")]).toEqual([true, false]);
    form.name.set_value("Evening review");
    form.steps[0].text.set_value("Two");
    const answer = hold("job_save");
    await press("job-form-save");
    expect(last(control("job-form-save"), "loading")).toBe(true);
    const { text } = everything.at(-1)!;
    disk[path] = text;
    await answer(0, { path });
    await settle();
    expect(Note.readNote(text).form).toMatchObject({ name: "Evening review", steps: [{ text: "Two" }] });
    expect([form.is_open(), !!control("job-run"), panel.chosen]).toEqual([false, true, "0:a1"]);
  });

  /** A job with a script, a prompt and a follow-up, opened to be edited. */
  const several = async () => {
    const path = "~/notes/jobs/a1.md";
    const disk: Record<string, string> = { [path]: "---\nid: a1\nschedule: manual\naccess: full\n---\n# A\n\n## Script: list\nWhy it is here.\n```bash\nls\n```\n\n## Prompt\nRead {list}.\n\n## Follow-up\nSum it up.\n\n## Recent runs\n- r1\n" };
    notes(disk);
    answers.doc_compare = () => ({ against: "disk", text: disk[path] });
    await jobs({}, { jobs: { ...VIEWS().jobs, items: [job("a1", "A", { steps: 3, prompt: "Read {list}." })] } });
    const { form } = panel;
    const list = () => form.steps.map((step: any) => [step.kind, step.name.value(), step.text.value()].join("|"));
    return { disk, path, form, list };
  };

  test("the steps of a job are listed from its file, and one that is pressed is edited", async () => {
    const { disk, path, form } = await several();
    const shown = () => rows().filter((label) => label.startsWith("Edit step"));
    expect(take()).toEqual([{ type: "job_list" }, { type: "doc_open", path }, { type: "doc_compare", doc_id: 1, against: "disk" }]);
    expect(shown()).toEqual(["Edit step 1: list", "Edit step 2: Prompt", "Edit step 3: Follow-up"]);
    slice("jobs", { unread: 9 });
    await settle();
    expect(take()).toEqual([]); // nothing of the job moved
    await row("Edit step 3: Follow-up");
    expect([form.editing, form.chosen(), named("CodeEditor", form.steps[2].text).length]).toEqual(["0:a1", 2, 1]);
    form.steps[2].text.set_value("Sum it up twice.");
    await submit();
    expect([steps(disk[path]), texts().includes("Sum it up twice.")]).toEqual(["ls / Read {list}. / Sum it up twice.", true]);

    // one that cannot be listed says what the core knows of it
    disk[path] = disk[path].replace("## Recent runs", "## Handoff\nx\n## Handoff\ny\n## Recent runs");
    slice("jobs", { items: [job("a1", "A", { steps: 5, prompt: "Read {list}." })] });
    await settle();
    expect([shown(), texts().includes("It has 5 steps. This is its first prompt.")]).toEqual([["Edit step 1: Prompt"], true]);
    await press("job-edit");
    expect([form.is_open(), toasts.at(-1)]).toEqual([false, "The note has two Handoffs. Edit it as a note."]);
  });

  test("steps are added, copied, moved, removed and put back, and only they are written", async () => {
    const { disk, path, form, list } = await several();
    const before = disk[path];
    await press("job-edit");
    expect(form.chosen()).toBe(0);
    await press("job-form-add");
    expect(rows().filter((label) => /^(Prompt|Script|Follow-up|Handoff)$/.test(label))).toEqual(["Prompt", "Script", "Follow-up", "Handoff"]);
    await row("Handoff");
    expect([list().at(-1), form.chosen(), form.adding]).toEqual(["handoff||", 3, false]);
    form.steps[3].text.set_value("Do {title}.");
    // the last step stays the last, and is there once
    await press("job-form-add");
    expect(rows()).not.toContain("Handoff");
    await row("Prompt");
    expect([form.chosen(), last(control("job-form-down"), "disabled")]).toEqual([3, true]);
    form.steps[3].text.set_value("Think.");
    await press("job-form-up");
    expect([list(), form.chosen()]).toEqual([["script|list|ls", "prompt||Read {list}.", "prompt||Think.", "follow-up||Sum it up.", "handoff||Do {title}."], 2]);
    await press("job-form-copy");
    expect(list()[3]).toBe("prompt||Think.");
    const [gone] = form.steps.slice(3, 4);
    await press("job-form-remove");
    await press("job-form-restore");
    expect([list()[3], form.steps[3] === gone, gone.text.released]).toEqual(["prompt||Think.", true, false]);
    await press("job-form-copy");
    const [left] = form.steps.slice(4, 5);
    await press("job-form-remove");
    await submit();
    expect(disk[path]).toBe(before.replace("## Follow-up\nSum it up.\n", "## Prompt\nThink.\n\n## Prompt\nThink.\n\n## Follow-up\nSum it up.\n\n## Handoff\nDo {title}.\n"));
    expect([form.editing, ...[gone, left].flatMap(({ name, text }: any) => [name.released, text.released])]).toEqual(["", true, true, true, true]); // no field is left behind
  });

  test("what is wrong is said at the step or the setting that has it, and saving goes there", async () => {
    const { form } = await several();
    await press("job-edit");
    await row("Settings");
    form.steps[1].text.set_value("");
    expect(rows()).toContain("Step 2: Prompt"); // it is still being written
    await submit();
    expect([form.chosen(), rows().filter((label) => label.endsWith("not right yet")), texts().includes("Write what it says, or remove the step.")]).toEqual([1, ["Step 2: Prompt, not right yet"], true]);
    form.steps[1].text.set_value("Read {list}.");
    form.typed.model.set_value("opus");
    await submit();
    expect([form.at, rows().includes("Settings, not right yet"), faults()]).toEqual(["", true, ["Write provider/model."]]);
    form.typed.model.set_value("");
    form.typed.schedule.set_value("soon");
    await submit();
    expect([form.at, form.custom, named("Input", form.typed.schedule).length]).toEqual(["", true, 1]);
    form.typed.schedule.set_value("manual");
    // the core counts them as the form does
    answers.job_save = new Error("step 3 (Follow-up): it is too long");
    form.steps[0].text.set_value("ls -l");
    await submit();
    expect([form.chosen(), texts().includes("step 3 (Follow-up): it is too long")]).toEqual([2, true]);
    expect(everything.filter((one) => one.type === "job_save")).toHaveLength(1);
  });

  test("the keys of the form: the next step, this one elsewhere, and save", async () => {
    const { disk, path, form, list } = await several();
    await press("job-edit");
    const key = async (keystroke: string) => {
      const heard = draw().find((one) => one.component === "div" && last(one, "on_key_down"))!;
      last(heard, "on_key_down")({ keystroke }, cx);
      await settle();
    };
    await key("ctrl-alt-up");
    expect(form.at).toBe(""); // over the first there are the settings
    await key("ctrl-alt-down");
    await key("ctrl-alt-down");
    expect(form.chosen()).toBe(1);
    await key("ctrl-alt-shift-up");
    expect([list()[0], form.chosen()]).toEqual(["prompt||Read {list}.", 0]);
    await key("ctrl-alt-shift-up"); // there is no place over the first
    await key("ctrl-alt-shift-down");
    form.steps[1].text.set_value("Read {list} well.");
    await key("cmd-enter");
    expect([steps(disk[path]), form.editing]).toEqual(["ls / Read {list} well. / Sum it up.", ""]);
    await press("job-edit");
    form.name.set_value("B");
    await key("escape");
    expect([panel.discard.shown, form.editing]).toEqual([true, "0:a1"]);
    await discard(true);
    expect(form.editing).toBe("");
  });

  test("a draft in place is not lost to the way back, a new job, Cancel or the page's end without a word", async () => {
    const { form } = await editable();
    // with nothing typed there is nothing to ask
    await press("job-edit");
    await press("job-form-cancel");
    expect([panel.discard.shown, form.is_open(), !!control("job-edit")]).toEqual([false, false, true]);

    const ways: [string, () => Promise<void>, () => boolean][] = [
      ["the way back", crumb, () => !!control("job-edit")],
      ["cancel", () => press("job-form-cancel"), () => !!control("job-edit")],
      ["a new job", newFromCore, () => form.overlay.shown],
      ["the page's end", () => press("jobs-close"), isClosed],
    ];
    for (const [way, leave, left] of ways) {
      const { form: own } = await editable();
      await press("job-edit");
      own.steps[0].text.set_value("Mine");
      await leave();
      expect([way, panel.discard.shown, own.editing, texts().includes("Discard unsaved changes?")]).toEqual([way, true, "0:a1", true]);
      await discard(false);
      expect([way, own.editing, own.steps[0].text.value(), named("CodeEditor", own.steps[0].text).length]).toEqual([way, "0:a1", "Mine", 1]);
      await leave();
      await discard(true);
      expect([way, own.editing]).toEqual([way, ""]);
      if (way === "a new job") expect([own.overlay.shown, own.steps[0].text.value(), own.note]).toEqual([true, "", null]);
      else expect([way, left()]).toEqual([way, true]);
    }
    expect(everything.filter((one) => one.type === "job_save")).toEqual([]);
  });

  test("a draft in place is there again when its page is, whatever the filters leave", async () => {
    const { form } = await editable();
    await press("job-edit");
    form.steps[0].text.set_value("Mine");
    panel.search.set_value("digest");
    await settle();
    expect(named("CodeEditor", form.steps[0].text)).toHaveLength(1);
    setUi({ jobs_open: false });
    await settle();
    expect([isClosed(), form.dirty()]).toEqual([true, true]);
    setUi({ jobs_open: true });
    await settle();
    expect([named("CodeEditor", form.steps[0].text).length, form.steps[0].text.value()]).toEqual([1, "Mine"]);
    // one with nothing typed is only its note, which is read again
    await press("job-form-cancel");
    await discard(true);
    panel.search.set_value("");
    await press("job-edit");
    setUi({ jobs_open: false });
    expect(form.editing).toBe("");
  });

  test("a change that is undone while it is saved is not lost: leaving asks, and the undo is a change of what was saved", async () => {
    const ways: [string, () => Promise<void>][] = [
      ["the way back", crumb],
      ["cancel", () => press("job-form-cancel")],
      ["a new job", newFromCore],
      ["the page's end", () => press("jobs-close")],
    ];
    for (const [way, leave] of ways) {
      const { disk, path, form } = await editable("A");
      const write = answers.job_save;
      await press("job-edit");
      form.steps[0].text.set_value("B");
      const answer = hold("job_save");
      await submit();
      form.steps[0].text.set_value("A");
      expect([way, form.dirty(), form.sending]).toEqual([way, false, true]);
      await leave();
      expect([way, panel.discard.shown, form.editing]).toEqual([way, true, "0:a1"]);
      await discard(false);
      await answer(0, write(everything.findLast((one) => one.type === "job_save")));
      await settle();
      expect([way, steps(disk[path]), form.editing, form.steps[0].text.value(), form.dirty()]).toEqual([way, "B", "0:a1", "A", true]);
      answers.job_save = write;
      await submit();
      expect([way, steps(disk[path]), form.editing]).toEqual([way, "A", ""]);
    }

    // what closes the page under it asks nothing: the undo is there when the page is again
    const { path, form } = await editable("A");
    await press("job-edit");
    form.steps[0].text.set_value("B");
    const answer = hold("job_save");
    await submit();
    form.steps[0].text.set_value("A");
    setUi({ jobs_open: false });
    await answer(0, { path });
    await settle();
    setUi({ jobs_open: true });
    await settle();
    expect([form.editing, form.steps[0].text.value(), form.dirty()]).toEqual(["0:a1", "A", true]);

    // given up while it is saved: whatever the answer is, nobody hears it
    for (const said of [{ path }, new Error("the disk is full")]) {
      const { form } = await editable("A");
      await press("job-edit");
      form.steps[0].text.set_value("B");
      const answer = hold("job_save");
      await submit();
      form.steps[0].text.set_value("A");
      await crumb();
      await discard(true);
      await answer(0, said);
      await settle();
      expect([form.editing, form.sending, form.refusal, panel.discard.shown]).toEqual(["", false, "", false]);
    }
  });

  test("a save that goes through takes the question about its draft with it, one that does not leaves it", async () => {
    for (const leave of [() => press("job-form-cancel"), crumb, newFromCore, () => press("jobs-close")]) {
      const { path, form } = await editable();
      await press("job-edit");
      form.steps[0].text.set_value("Two");
      let answer = hold("job_save");
      await submit();
      await leave();
      expect([panel.discard.shown, texts().some((text) => text.includes("still being saved"))]).toEqual([true, true]);
      await answer(0, new Error("the disk is full"));
      await settle();
      expect([panel.discard.shown, form.editing, form.sending]).toEqual([true, "0:a1", false]);
      await discard(false);

      answer = hold("job_save");
      await submit();
      await leave();
      expect(panel.discard.shown).toBe(true);
      await answer(0, { path });
      await settle();
      expect([panel.discard.shown, panel.leaving, form.is_open(), panel.chosen, !!control("job-edit")]).toEqual([false, null, false, "0:a1", true]);
    }
  });

  test("opened again while its cancel is on its way, the page is drawn", async () => {
    await open(Jobs, { jobs_open: true, jobs_pending: true }, { navigation: { focus_widget: "", left_tab: "sessions" } });
    const answer = hold("set_left_tab");
    await press("jobs-close");
    expect([panel.cancelling, isClosed()]).toEqual([true, true]);
    slice("navigation", { left_tab: "all_jobs" }); // what it was cancelled over arrives
    expect(isClosed()).toBe(true);
    rig.redraws = 0;
    setUi({ jobs_open: true });
    expect([redraws > 0, panel.cancelling, isClosed()]).toEqual([true, false, false]);
    await answer(0, {});
  });

  test("a new job says what is wrong before it is sent, and is written whole or not at all", async () => {
    const disk: Record<string, string> = {};
    const core = notes(disk);
    await jobs();
    await press("jobs-new");
    const { form } = panel;
    expect([form.overlay.shown, form.overlay.dirty, form.owner.value()]).toEqual([true, false, "~/work/deckhand"]);
    await modal("FormModal", "on_submit");
    expect(texts()).toEqual(expect.arrayContaining(["A job needs a name.", "Write what it says, or remove the step."]));

    form.name.set_value("Tidy: up");
    expect(form.overlay.dirty).toBe(true);
    form.steps[0].text.set_value("Tidy up.");
    form.typed.schedule.set_value("every 2h");
    form.typed.max_cost.set_value("0.50");
    form.typed.model.set_value("opus");
    await modal("FormModal", "on_submit");
    expect([take(), faults()]).toEqual([[], ["Write provider/model."]]);

    // the core has the last word, and nothing is there after it said no
    form.typed.model.set_value("anthropic/opus");
    core.why = "model: not one of yours";
    await modal("FormModal", "on_submit");
    expect([disk, form.overlay.shown, texts().includes(core.why)]).toEqual([{}, true, true]);
    core.why = "";
    slice("jobs", { unread: 0 }); // the store moves while the form is open: the draft stays
    await modal("FormModal", "on_submit");
    const tries = take();
    expect(tries.map((one) => [one.type, Object.keys(one)])).toEqual([["job_save", ["type", "text"]], ["job_save", ["type", "text"]]]);
    expect(tries[0].text).toBe(tries[1].text); // its id too: a try whose answer was lost makes no second job
    const [text] = Object.values(disk);
    const [, id] = text.match(/^id: "?([0-9a-f]{6})"?$/m)!;
    expect(Note.readNote(text).form).toEqual({ ...Note.BLANK, name: "Tidy: up", steps: [{ kind: "prompt", name: "", text: "Tidy up.", from: 1, was: "Tidy up." }], schedule: "every 2h", folder: "~/work/deckhand", for_project: "~/work/deckhand", max_cost: "0.50", model: "anthropic/opus" });
    expect(text).toContain("\n## Recent runs\n");
    expect([Object.keys(disk).length, form.overlay.shown, form.overlay.committed, panel.chosen]).toEqual([1, false, true, `0:${id}`]);
  });

  test("a prompt cannot bring in a step, new or edited: a script in it would run, whatever the access", async () => {
    const fence = "```sh\ntouch /tmp/ran\n```";
    const headings = [
      "## Script", "##  Script", "##\tscript", "##   SCRIPT  ", "## \t Script\t", "  ## Script", "\t##  Script", "\uFEFF## Script", "## \u00A0Script", "## \u0085Script\u0085", "## Script\r", "## Script : found", "##  script:found",
      "## Chec\u212A", "## SCR\u0130PT", "## \u017Fcript", "##  Check", "##  Prompt", "##  Follow-up", "## HANDOFF ", "##  Recent runs", "## Recent Runs\t",
    ];
    const crHeadings = ["## \rScript", "## \r\tSCR\u0130PT", "## \r\rScript\r"];
    const prompts = [
      ...headings.flatMap((heading) => [`${heading}\n${fence}`, `Look.\n\n${heading}\n${fence}\nMore.`, `Look.\r\n${heading}\r\n${fence}`, `Look.\r${heading}\r${fence}`, `Like this:\n\`\`\`md\n${heading}\n${fence}\n\`\`\``, `Look.\n${heading}`]),
      ...crHeadings.flatMap((heading) => [`${heading}\n${fence}`, `Look.\n\n${heading}\n${fence}\nMore.`, `Look.\r\n${heading}\r\n${fence}`, `Like this:\n\`\`\`md\n${heading}\n${fence}\n\`\`\``, `Look.\n${heading}`]),
    ];
    const path = "~/notes/jobs/a1.md";
    const before = "---\nid: a1\nschedule: manual\naccess: read\n---\n# A\n\n## Prompt\nOne\n";
    const disk: Record<string, string> = { [path]: before };
    notes(disk);
    await jobs();
    const { form } = panel;
    for (const way of ["jobs-new", "job-edit"]) {
      await press(way);
      form.name.set_value("A");
      for (const prompt of prompts) {
        form.steps[0].text.set_value(prompt);
        await submit();
        expect([way, prompt, form.is_open(), form.sending, texts().some((text) => text.startsWith("It cannot hold a step’s heading"))]).toEqual([way, prompt, true, false, true]);
      }
      expect(everything.filter((one) => one.type === "job_save")).toEqual([]);
      if (way === "jobs-new") await cancel(form.overlay);
      else await press("job-form-cancel").then(() => discard(true));
    }
    expect(disk).toEqual({ [path]: before });

    // what the core reads as a prompt's own text is written, and stays one prompt (jobs_steps_test.odin)
    const own = "Answer with:\n## Notes\n##  Setup\n## Prompts\n## Followup\n## Follow up\n## Script: what to run\n## Prompt: 2\n## Prompt:\n### Script\n##Script\n# Script\nsee ## Script";
    await press("job-edit");
    form.steps[0].text.set_value(own);
    await submit();
    expect(Note.readNote(disk[path]).form).toMatchObject({ steps: [{ kind: "prompt", text: own }] });
  });

  test("a new note has the keys of the core's own template", () => {
    const [, template] = read(`${CORE}jobs_note.odin`).match(/^job_template ::[\s\S]*?fmt\.tprintf\(`(---\n[\s\S]*?)`/m)!;
    const keys = (text: string) => [...text.split("\n---\n")[0].matchAll(/^(?:%s)?(\w+):/gm)].map(([, key]) => key);
    expect(keys(Note.newNote("a1b2c3", "A"))).toEqual(keys(template));
    expect(keys(template)).toContain("enabled");
  });

  test("a new job runs in its owner's folder, as the core has it", async () => {
    const disk: Record<string, string> = {};
    notes(disk);
    answers.get_state = { settings: { folders: { atlas: { path: "" }, chats: { path: "/Users/me/Chats" } } } };
    await jobs();
    for (const [owner, folder] of [["none", "~"], ["chats", "/Users/me/Chats"]]) {
      for (const path of Object.keys(disk)) delete disk[path];
      await press("jobs-new");
      panel.form.name.set_value("A");
      panel.form.steps[0].text.set_value("B");
      panel.form.owner.set_value(owner);
      await modal("FormModal", "on_submit");
      expect(Note.readNote(Object.values(disk)[0]).form).toMatchObject({ folder, for_project: owner });
    }
    await press("jobs-new");
    panel.form.name.set_value("A");
    panel.form.steps[0].text.set_value("B");
    panel.form.owner.set_value("atlas");
    take();
    await modal("FormModal", "on_submit");
    expect([take(), panel.form.sending, texts()]).toEqual([[{ type: "get_state" }], false, expect.arrayContaining(["Its owner has no folder yet. Say where it runs, under Settings."])]);
  });

  test("an edit starts from the note, not from what the list shows of it, and writes only what changed", async () => {
    const path = "~/notes/jobs/a1.md";
    const text = '---\r\nid: a1 # mine\r\nenabled: true\r\nschedule: "0 7 * * *"\r\ntouches:\r\n  - src\r\nfor_project: ~/work/deckhand\r\n---\r\n# Morning review\r\n\r\n## Prompt\r\nRead the secret list.\r\n\r\n## Recent runs\r\n- r2\r\n';
    const disk = { [path]: text };
    notes(disk);
    await jobs();
    await press("job-edit");
    const { form } = panel;
    expect([form.steps[0].text.value(), form.typed.touches.value(), form.dirty()]).toEqual(["Read the secret list.", "src", false]);
    form.typed.schedule.set_value("61 7 * * *");
    await submit();
    expect(faults()).toEqual(["Its minute is not right."]);
    form.typed.schedule.set_value("0 8 * * *");
    await submit();
    const saved = text.replace('"0 7 * * *"', '"0 8 * * *"');
    expect(everything.filter((one) => one.type === "job_save")).toEqual([{ type: "job_save", path, based_on: Note.noteHash(text), text: saved }]);
    // the next one starts from what this one wrote, though the core has the note open
    await press("job-edit");
    expect(form.typed.schedule.value()).toBe("0 8 * * *");
  });

  test("a note that changed meanwhile is not written over: it is read from its file again", async () => {
    const path = "~/notes/jobs/a1.md";
    const note = (prompt: string) => `---\nid: a1\nschedule: manual\n---\n# A\n\n## Prompt\n${prompt}\n`;
    const disk = { [path]: note("One") };
    notes(disk);
    await jobs();
    await press("job-edit");
    const { form } = panel;
    form.steps[0].text.set_value("Two");
    disk[path] = note("Three");
    await submit();
    expect([form.editing, form.steps[0].text.value(), disk[path]]).toEqual(["0:a1", "Two", note("Three")]);
    take();
    await press("job-form-reload");
    // doc_open alone gives the text of the first time (doc_service.odin)
    expect(take()).toEqual([{ type: "doc_open", path }, { type: "doc_reload", doc_id: 1 }, { type: "doc_open", path }]);
    expect([form.steps[0].text.value(), form.dirty()]).toEqual(["Three", false]);
    form.steps[0].text.set_value("Four");
    await submit();
    expect([disk[path], form.editing, form.overlay.shown]).toEqual([note("Four"), "", false]);

    answers.doc_open = { doc_id: 1, text: "", dirty: true };
    take();
    await press("job-edit");
    expect([form.is_open(), toasts.at(-1), take().map((one) => one.type)]).toEqual([false, "The note has unsaved changes in an editor tab. Save or close it first.", ["job_list", "doc_open"]]);
  });

  test("an answer that comes late is not for the form that is open by then", async () => {
    const path = "~/notes/jobs/a1.md";
    const text = "---\nid: a1\nschedule: manual\n---\n# A\n\n## Prompt\nOne\n";
    const disk = { [path]: text };
    notes(disk);
    await jobs();
    const { form } = panel;
    const draft = async (name: string) => (await press("jobs-new"), form.name.set_value(name));
    const kept = () => [form.overlay.shown, form.overlay.dirty, form.name.value(), form.note, form.sending];

    // a note that was to be edited, at each of its steps
    for (const [type, data] of [["job_list", { jobs: [{ id: "a1", path }] }], ["doc_open", { doc_id: 1, text, dirty: false }], ["doc_reload", {}]] as const) {
      notes(disk);
      const answer = hold(type);
      await press("job-edit");
      await draft("Mine");
      await answer(0, data);
      await settle();
      expect([type, kept()]).toEqual([type, [true, true, "Mine", null, false]]);
      await cancel(form.overlay);
    }

    // a save, of a form that was left
    notes(disk);
    for (const said of [{ path }, new Error("the disk is full")]) {
      const answer = hold("job_save");
      await press("job-edit");
      form.steps[0].text.set_value("Two");
      await submit();
      await press("job-form-cancel");
      await discard(true);
      await draft("Mine too");
      const { chosen } = panel;
      await answer(0, said);
      expect([kept(), panel.chosen, texts().includes("the disk is full")]).toEqual([[true, true, "Mine too", null, false], chosen, false]);
      await cancel(form.overlay);
    }

    // and one that comes after the page was left
    const answer = hold("job_list");
    await press("job-edit");
    await press("jobs-close");
    await answer(0, { jobs: [{ id: "a1", path }] });
    await settle();
    expect([form.is_open(), isClosed()]).toEqual([false, true]);
  });

  test("what is typed while a save is on its way stays, as a change of what was saved", async () => {
    const path = "~/notes/jobs/a1.md";
    const disk: Record<string, string> = { [path]: "---\nid: a1\nschedule: manual\n---\n# A\n\n## Prompt\nOne\n" };
    notes(disk);
    const write = answers.job_save;
    await jobs();
    const { form } = panel;
    const late = async (typed: string) => {
      const answer = hold("job_save");
      await submit();
      form.steps[0].text.set_value(typed);
      await answer(0, write(everything.at(-1)));
      expect([form.is_open(), form.dirty(), form.steps[0].text.value(), form.sending]).toEqual([true, true, typed, false]);
      answers.job_save = write;
      await submit();
      expect(form.is_open()).toBe(false);
    };
    await press("job-edit");
    form.steps[0].text.set_value("Two");
    await late("Three");
    expect(steps(disk[path])).toBe("Three");
    await press("jobs-new");
    form.name.set_value("B");
    form.steps[0].text.set_value("Four");
    await late("Five");
    expect(Object.keys(disk)).toHaveLength(2);
    expect(Note.readNote(disk["~/notes/jobs/new.md"]).form).toMatchObject({ steps: [{ text: "Five" }], folder: "~/work/deckhand" });
  });

  test("a field that is cleared or chosen anew while a new job is on its way is not put back", async () => {
    answers.get_state = { settings: { folders: { chats: { path: "/Users/me/Chats" } } } };
    const cases: [string, (form: any) => void, any, any][] = [
      // [the folder it was sent with, the change, what the form then has, what the next save writes]
      ["/srv/old", (form) => form.typed.folder.set_value(""), { folder: "" }, { folder: "~/work/deckhand" }], // empty: its owner's
      ["", (form) => form.typed.folder.set_value("/srv/new"), { folder: "/srv/new" }, { folder: "/srv/new" }],
      ["", (form) => form.owner.set_value("chats"), { folder: "", for_project: "chats" }, { folder: "/Users/me/Chats", for_project: "chats" }],
      ["/srv/old", (form) => form.typed.max_cost.set_value(""), { folder: "/srv/old", max_cost: "" }, { folder: "/srv/old", max_cost: "" }],
      ["/srv/old", (form) => form.access.set_value("full"), { access: "full" }, { access: "full" }],
    ];
    for (const [folder, change, kept, written] of cases) {
      const disk: Record<string, string> = {};
      notes(disk);
      const write = answers.job_save;
      await jobs();
      const { form } = panel;
      await press("jobs-new");
      form.name.set_value("A");
      form.steps[0].text.set_value("B");
      form.typed.folder.set_value(folder);
      form.typed.max_cost.set_value("0.50");
      const answer = hold("job_save");
      await modal("FormModal", "on_submit");
      change(form);
      await answer(0, write(everything.at(-1)));
      const [path, first] = Object.entries(disk)[0];
      expect(Note.readNote(first).form).toMatchObject({ folder: folder || "~/work/deckhand", for_project: "~/work/deckhand", max_cost: "0.50", access: "read" });
      expect([form.overlay.shown, form.overlay.committed, form.overlay.dirty, form.sending]).toEqual([true, false, true, false]);
      expect(form.values()).toMatchObject({ name: "A", steps: [{ text: "B" }], ...kept });
      // the rest is an edit of the note that is there now
      answers.job_save = write;
      await modal("FormModal", "on_submit");
      expect(everything.at(-1)).toMatchObject({ type: "job_save", path, based_on: Note.noteHash(first) });
      expect([form.overlay.shown, Object.keys(disk)]).toEqual([false, [path]]);
      expect(Note.readNote(disk[path]).form).toMatchObject({ name: "A", steps: [{ text: "B" }], ...written });
    }
  });

  test("a note loaded again does not take what was typed since", async () => {
    notes({ a: "---\nid: a1\nschedule: manual\n---\n# A\n\n## Prompt\nOne\n" }).why = "the note changed on disk since you opened it";
    await jobs();
    await press("job-edit");
    panel.form.steps[0].text.set_value("Two");
    await submit();
    const answer = hold("doc_reload");
    await press("job-form-reload");
    panel.form.steps[0].text.set_value("Three");
    await answer(0, {});
    await settle();
    expect([panel.form.steps[0].text.value(), panel.form.dirty()]).toEqual(["Three", true]);
  });

  test("a step that comes back after a save without it has all of its section again, and no other's", async () => {
    const path = "~/notes/jobs/a1.md";
    const script = (name: string) => `## Script: ${name}\nWhat ${name} is for.\n\`\`\`sh\nrun-${name}\n\`\`\`\n`;
    const disk = { [path]: `---\nid: a1\nschedule: manual\n---\n# A\n\n${script("one")}\n${script("two")}` };
    notes(disk);
    const write = answers.job_save;
    await jobs();
    const { form } = panel;
    // gone while a save is on its way, and gone before it
    for (const early of [false, true]) {
      await press("job-edit");
      form.move(cx, 0, 1);
      if (early) form.remove(cx, 0);
      const answer = hold("job_save");
      await submit();
      if (early) form.name.set_value("B");
      else form.remove(cx, 0);
      await answer(0, write(everything.at(-1)));
      await settle();
      form.restore(cx);
      answers.job_save = write;
      const order = form.steps.map(({ name }: any) => name.value());
      await submit();
      expect([form.editing, disk[path].slice(disk[path].indexOf("## ")).trimEnd()]).toEqual(["", order.map(script).join("\n").trimEnd()]);
    }
  });

  test("a refusal that names a step goes to the one it was sent for, wherever that is by then", async () => {
    // the first is removed by then: the page stays where it is when that is the one it says
    for (const [said, there] of [[2, 1], [1, 2]]) {
      const { form } = await several();
      await press("job-edit");
      form.steps[2].text.set_value("Sum it up twice.");
      const keys = form.steps.map(({ key }: any) => key);
      const answer = hold("job_save");
      await submit();
      form.remove(cx, 0);
      form.choose(cx, keys[2]);
      await answer(0, new Error(`step ${said} (Prompt): it is too long`));
      await settle();
      expect([said, keys.indexOf(form.at)]).toEqual([said, there]);
    }
  });

  test("a copy of a step has its text as the note has it, not as the editor shows it", async () => {
    const path = "~/notes/jobs/a1.md";
    const disk = { [path]: "---\nid: a1\nschedule: manual\n---\n# A\n\n## Script\n```sh\nif a; then\n\tb\nfi\n```\n" };
    notes(disk);
    await jobs();
    await press("job-edit");
    await press("job-form-copy");
    expect(panel.form.steps[1].text.value()).toBe("if a; then\n b\nfi");
    await submit();
    expect(steps(disk[path])).toBe("if a; then\n\tb\nfi / if a; then\n\tb\nfi");
  });

  /**
   * One user at the steps of one note, for a while: each edit is one the form offers. What a section holds
   * that the form does not show has words of its own, so that it is told which are gone, twice or elsewhere.
   */
  async function editSteps(seed: number, ways: Record<string, number>) {
    let at = seed * 7919;
    const below = (n: number) => ((at = (Math.imul(at, 1103515245) + 12345) & 0x7fffffff), Math.floor((at / 0x80000000) * n));
    const one = <T>(list: readonly T[]): T => list[below(list.length)];
    const went = (way: string) => void (ways[way] = (ways[way] ?? 0) + 1);
    let words = 0;
    const word = (what: string) => `${what}-${++words}-`;

    const WORD: Record<string, string> = { script: one(["Script", "Script", "Check"]), prompt: "Prompt", "follow-up": "Follow-up", handoff: "Handoff" };
    /** A step as the user knows it, and the words around its command, which only the note shows. */
    type Known = { kind: string; name: string; text: string; around: string[] };
    const section = (kind: string, name = ""): string => {
      const head = `## ${WORD[kind]}${name && `: ${name}`}\n`;
      if (kind !== "script") return `${head}${one(["", "\n"])}${word("ask")}\n### More\n- ${word("item")}\n\n`;
      const command = `\`\`\`bash\n${word("run")}\n\`\`\`\n`;
      const open = one(["", `\`\`\`sh\n${word("half")}\n`]);
      const about = `${word("why")}\n`;
      return `${head}${about}${old && below(2) ? open : command}${open ? "" : `\n## Notes\n${word("mine")}\n`}\n`;
    };
    const old = below(2) === 0;
    const kinds = old ? one([["script", "prompt"], ["prompt", "script"], ["script", "prompt", "handoff"], ["handoff", "script", "prompt"], ["script"]]) : one([["script", "script"], ["script", "prompt", "follow-up"], ["prompt", "script", "script", "handoff"], ["prompt", "prompt", "script"]]);
    const front = "---\nid: a1\nschedule: manual\naccess: full\n# front-0-\n---\n# A\n\nintro-0-\n\n";
    const recent = one(["", "## Recent runs\nrecent-0-\n\n"]);
    const runsAt = old && below(4) === 0 ? below(kinds.length) : -1; // over which step an old note has its runs, -1 for under all
    const eol = one(["\n", "\n", "\r\n"]);
    const path = "~/notes/jobs/a1.md";
    const disk: Record<string, string> = { [path]: (front + kinds.map((kind, i) => (i === runsAt ? recent : "") + section(kind, old ? "" : `n${i}`)).join("") + (runsAt < 0 ? recent : "")).replaceAll("\n", eol) };
    if (old) went("old note");

    const RANK = ["script", "prompt", "follow-up", "handoff"];
    /** The steps of the note as they run, by a reading of its own; `rest`: what is in none. */
    const written = () => {
      const text = disk[path].replaceAll("\r\n", "\n");
      const found: (Known & { all: string })[] = [];
      let rest = "";
      for (const part of text.split(/^(?=## (?:Script|Check|Prompt|Follow-up|Handoff|Recent runs)\b)/m)) {
        const [, title, name = "", all] = /^## (Script|Check|Prompt|Follow-up|Handoff)(?:: (\S+))?\n([^]*)$/.exec(part) ?? [];
        if (!title) {
          rest += part;
          continue;
        }
        const kind = title === "Check" ? "script" : title.toLowerCase();
        const command = /^```.*\n([^]*?)^```/m.exec(all)?.[1] ?? "";
        const around = kind === "script" ? (all.match(/\b(?:why|mine|half)-\d+-/g) ?? []) : [];
        found.push({ kind, name, text: (kind === "script" ? command : all).trim(), around, all });
      }
      const plain = found.every(({ kind, name }, i) => !name && kind !== "follow-up" && found.findIndex((other) => other.kind === kind) === i);
      return { steps: plain ? found.sort((a, b) => RANK.indexOf(a.kind) - RANK.indexOf(b.kind)) : found, rest, text };
    };

    notes(disk);
    const write = answers.job_save;
    await jobs();
    rig.panels = []; // nothing here is about what is drawn
    const { form } = panel;
    const log: string[] = [disk[path]];
    /** What is around the command of each step there is, or was. */
    let around = new Map<string, string[]>();
    const shown = (): Known[] => form.steps.map(({ key, kind, name, text }: any) => ({ kind, name: name.value().trim(), text: text.value().trim(), around: around.get(key) ?? [] }));
    const check = (steps: Known[]) => {
      const { steps: found, rest, text } = written();
      expect({ log, steps: found.map(({ all, ...step }) => step) }).toEqual({ log, steps });
      const hidden = [...steps.flatMap((step) => step.around), "front-0-", "intro-0-", ...(recent ? ["recent-0-"] : [])];
      expect({ log, twice: hidden.filter((one) => text.split(one).length !== 2) }).toEqual({ log, twice: [] });
      expect({ log, rest: rest.replace(/\n+/g, "\n") }).toEqual({ log, rest: (front + recent).replace(/\n+/g, "\n") });
      expect({ log, mixed: eol === "\r\n" && /[^\r]\n/.test(disk[path]) }).toEqual({ log, mixed: false });
    };
    const start = async () => {
      form.edit(cx, { id: "a1" }, []);
      await settle();
      // an old note with its runs over a step cannot be listed once it is none: the core has it so too
      if (runsAt >= 0 && !form.editing) return;
      const { steps } = written();
      around = new Map(form.steps.map(({ key }: any, i: number) => [key, steps[i].around]));
      expect({ log, shown: shown() }).toEqual({ log, shown: steps.map(({ all, ...step }) => step) });
    };
    await start();

    let removedAt = 0; // how many saves there were by then
    let saves = 0;
    let sending = false;
    const edit = () => {
      const { steps } = form;
      const i = below(steps.length || 1);
      const says = (kind: string) => word(kind === "script" ? "run" : "ask");
      const ways: Record<string, () => void> = {
        add: () => {
          const kind = one(addable(steps));
          if (!kind) return;
          form.add(cx, kind);
          form.steps[form.chosen()].text.set_value(says(kind));
        },
        remove: () => steps[i] && (form.remove(cx, i), (removedAt = sending ? -1 : saves)),
        undo: () => {
          if (!form.removed || steps.length >= 12) return;
          went(sending ? "undo during a save" : removedAt < 0 ? "undo after a save" : removedAt < saves ? "undo of one gone before a save" : "undo");
          form.restore(cx);
        },
        move: () => form.move(cx, i, one([-1, 1])),
        copy: () => steps[i] && steps[i].kind !== "handoff" && steps.length < 12 && form.duplicate(cx, i),
        rename: () => steps[i]?.name.set_value(one(["", `x${++words}`, `x${++words}`])),
        type: () => steps[i]?.text.set_value(says(steps[i].kind)),
      };
      const way = one(["add", "remove", "remove", "undo", "undo", "move", "move", "copy", "rename", "type", "type"]);
      ways[way]();
      log.push(`${sending ? "  while it is saved: " : ""}${way} ${i}: ${form.steps.map(({ kind, name, text }: any) => `${kind}:${name.value()}:${text.value().split("\n")[0]}`).join(" ")}`);
    };
    for (let turn = 0; turn < 8; turn++) {
      for (let n = below(5); n > 0; n--) edit();
      if (Object.keys(Note.formErrors(form.values())).length > 0) continue;
      const [sent, before] = [shown(), written()];
      const count = everything.length;
      const answer = hold("job_save");
      form.submit(cx);
      await settle();
      const command = everything.slice(count).find(({ type }) => type === "job_save");
      if (command) {
        sending = true;
        for (let n = below(4); n > 0; n--) edit();
        const refused = below(4) === 0;
        log.push(refused ? "refused" : "saved");
        await answer(0, refused ? new Error("the disk is full") : write(command));
        await settle();
        sending = false;
        if (refused) {
          went("refused");
          expect({ log, text: written().text, sending: form.sending }).toEqual({ log, text: before.text, sending: false });
          continue;
        }
        saves++;
        went("saved");
        const names = (steps: Known[]) => steps.flatMap((step) => step.around);
        if (names(sent).join() !== names(before.steps).filter((one) => names(sent).includes(one)).join()) went("order changed");
        if (sent.some(({ text }, i) => text && sent.findIndex((other) => other.text === text) < i)) went("copy saved");
        if (before.steps.some((step) => !step.text && sent.some(({ text, around }) => text && around.join() === step.around.join()))) went("idle script written");
      }
      check(sent);
      expect({ log, released: form.steps.some(({ name, text }: any) => name.released || text.released) }).toEqual({ log, released: false });
      if (form.editing) continue;
      went("saved and closed");
      await start();
      if (!form.editing) break;
    }
    form.stop();
  }

  test("whatever is done to the steps, and however its saves are answered, a note keeps all that was not touched, once and where it was", async () => {
    const ways: Record<string, number> = {};
    for (let seed = 1; seed <= Number(process.env.JOB_FORM_SEEDS ?? 160); seed++) await editSteps(seed, ways);
    // each way was gone, and often
    for (const way of ["old note", "undo", "undo after a save", "undo during a save", "undo of one gone before a save", "idle script written", "copy saved", "order changed", "refused", "saved", "saved and closed"]) expect([way, (ways[way] ?? 0) >= 5 || ways]).toEqual([way, true]);
  }, 60_000);

  test("a draft outlives what closes the page under it", async () => {
    await open(Jobs, {}, { navigation: { left_tab: "all_jobs" } });
    await press("jobs-new");
    panel.form.name.set_value("Half a job");
    slice("navigation", { left_tab: "sessions" });
    expect(isClosed()).toBe(false);
    panel.form.overlay.close();
    expect(isClosed()).toBe(true);
  });

  // It asks before it closes, and lets the core quit or not: what it goes by is told by the form alone.
  test("the window knows of a form that is open, and whether something would be lost with it", async () => {
    const { form, path } = await editable();
    const told = () => store.getState().ui.job_form ?? null;
    expect(told()).toBe(null);
    await press("job-edit");
    expect(told()).toBe("edit");
    form.steps[0].text.set_value("Two");
    await settle();
    expect(told()).toBe("edit unsaved");
    slice("navigation", { left_tab: "sessions" });
    setUi({ jobs_open: false });
    await settle();
    expect(told()).toBe("edit unsaved"); // its page is closed, and it is kept
    setUi({ job_form: "edit unsaved, given up" }); // (the window, for a quit)
    form.steps[0].text.set_value("Two!");
    await settle();
    expect(told()).toBe("edit unsaved");
    form.steps[0].text.set_value("Two");
    setUi({ jobs_open: true });
    const answer = hold("job_save");
    await press("job-form-save");
    form.steps[0].text.set_value("One"); // (as it was: what becomes of the save is not known yet)
    await settle();
    expect(told()).toBe("edit unsaved");
    form.steps[0].text.set_value("Two");
    await answer(0, { path });
    await settle();
    expect(told()).toBe(null);

    await press("jobs-new");
    expect(told()).toBe("new");
    form.name.set_value("Half a job");
    await settle();
    expect(told()).toBe("new unsaved");
    form.name.set_value("");
    await settle();
    expect(told()).toBe("new");
    await cancel(form.overlay);
    expect(told()).toBe(null);
  });

  test("the core's job_sheet: a new job of whom it says, the edit of one, and the end of either after its own question", async () => {
    const { form } = await editable();
    let n = 0;
    const sheet = async (ask: any) => (setUi({ job_sheet: { job: "", owner: "", ...ask, n: ++n } }), settle());
    for (const [owner, has] of [["atlas", "atlas"], ["~/work/deckhand", "~/work/deckhand"], ["none", "none"]]) {
      await sheet({ open: true, owner });
      expect([form.overlay.shown, form.owner.value()]).toEqual([true, has]);
      const closed = last(named("FormModal", form.overlay)[0], "on_close");
      await sheet({ open: false });
      expect(form.overlay.shown).toBe(false);
      closed(false, cx); // (as the kit does then)
      await settle();
    }
    // (a note that cannot be read is listed without an id)
    const { items } = store.getState().jobs;
    slice("jobs", { items: [job("", "Broken"), ...items] });
    await sheet({ open: true });
    expect([form.overlay.shown, form.editing]).toEqual([true, ""]);
    await cancel(form.overlay);
    slice("jobs", { items });
    await sheet({ open: true, job: "a1" });
    expect([form.editing, panel.chosen]).toEqual(["0:a1", "0:a1"]);
    form.steps[0].text.set_value("Two");
    // a draft is in the way, also while its page is closed
    setUi({ jobs_open: false });
    slice("navigation", { left_tab: "sessions" });
    await sheet({ open: false });
    await discard(false);
    expect([form.editing, form.steps[0].text.value()]).toEqual(["0:a1", "Two"]);
    await sheet({ open: false });
    await discard(true);
    expect(form.editing).toBe("");
    // what was asked before is not asked again by a change of something else
    slice("jobs", { unread: 0 });
    await settle();
    expect(form.is_open()).toBe(false);
  });

  test("the core's own way to a new job opens the form once", async () => {
    await open(Jobs, {}, { navigation: { focus_widget: "jobs", focus_target: "new", left_tab: "jobs" } });
    expect(panel.form.overlay.shown).toBe(true);
    panel.form.overlay.shown = false;
    slice("jobs", { unread: 0 });
    expect(panel.form.overlay.shown).toBe(false);
  });

  test("each time the core asks for a new job there is a form, also after one was left", async () => {
    const core = desk();
    await jobs({}, {});
    const { overlay } = panel.form;
    for (const leave of [
      () => cancel(overlay),
      async () => {
        const close = last(named("FormModal", overlay)[0], "on_close");
        overlay.commit();
        close(true, cx);
        return settle();
      },
    ]) {
      await core({ type: "set_focus", widget: "jobs:new" });
      expect(overlay.shown).toBe(true);
      sent.length = 0;
      await leave();
      expect([overlay.shown, sent, isClosed()]).toEqual([false, [{ type: "set_focus", widget: "" }], false]);
      slice("jobs", { unread: 0 });
      expect(overlay.shown).toBe(false);
    }
    // a form the user opened has no focus of the core's to give back
    await press("jobs-new");
    sent.length = 0;
    await cancel(overlay);
    expect(sent).toEqual([]);
  });
});

describe("a job's note", () => {
  test("its hash is the core's: FNV-1a over its bytes", () => {
    // the published values of the 64-bit FNV-1a
    expect(["", "a", "foobar"].map(Note.noteHash)).toEqual(["cbf29ce484222325", "af63dc4c8601ec8c", "85944171f73967e8"]);
    expect(Note.noteHash("é")).not.toBe(Note.noteHash("e"));
  });

  test("the form changes the lines of what it changed, and leaves the rest", () => {
    const notes = ["---\nid: x\nmodel: 'a/b' # why\ntouches: [src, \"a b\"]\n---\n\n# X\n\nWords.\n\n## Prompt\nGo.\n\n## Recent runs\n- one\n", "---\r\nid: y\r\n---\r\n# Y\r\n\r\n## Prompt\r\nWrite it.\r\n", "---\nid: z\n---\n"];
    const other = { name: "Another: name", schedule: "at 2027-01-31 09:00", model: "p/m", touches: "src, docs", timeout: "20m", enabled: "false", hours: "07-22", for_project: "atlas" };
    for (const text of notes) {
      const { form } = Note.readNote(text);
      expect(Note.writeNote(text, form)).toBe(text);
      const written = Note.writeNote(text, { ...form, ...other });
      expect(Note.readNote(written).form).toEqual({ ...form, ...other });
      expect(written.includes("\r\n")).toBe(text.includes("\r\n"));
      expect([written.includes(text.match(/id: \w/)![0]), written.includes("- one")]).toEqual([true, text.includes("- one")]);
    }
  });

  test("schedules, as the core takes them", () => {
    const good = ["manual", "every 1m", "every 90s", "every 2h", "every 1d", "at 2028-02-29 09:00", "0 7 * * 1-5", "*/15 * * * *", "0,30 8-18/2 1 1,6 7"];
    const bad = ["", "every 59s", "every", "every 2w", "at 2027-02-29 09:00", "at 2027-01-01", "at 2027-01-01 24:00", "* * * *", "60 * * * *", "0 24 * * *", "0 0 0 * *", "0 0 * 13 *", "0 0 * * 8", "5-1 * * * *", "*/0 * * * *", "a * * * *"];
    expect(good.filter((one) => Note.scheduleError(one))).toEqual([]);
    expect(bad.filter((one) => !Note.scheduleError(one))).toEqual([]);
  });

  test("what a form may hold", () => {
    const form = { ...Note.BLANK, name: "A", steps: [Note.newStep("prompt", "B")] };
    expect(Note.formErrors(form)).toEqual({});
    for (const [key, value] of Object.entries({ model: "a/b:high", handoff_model: "a/b/c", hours: "07-22", max_sessions: "20", script_timeout: "5m" })) expect(Note.formErrors({ ...form, [key]: value })).toEqual({});
    const bad: any = { model: "opus", handoff_model: "-a/b", hours: "7-24", max_sessions: "21", script_timeout: "5", name: " ", steps: [Note.newStep("prompt", "x\n## Script\ny")], schedule: "soon", timeout: "20", max_turns: "0", max_cost: "-1", folder: "work" };
    for (const [key, value] of Object.entries(bad)) expect(Object.keys(Note.formErrors({ ...form, [key]: value }))).toEqual([key]);
  });
});
