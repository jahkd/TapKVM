import { validateForm } from './pure.js'

/** Form controls as plain records for pure.js formValues, firstFocusable and validateForm. */
export function fieldList(els) {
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
export function controls(form) {
  return [...form.elements].filter((el) => ["INPUT", "SELECT", "TEXTAREA"].includes(el.tagName));
}

/** Where a field's error goes: `<id>-err`, or `<form id>-<name>-err` for a field with only a name. */
export function errId(el) {
  return `${el.id || `${el.form?.id || "f"}-${el.name}`}-err`;
}

export function clearFieldError(el) {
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
export function showFieldErrors(els, errs) {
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
export function checkForm(form) {
  const els = controls(form);
  const errs = validateForm(fieldList(els));
  showFieldErrors(els, errs);
  return errs.length === 0;
}

/** One error under the field named `name` in `form` (a check the attributes can't express). */
export function fieldError(form, name, message) {
  const els = controls(form);
  const index = els.findIndex((el) => el.name === name || el.id === name);
  if (index < 0) return false;
  showFieldErrors(els, [{ index, message }]);
  return true;
}

/**
 * A server error that names a setting ("kvm.jiggle_secs: …") goes under the
 * field marked data-setting="kvm.jiggle_secs" when the form has one.
 */
export function formError(form, err) {
  // "key: …", or "key1 and key2: …" for a rule two settings share.
  const m = /^([a-z0-9_]+\.[a-z0-9_.]+(?: and [a-z0-9_]+\.[a-z0-9_.]+)*): (.+)$/s.exec(String(err?.message || ""));
  const keys = m ? m[1].split(" and ") : [];
  const el = [...form.querySelectorAll("[data-setting]")].find((x) => keys.includes(x.dataset.setting));
  if (!el) return false;
  return fieldError(form, el.name || el.id, m[2]);
}

