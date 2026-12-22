// TapKVM page components, shared by the admin page (index.html + app.js) and
// the hotspot setup page (setup.html + setup.js): toasts, the page's own
// dialogs, inline field errors and the one submit path for forms (item 16
// F15, F16). Loaded after pure.js (esc, formValues, validateForm,
// firstFocusable, riskConfirmEnabled); no state of either page in here.
// The browser's own alert/confirm/prompt and validation bubbles are never
// used: forms are `novalidate` and checked by pure.js validateForm.
"use strict";

const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];

/** A short note at the bottom of the page; errors stay longer and are announced as alerts. */
function toast(msg, err = false) {
  // The same note again (several parts of a page can fail for one reason) takes the place of the first.
  $$("#toasts .toast").filter((o) => o.textContent === String(msg)).forEach((o) => o.remove());
  const t = document.createElement("div");
  t.className = "toast" + (err ? " err" : "");
  t.setAttribute("role", err ? "alert" : "status");
  t.textContent = msg;
  // One fixed box holds them, so a later note does not cover an earlier one.
  let box = $("#toasts");
  if (!box) {
    box = document.createElement("div");
    box.id = "toasts";
    document.body.appendChild(box);
  }
  box.appendChild(t);
  setTimeout(() => t.remove(), err ? 7000 : 3500);
}

function dialog(html) {
  $("#dlg-body").innerHTML = html;
  if (!$("#dlg").open) $("#dlg").showModal();
}
$("#dlg-close")?.addEventListener("click", () => $("#dlg").close());

// A "Show" box (data-show="id1 id2") shows the password fields it names as
// text while ticked (item 16 F4); in the page and in dialogs alike.
document.addEventListener("change", (e) => {
  const box = e.target.closest?.("[data-show]");
  if (!box) return;
  for (const id of box.dataset.show.split(" ")) {
    const el = document.getElementById(id);
    if (el) el.type = box.checked ? "text" : "password";
  }
});

/**
 * Ask for a yes/no in the page's own dialog (the browser's built-in dialogs are never
 * used). `danger` makes the action red and puts the focus on Cancel; `check`
 * keeps the action disabled until "I understand" is ticked, for the steps that
 * are hard to undo. Resolves true only when the action button was pressed.
 * `option` offers one box that may stay empty; the answer is then `{option: ticked}`.
 */
function confirmDialog(message, { title = "Are you sure?", action = "Continue", danger = false, check = false, checkLabel = "I understand", option = "" } = {}) {
  const d = $("#confirm"), ok = $("#confirm-ok"), box = $("#confirm-check");
  $("#confirm-title").textContent = title;
  $("#confirm-msg").textContent = message;
  ok.textContent = action;
  ok.className = `btn ${danger ? "btn-destructive" : "btn-primary"}`;
  $("#confirm-check-row").classList.toggle("hidden", !check && !option);
  $("#confirm-check-text").textContent = option || checkLabel;
  box.checked = false;
  ok.disabled = check && !riskConfirmEnabled(false);
  box.onchange = () => { ok.disabled = check && !riskConfirmEnabled(box.checked); };
  d.returnValue = "";
  d.showModal();
  (danger ? $("#confirm-cancel") : ok).focus();
  return new Promise((resolve) => d.addEventListener("close", () => resolve(d.returnValue === "ok" && (option ? { option: box.checked } : true)), { once: true }));
}

/** Form controls as plain records for pure.js formValues, firstFocusable and validateForm. */
function fieldList(els) {
  const attr = (el, a) => el.getAttribute(a) ?? undefined;
  return [...els].map((el) => ({
    id: el.id, name: el.name, type: el.type, value: el.value, checked: el.checked, disabled: el.disabled,
    hidden: el.hidden || el.closest("[hidden], .hidden") !== null || (el.type !== "hidden" && el.getClientRects().length === 0),
    readOnly: el.readOnly, noValue: "noValue" in el.dataset,
    selected: el.type === "select-multiple" ? [...el.selectedOptions].map((o) => o.value) : undefined,
    required: el.required, min: attr(el, "min"), max: attr(el, "max"), step: attr(el, "step"),
    minlength: attr(el, "minlength"), maxlength: attr(el, "maxlength"), pattern: attr(el, "pattern"),
    maxbytes: el.dataset.maxbytes, hint: el.dataset.rule, check: el.dataset.check,
  }));
}

/** The fields of a form a person fills in. */
function controls(form) {
  return [...form.elements].filter((el) => ["INPUT", "SELECT", "TEXTAREA"].includes(el.tagName));
}

/** Where a field's error goes: `<id>-err`, or `<form id>-<name>-err` for a field with only a name. */
function errId(el) {
  return `${el.id || `${el.form?.id || "f"}-${el.name}`}-err`;
}

function clearFieldError(el) {
  if (!el || el.getAttribute("aria-invalid") !== "true") return;
  el.removeAttribute("aria-invalid");
  const id = errId(el);
  document.getElementById(id)?.remove();
  const rest = (el.getAttribute("aria-describedby") || "").split(" ").filter((x) => x && x !== id);
  if (rest.length) el.setAttribute("aria-describedby", rest.join(" "));
  else el.removeAttribute("aria-describedby");
}

/**
 * Show each `{index, message}` (pure.js validateForm) under its field in
 * `els`: a red line with role="alert", the field marked aria-invalid and
 * described by the line. The first bad field gets the focus.
 */
function showFieldErrors(els, errs) {
  els.forEach(clearFieldError);
  errs.forEach((e, n) => {
    const el = els[e.index];
    if (!el) return;
    const id = errId(el);
    const p = document.createElement("p");
    p.id = id;
    p.className = "field-err";
    p.setAttribute("role", "alert");
    p.textContent = e.message;
    // After the field, or after the label that wraps it (checkboxes, inline fields).
    const wrap = el.closest("label");
    (wrap && wrap.contains(el) ? wrap : el).insertAdjacentElement("afterend", p);
    el.setAttribute("aria-invalid", "true");
    el.setAttribute("aria-describedby", [el.getAttribute("aria-describedby"), id].filter(Boolean).join(" "));
    if (n === 0) {
      el.focus();
      el.scrollIntoView({ block: "center", behavior: "smooth" });
    }
  });
}

/** Check `form` with pure.js validateForm; show what is wrong and say whether it may be sent. */
function checkForm(form) {
  const els = controls(form);
  const errs = validateForm(fieldList(els));
  showFieldErrors(els, errs);
  return errs.length === 0;
}

/** One error under the field named `name` in `form` (a check the attributes can't express). */
function fieldError(form, name, message) {
  const els = controls(form);
  const index = els.findIndex((el) => el.name === name || el.id === name);
  if (index < 0) return false;
  showFieldErrors(els, [{ index, message }]);
  return true;
}

/**
 * A server error that names a setting ("kvm.jiggle_secs: …") goes under the
 * field marked data-key="kvm.jiggle_secs" when the form has one.
 */
function formError(form, err) {
  // "key: …", or "key1 and key2: …" for a rule two settings share.
  const m = /^([a-z0-9_]+\.[a-z0-9_.]+(?: and [a-z0-9_]+\.[a-z0-9_.]+)*): (.+)$/s.exec(String(err?.message || ""));
  const keys = m ? m[1].split(" and ") : [];
  const el = [...form.querySelectorAll("[data-key]")].find((x) => keys.includes(x.dataset.key));
  if (!el) return false;
  return fieldError(form, el.name || el.id, m[2]);
}

/**
 * The one submit path of a form (item 16 F15): no browser bubbles
 * (novalidate), the fields checked first, errors inline, an error a
 * field can carry put under it and the rest shown as a toast.
 */
function bindForm(sel, handler) {
  const form = typeof sel === "string" ? $(sel) : sel;
  form.noValidate = true;
  const clear = (e) => clearFieldError(e.target);
  form.addEventListener("input", clear);
  form.addEventListener("change", clear);
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    if (!checkForm(form)) return;
    try {
      await handler(e, form);
    } catch (err) {
      if (signedOut(err) || err.message === "cancelled") return;
      if (!formError(form, err)) toast(err.message, true);
    }
  });
  return form;
}

/**
 * Ask a question in the dialog; resolves with the form values (pure.js
 * formValues: radios by the checked one, partners left out) or rejects on
 * close. The fields are checked first, with the errors under them;
 * `check(values)` may add one more ({name, message} or null), e.g. two
 * passwords that differ.
 */
function ask(html, submitLabel = "OK", { check } = {}) {
  return new Promise((resolve, reject) => {
    dialog(`<form id="ask-form" novalidate>${html}<div class="row mt-4 justify-end"><button class="btn btn-primary" type="submit">${esc(submitLabel)}</button></div></form>`);
    const form = $("#ask-form");
    const done = () => { $("#dlg").removeEventListener("close", cancel); };
    const cancel = () => { done(); reject(new Error("cancelled")); };
    $("#dlg").addEventListener("close", cancel);
    const clear = (e) => clearFieldError(e.target);
    form.addEventListener("input", clear);
    form.addEventListener("change", clear);
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      if (!checkForm(form)) return;
      const vals = formValues(fieldList($$("#ask-form [name]")));
      const bad = check && check(vals);
      if (bad) { fieldError(form, bad.name, bad.message); return; }
      done();
      $("#dlg").close();
      resolve(vals);
    });
    const all = $$("#ask-form input, #ask-form textarea, #ask-form select");
    const i = firstFocusable(fieldList(all));
    if (i >= 0) all[i].focus();
  });
}
