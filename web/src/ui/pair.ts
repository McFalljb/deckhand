// Pairing: the 8-character code Deckhand shows at the Mac (Settings › Machines › Pair a browser…)
// and a name for this browser. The core answers with an HttpOnly cookie this page never sees.

import tile from "../../../assets/icon/deckhand.svg";
import { defaultBrowserName, pair } from "../api.ts";
import { cx, FIELD, TAP } from "./kit.tsx";
import { h, storageGet, storageSet } from "./dom.ts";

const CODE_LEN = 8;

export function pairScreen(onPaired: () => void): HTMLElement {
  const code = h("input", {
    class: cx(FIELD, "font-mono uppercase tracking-[0.2em]"),
    type: "text",
    inputMode: "text",
    autocomplete: "one-time-code",
    autocapitalize: "characters",
    spellcheck: false,
    maxLength: CODE_LEN + 2,
    placeholder: "XXXX-XXXX",
    "aria-label": "Pairing code",
  });
  const name = h("input", {
    class: FIELD,
    type: "text",
    maxLength: 64,
    autocomplete: "off",
    "aria-label": "Name for this browser",
  });
  name.value = storageGet("deckhand.browserName") ?? defaultBrowserName();
  const msg = h("p", { class: "min-h-12 text-md text-secondary", role: "status" });
  const submit = h("button", { class: cx(TAP, "rounded-md bg-accent-primary px-4 font-semibold text-on-accent disabled:opacity-50"), type: "submit" }, "Pair");

  const clean = (s: string) => s.toUpperCase().replace(/[^0-9A-Z]/g, "");
  code.addEventListener("input", () => {
    const c = clean(code.value);
    if (c !== code.value) code.value = c;
    msg.textContent = "";
  });

  const form = h(
    "form",
    {
      class: "m-auto flex w-full max-w-sm flex-col gap-4 p-6",
      on: {
        submit: async (e: Event) => {
          e.preventDefault();
          const c = clean(code.value);
          const n = name.value.trim() || defaultBrowserName();
          if (c.length !== CODE_LEN) {
            msg.textContent = `The code has ${CODE_LEN} characters.`;
            return;
          }
          submit.disabled = true;
          msg.textContent = "Pairing…";
          const r = await pair(c, n);
          submit.disabled = false;
          if (r === "ok") {
            storageSet("deckhand.browserName", n);
            onPaired();
            return;
          }
          msg.textContent =
            r === "refused"
              ? "That code did not work. Codes last 2 minutes and work once: make a new one at the Mac."
              : r === "nostorage"
                ? "This browser does not keep site data here (a private window?), so it cannot stay paired. Revoke it at the Mac and use a normal window."
                : "Deckhand did not answer. Is web access still on at the Mac?";
        },
      },
    },
    h("h1", { class: "flex items-center gap-3 text-xl font-semibold" }, h("img", { src: tile, width: 64, height: 64, alt: "" }), "Deckhand"),
    h("p", { class: "text-md text-secondary" }, "At the Mac, open Settings › Machines › Pair a browser…, then type the code it shows."),
    h("label", { class: "flex flex-col gap-1 text-sm text-secondary" }, "Code", code),
    h("label", { class: "flex flex-col gap-1 text-sm text-secondary" }, "This browser's name", name),
    submit,
    msg,
  );
  window.setTimeout(() => code.focus(), 0);
  return form;
}
