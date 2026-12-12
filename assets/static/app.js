// Progressive enhancement only: every page works without this file.
"use strict";

// Notifications: subscribe this browser with cockpit-loco's VAPID key, then tell the server with a plain form.
function b64(buffer) {
  return btoa(String.fromCharCode(...new Uint8Array(buffer))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
function key(base64url) {
  const raw = atob(base64url.replace(/-/g, "+").replace(/_/g, "/"));
  return Uint8Array.from(raw, (c) => c.charCodeAt(0));
}
function post(action, fields) {
  const form = document.createElement("form");
  form.method = "post";
  form.action = action;
  for (const [name, value] of Object.entries({ ...fields, back: location.pathname })) {
    const input = document.createElement("input");
    input.type = "hidden";
    input.name = name;
    input.value = value;
    form.append(input);
  }
  document.body.append(form);
  form.submit();
}
// Offline: the service worker keeps the pages seen; a tick or a check-in made without network waits in the
// outbox (localStorage) and is sent, in order, when the network is back.
const OUTBOX = "cockpit-loco.outbox";
const QUEUED = ["/completions", "/checkins"];
const outbox = {
  read: () => JSON.parse(localStorage.getItem(OUTBOX) || "[]"),
  write: (items) => localStorage.setItem(OUTBOX, JSON.stringify(items)),
};
async function replay() {
  let items = outbox.read();
  if (!items.length || !navigator.onLine) return;
  while (items.length) {
    const [first] = items;
    try {
      const response = await fetch(first.action, {
        method: "POST",
        body: new URLSearchParams(first.fields),
        credentials: "same-origin",
        redirect: "manual",
      });
      if (response.status >= 400 && response.type !== "opaqueredirect") break;
    } catch {
      return;
    }
    items = items.slice(1);
    outbox.write(items);
  }
  location.reload();
}
document.addEventListener("submit", (event) => {
  const form = event.target;
  const action = new URL(form.action, location.href).pathname;
  if (navigator.onLine || !QUEUED.includes(action)) return;
  event.preventDefault();
  outbox.write([...outbox.read(), { action, fields: Object.fromEntries(new FormData(form)) }]);
  form.closest("li")?.classList.add("queued");
});
window.addEventListener("online", replay);

// « + »: /#nouvelle opens the new-todo fields; the toast after a write leaves after 10 s, as in the TS cockpit.
function openTarget() {
  const target = location.hash && document.getElementById(location.hash.slice(1));
  if (target instanceof HTMLDetailsElement) {
    target.open = true;
    target.querySelector("input:not([type=hidden])")?.focus();
  }
}
window.addEventListener("hashchange", openTarget);

document.addEventListener("DOMContentLoaded", () => {
  openTarget();
  const toast = document.querySelector("#toasts .toast");
  if (toast) setTimeout(() => toast.remove(), 10000);
  if ("serviceWorker" in navigator) navigator.serviceWorker.register("/sw.js").catch(() => {});
  replay();
  const box = document.querySelector("[data-vapid]");
  if (!box || !("serviceWorker" in navigator) || !("PushManager" in window)) return;
  box.hidden = false;
  box.querySelector("[data-push=on]")?.addEventListener("click", async () => {
    const registration = await navigator.serviceWorker.register("/sw.js");
    const sub = await registration.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key(box.dataset.vapid) });
    post("/push/subscriptions", { endpoint: sub.endpoint, p256dh: b64(sub.getKey("p256dh")), auth: b64(sub.getKey("auth")) });
  });
  box.querySelector("[data-push=off]")?.addEventListener("click", async () => {
    const registration = await navigator.serviceWorker.getRegistration("/");
    const sub = await registration?.pushManager.getSubscription();
    if (!sub) return;
    await sub.unsubscribe();
    post("/push/subscriptions/delete", { endpoint: sub.endpoint });
  });
});
