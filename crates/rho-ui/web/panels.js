// The page's half of a custom panel, which `src/right_panel/panel/web.rs` runs
// as the body of a function that returns `Panel`. A panel is an HTML element
// over the canvas, drawn by nsh's own player, whose files the server has at
// `/nsh/` and the page asks for once a panel first opens. Where something of
// the canvas lies over the panel, its element has a hole.

// nsh never gives a player's memory back, so the next panel takes a closed
// one's player, and the element that is in.
const idle = [];

// GPUI's resize handle reaches this far into the panel, in CSS pixels: there
// the mouse is the canvas's.
const EDGE = 4;
const open = new Set();
// The corners are round, too little to see: Chromium 161 leaves out what the
// canvas shows above a square one.
document.head.append(Object.assign(document.createElement("style"), {
  textContent: `
    .rho-panel { position: fixed; visibility: hidden; overflow: hidden; z-index: 1; contain: strict; border-radius: .01px; }
    .rho-panel.through, .rho-panel.through * { pointer-events: none !important; }
    .rho-over { position: absolute; pointer-events: none; z-index: 2147483647; }`,
}));
document.addEventListener("pointermove", (event) => {
  // A button held since it went down on the canvas stays the canvas's.
  if (event.pointerType !== "mouse" || event.buttons) return;
  for (const panel of open) {
    const from = event.clientX - panel.left;
    panel.atEdge = from >= 0 && from < EDGE;
    panel.pass();
  }
}, true);

// A shortcut the panel has no use for is Rho UI's, whose keyboard is the
// canvas's hidden textarea. After a press on text, or once the panel with the
// keyboard is gone, the page's body has it.
const EDITING = /^([acvxyz]|Arrow.*|Backspace|Delete|Home|End)$/i;
const MODIFIER = /^(Alt|AltGraph|Control|Meta|Shift)$/;
document.addEventListener("keydown", (event) => {
  if (!(event.ctrlKey || event.metaKey) || event.defaultPrevented || EDITING.test(event.key)) return;
  if (event.target !== document.body && ![...open].some(({ element }) => element.contains(event.target))) return;
  const copy = new KeyboardEvent("keydown", event);
  document.querySelector("body > textarea")?.dispatchEvent(copy);
  if (copy.defaultPrevented) event.preventDefault();
});

/** Ends the panels whose engine crashed, if any: one that did runs no more. */
const ended = (error) => {
  const over = [...open].filter((panel) => panel.running?.trapped);
  for (const panel of over) panel.crashed(error);
  return over.length > 0;
};
// It says so to nsh, to the window or to `run`, by what called it.
for (const type of ["error", "unhandledrejection"]) addEventListener(type, (event) => ended(event.error ?? event.reason));

/**
 * Does `call` for Rho UI, whose own code must not see it throw: that would
 * leave its state borrowed. The window hears the error instead.
 */
const apart = (call) => {
  try { call(); } catch (error) { setTimeout(() => { throw error; }); }
};

/** Stops what `engine` runs, and hears it no more. */
const quiet = (engine) => {
  Object.assign(engine, { ask: () => {}, say: () => {} });
  if (engine.ran) engine.player.then((player) => player.stop()).catch(() => {});
};

const canvasTop = () => document.querySelector("body > canvas")?.getBoundingClientRect().top ?? 0;

// Which way Tab goes, for a panel that it reaches.
let back = false;
document.addEventListener("keydown", (event) => { if (event.key === "Tab") back = event.shiftKey; }, true);
const STOPS = '[tabindex="0"], input, textarea, select, button';

// The page's own fonts are only in the canvas, from the same files.
const FONTS = {
  "Noto Sans": [[400, "NotoSans-Regular"], [500, "NotoSans-Medium"], [700, "NotoSans-Bold"]],
  "JetBrainsMono Nerd Font": [[400, "JetBrainsMonoNerdFont-Regular"], [700, "JetBrainsMonoNerdFont-Bold"]],
};
const loads = {};
const fonts = (family) => loads[family] ??= Promise.all((FONTS[family] ?? []).map(async ([weight, name]) => {
  const face = new FontFace(family, `url(/fonts/${name}.ttf)`, { weight });
  document.fonts.add(face);
  // Without it the browser's own font shows.
  await face.load().catch(() => document.fonts.delete(face));
}));

// An on-screen keyboard moves the canvas alone: `fit` in `index.html`.
const follow = () => { for (const panel of open) if (panel.placed) panel.place(...panel.placed); };
for (const moved of [visualViewport, window]) for (const how of ["resize", "scroll"]) moved?.addEventListener(how, follow);

// What the browser allows only within the press that asks for it.
const inPress = {
  // In a new tab that has no hold on this one: `index.html` sees to that.
  open: async (url) => { window.open(url); },
  copy: (text) => navigator.clipboard.writeText(text),
};

/** A new panel's element. */
function box() {
  const element = Object.assign(document.createElement("div"), { className: "rho-panel" });
  // nsh's controls don't take the focus: not from the canvas's textarea, nor
  // from one another, which would keep its ring. A field ends its editing
  // itself, and a dialog keeps the focus in it.
  element.addEventListener("pointerdown", ({ target }) => {
    const focused = document.activeElement;
    if (focused?.contains(target)) return;
    if (!focused?.closest(".rho-panel :is(.nsh-field, [role=dialog], [role=alertdialog])")) focused?.blur();
  }, true);
  // An on-screen keyboard makes the panel lower, over the field it came for.
  let high = 0;
  new ResizeObserver(([{ contentRect: { height } }]) => {
    const lower = height < high;
    high = height;
    // Once nsh has laid out, which hears of it after this.
    if (lower) requestAnimationFrame(() => {
      const focused = document.activeElement;
      if (element.contains(focused)) focused.scrollIntoView({ block: "nearest" });
    });
  }).observe(element);
  // Before a control hears it, which may ask Rho UI for something.
  element.addEventListener("keydown", (event) => element.used(event), true);
  return element;
}

class Panel {
  /**
   * `ask(name, json, resolve, reject)` answers the code's `host.call`s and
   * `say(why, ended)` hears an error, which may be the end of the code. Tab
   * out of the panel calls `leave(back)`, `pressed(x, y, again)` says where on
   * the canvas a press in it would have been, and whether it is the second of a
   * double click, and `taken()` says that a press or
   * a script gave the keyboard to something in it.
   */
  constructor(ask, say, leave, taken, pressed) {
    this.say = say;
    const kept = idle.pop();
    this.element = kept?.element ?? box();
    this.over = document.createElement("div");
    this.engine = kept?.engine ?? { player: null };
    // What the player it has now calls.
    Object.assign(this.engine, { ask, say });
    document.body.append(this.element);
    this.element.append(this.over);
    // Tab lands on these after the panel's last control and before its first.
    this.ends = [true, false].map((back) => {
      const end = document.createElement("div");
      end.tabIndex = 0;
      end.onfocus = () => leave(back);
      return end;
    });
    this.element.prepend(this.ends[0]);
    this.element.append(this.ends[1]);
    this.element.onfocusin = ({ target }) => { if (!this.ends.includes(target)) taken(); };
    let last = { x: 0, y: 0, at: -Infinity };
    this.element.onpointerdown = ({ clientX: x, clientY: y, timeStamp: at, pointerType }) => {
      const near = pointerType === "touch" ? 24 : 5;
      pressed(x, y - canvasTop(), at - last.at < 500 && Math.hypot(x - last.x, y - last.y) < near);
      last = { x, y, at };
      // A menu that this closed gave the keyboard back to what had it.
      taken();
    };
    // The canvas hears no key. One held down belongs to the first.
    this.element.used = ({ key, repeat }) => {
      if (!repeat && !MODIFIER.test(key)) ask("used", "null", () => {}, () => {});
    };
    this.leave = leave;
    open.add(this);
  }

  /** Runs `entry`, a module that may import `modules`, `[name, code]` each. */
  async run(entry, modules, look) {
    const code = this.code = {};
    this.look = look;
    // What is sent from now on is for this code.
    this.running = null;
    this.waiting = [];
    const url = (text) => URL.createObjectURL(new Blob([text], { type: "text/javascript" }));
    const imports = Object.fromEntries(modules.map(([name, text]) => [name, url(text)]));
    const start = url(entry);
    try {
      const player = await (this.engine.player ??= this.make().catch((error) => {
        // The next try loads it again.
        this.engine.player = null;
        throw error;
      }));
      if (this.code !== code) return;
      // The player adds its own element as it is made.
      this.element.append(this.ends[1]);
      // It takes the place of what ran at once, and nsh keeps what it is sent
      // until it has started.
      const started = player.runModule(start, { appId: "rho-ui", capabilities: '{"host":["*"]}', imports });
      this.engine.ran = true;
      this.running = player;
      this.wear(this.look);
      for (const [event, data] of this.waiting) player.hostEvent(event, data);
      await started;
    } catch (error) {
      if (this.code !== code) return;
      if (this.running?.trapped) this.crashed(error);
      else this.say(String(error?.message ?? error), true);
    } finally {
      for (const made of [start, ...Object.values(imports)]) URL.revokeObjectURL(made);
    }
  }

  /** Ends the code. The next to run gets a new engine. */
  crashed(error) {
    this.code = this.running = null;
    const { ask, say } = this.engine;
    quiet(this.engine);
    this.engine = { player: null, ask, say };
    // Without what the player had in it.
    this.element.replaceChildren(this.ends[0], this.over, this.ends[1]);
    this.say(`The panel crashed: ${error?.message ?? error}`, true);
  }

  async make() {
    const { engine, look } = this;
    const [{ createPlayer }] = await Promise.all([import(`${location.origin}/nsh/nsh.js`), fonts(look.font)]);
    return createPlayer(this.element, {
      wasm: "/nsh/nsh.wasm", embedded: true, history: false, overlay: false, dark: look.dark, uiScale: look.scale,
      host: {
        call: (name, data) => inPress[name]?.(data) ?? new Promise((resolve, reject) =>
          engine.ask(name, JSON.stringify(data ?? null), (json) => resolve(JSON.parse(json)), (why) => reject(new Error(why)))),
      },
      onError: (message) => { if (!ended(message)) engine.say(message, false); },
    });
  }

  /** Tells the code, once it runs. */
  send(event, json) {
    const data = JSON.parse(json);
    if (this.running) apart(() => this.running.hostEvent(event, data));
    else this.waiting.push([event, data]);
  }

  wear(look) {
    this.look = look;
    fonts(look.font);
    // The canvas has it already.
    fonts(look.mono);
    apart(() => {
      this.running?.setDark(look.dark);
      this.running?.setUiScale(look.scale);
    });
  }

  /**
   * Puts it at `box`, of which `shown` can be seen, less `holes`, boxes with
   * round corners. `dim` is the color a dialog has the rest take, if one is
   * open. All in the canvas's pixels.
   */
  place(...placed) {
    this.placed = placed;
    const [[x, y, w, h], [sx, sy, sw, sh], holes, radius, dim] = placed;
    const top = canvasTop();
    this.left = x;
    this.dim = dim;
    this.pass();
    const round = ([l, t, w, h]) => {
      const r = Math.min(radius, w / 2, h / 2), arc = (dx, dy) => `a${r} ${r} 0 0 1 ${dx} ${dy}`;
      return `M${l - x + r} ${t - y}h${w - 2 * r}${arc(r, r)}v${h - 2 * r}${arc(-r, r)}h${2 * r - w}${arc(-r, -r)}v${2 * r - h}${arc(r, -r)}z`;
    };
    const whole = `M${sx - x} ${sy - y}h${sw}v${sh}h${-sw}z`;
    Object.assign(this.element.style, {
      left: `${x}px`, top: `${y + top}px`, width: `${w}px`, height: `${h}px`,
      visibility: sw > 0 && sh > 0 ? "visible" : "hidden",
      clipPath: sx === x && sy === y && sw === w && sh === h && !holes.length
        ? "" : `path(evenodd, "${whole}${holes.map(round).join("")}")`,
    });
    // What the canvas draws around a hole is under the panel, so it is drawn
    // here again: the shadow of the box in it, and a dialog's dimming.
    const boxes = holes.map(([l, t, w, h]) => {
      const box = document.createElement("div");
      box.className = "rho-over";
      box.style.cssText = `left:${l - x}px;top:${t - y}px;width:${w}px;height:${h}px;border-radius:${radius}px;`
        + "box-shadow:0 4px 6px -1px rgb(0 0 0 / .1),0 2px 4px -2px rgb(0 0 0 / .1)";
      return box;
    });
    this.over.className = "rho-over";
    this.over.style.cssText = `inset:0;background:${dim || "none"}`;
    this.over.replaceChildren(...boxes);
    this.element.append(this.over);
  }

  /** Tab reached the panel: its first control, or going back its last, has the keyboard now. */
  enter() {
    // GPUI is in the middle of its own update, which `taken` and `leave` need over.
    queueMicrotask(() => this.enterNow());
  }

  enterNow() {
    const stops = [...this.element.querySelectorAll(STOPS)]
      .filter((stop) => !this.ends.includes(stop) && stop.tabIndex >= 0 && stop.getClientRects().length);
    const stop = stops.at(back ? -1 : 0);
    if (stop) stop.focus(); else this.leave(back);
  }

  hide() {
    this.placed = null;
    this.element.style.visibility = "hidden";
  }

  /** Leaves the mouse to the canvas at the edge and under a dialog. */
  pass() { this.element.classList.toggle("through", Boolean(this.atEdge || this.dim)); }

  close() {
    open.delete(this);
    this.code = null;
    this.element.remove();
    for (const own of [this.over, ...this.ends]) own.remove();
    const { engine, element } = this;
    quiet(engine);
    if (engine.player) idle.push({ element, engine });
  }
}
return Panel;
