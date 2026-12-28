// Reports what really happened on the page. `n` puts late messages in order.
const state = { n: 0 };
function save(change) {
  Object.assign(state, change);
  state.n += 1;
  fetch("state", { method: "POST", body: JSON.stringify(state), keepalive: true });
}
const $ = (selector, root = document) => root.querySelector(selector);
function add(parent, tag, text, options = {}) {
  const el = document.createElement(tag);
  if (text) el.textContent = text;
  for (const [name, value] of Object.entries(options))
    if (name.startsWith("on")) el.addEventListener(name.slice(2), value);
    else el.setAttribute(name, value);
  parent.append(el);
  return el;
}
/** A list that opens below a button, as most web apps have. */
function picker(button, options, pick) {
  button.setAttribute("aria-haspopup", "listbox");
  button.addEventListener("click", () => {
    const open = button.nextElementSibling;
    if (open?.getAttribute("role") === "listbox") return open.remove();
    const list = document.createElement("div");
    list.setAttribute("role", "listbox");
    for (const option of options)
      add(list, "div", option, {
        role: "option",
        tabindex: "0",
        onclick: () => {
          list.remove();
          button.textContent = option;
          pick(option);
        },
      });
    button.after(list);
  });
}
addEventListener("DOMContentLoaded", () => save({ page: document.title }));
