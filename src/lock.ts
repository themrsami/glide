/** Asking for the password of a protected file. */
import { invoke } from "@tauri-apps/api/core";
import { base, button, el } from "./jobs";

/** The path of the protected file, if that is why something failed. */
export const lockedFile = (e: unknown) => String(e).split("LOCKED|")[1] as string | undefined;

/** A field with its button, for a dialog or the middle of the viewer. */
export function passwordForm(path: string, done: () => void, cancel?: () => void, test = (password: string): Promise<unknown> => invoke("unlock", { path, password })) {
  const box = el("div", "lockform");
  const l = el("label", "", "Password");
  const w = el("span", "pickrow");
  const i = el("input") as HTMLInputElement;
  i.type = "password";
  i.autocomplete = "off";
  i.spellcheck = false;
  const show = button("Show", "btn", () => {
    i.type = i.type === "password" ? "text" : "password";
    show.textContent = i.type === "password" ? "Show" : "Hide";
    i.focus();
  });
  w.append(i, show);
  l.append(w);
  const note = el("p", "dim", "Glide forgets it when you close its windows.");
  note.setAttribute("role", "status");
  const ok = button("Open", "btn primary", async () => {
    if (!i.value || ok.disabled) return;
    ok.disabled = true;
    note.textContent = "Checking";
    note.classList.remove("bad");
    try {
      await test(i.value);
      done();
    } catch (e) {
      note.textContent = String(e);
      note.classList.add("bad");
      ok.disabled = false;
      i.select();
    }
  });
  // Letters and arrows belong to the field, not to the shortcuts behind it.
  box.onkeydown = (e) => {
    if (e.key === "Escape") return;
    e.stopPropagation();
    if (e.key === "Enter" && e.target === i) ok.click();
  };
  const row = el("div", "row");
  if (cancel) row.append(button("Cancel", "btn", cancel));
  row.append(ok);
  box.append(el("h2", "cut", base(path)), el("p", "", "This file is protected by a password."), l, note, row);
  return { box, field: i };
}
/** Shows the form where the contents would be, and starts over once it is open. */
export function lockedStage(host: HTMLElement, path: string, focus: boolean) {
  const f = passwordForm(path, () => host.dispatchEvent(new CustomEvent("again", { bubbles: true })));
  host.replaceChildren(f.box);
  if (focus) f.field.focus();
}
