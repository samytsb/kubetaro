// Keeps what is being typed.
//
// The program draws the text of a field again after each key, and a drawing reaches the page a
// frame or more after it was made. By then somebody may have typed more: the older text would take
// the place of the newer one, and letters would be lost.
//
// So the page counts the changes of its fields, and each drawing says how many of them the program
// had read (`#typed`, see ui/typed.rs). A text drawn before the last change of its field is left
// out: the program has not read that change yet, and draws again once it has.
(() => {
  const PAUSE = 2000; // ms without a change: the two counts start again from the same number
  const read = () => Number(document.getElementById("typed")?.dataset.count ?? 0);
  const lastChange = new WeakMap(); // a field, and the number of its last change
  let changes = 0;
  let at = -PAUSE;

  window.addEventListener("input", (event) => {
    if (event.timeStamp - at >= PAUSE) changes = read();
    at = event.timeStamp;
    changes += 1;
    lastChange.set(event.target, changes);
  }, true);

  for (const { prototype } of [HTMLInputElement, HTMLTextAreaElement]) {
    const own = Object.getOwnPropertyDescriptor(prototype, "value");
    Object.defineProperty(prototype, "value", {
      ...own,
      set(text) {
        if (!lastChange.has(this)) {
          own.set.call(this, text);
          return;
        }
        // The count is somewhere in the same drawing: it is read once the drawing is done.
        queueMicrotask(() => {
          if (read() >= lastChange.get(this) && own.get.call(this) !== text) {
            own.set.call(this, text);
          }
        });
      },
    });
  }
})();
