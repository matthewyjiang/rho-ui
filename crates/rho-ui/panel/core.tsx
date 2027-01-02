// What every panel stands on: its data, the calls to its program, Rho UI's look,
// and the first components. Rho UI's half is `src/right_panel/panel.rs`.
import { batch, computed as derived, host, Image, mount, setTheme, signal, View, type JSX, type Signal } from "nsh";
import type { Icon as Name } from "rho-ui";

// Rho UI

/** What Rho UI says of its look and its settings. */
interface Look {
  /** nsh's theme. */
  tokens: Parameters<typeof setTheme>[0];
  touch: boolean;
  enterSends: boolean;
}

/** Whether controls are at least a finger's size. */
export const touch = signal(false);
/** Whether the setting "Send with" is Enter, which is Ctrl+Enter or Cmd+Enter otherwise. */
export const enterSends = signal(true);
/** Counts the looks Rho UI had: what reads it is made anew for the next. */
export const looks = signal(0);
host.on("theme", (value) => batch(() => {
  const look = value as unknown as Look;
  setTheme(look.tokens);
  touch.set(look.touch);
  enterSends.set(look.enterSends);
  looks.update((all) => all + 1);
}));

/** Tells Rho UI of an error nobody caught, which it shows over the panel. */
export function report(error: unknown) {
  host.post("failed", error instanceof Error ? error.message : String(error));
}
// Desktop: whose panel this thread's errors are (`src/right_panel/panel/desktop.rs`).
host.post("hello", null);
// The page: nsh leaves what a promise throws to the browser.
(globalThis as { addEventListener?: (name: string, heard: (event: { reason: unknown }) => void) => void })
  .addEventListener?.("unhandledrejection", (event) => report(event.reason));

// The panel's program

const answer = signal<unknown>(undefined);

/** What waits for the first data. */
let waiting: (() => void)[] | null = [];

/** A value made from others. One at the top of a view is made before there is data, so it is worked out once there is. */
export function computed<T>(make: () => T): () => T {
  if (!waiting) return derived(make);
  let made: (() => T) | undefined;
  waiting.push(() => { made = derived(make); });
  return () => made!();
}

/** Draws `Body` once there is data for it, and tells Rho UI. */
export function start(Body: () => JSX.Element) {
  host.on("data", (value) => {
    answer.set(value);
    if (!waiting) return;
    const ready = waiting;
    waiting = null;
    for (const make of ready) make();
    mount(() => <Body />);
    host.post("drawn", null);
  });
}

/** What the program last answered to `show`. */
export const data = <T,>() => answer as () => T;

// The limits are Rho UI's, which ends the program at them.
const ask = (verb: "act" | "read", name: string, args: unknown) =>
  host.call(verb, { name, args: args ?? null }, { timeout: 0 });

/** Has the program do something. `show` runs again afterwards. */
export const act = <T,>(name: string, args?: unknown) => ask("act", name, args) as Promise<T>;
/** Asks the program for the details of something. */
export const read = <T,>(name: string, args?: unknown) => ask("read", name, args) as Promise<T>;

const seconds = () => Math.floor(Date.now() / 1000);
let second: Signal<number> | undefined;
/** The time in Unix seconds. What reads it is drawn anew each second. */
export function now() {
  if (!second) {
    const ticking = (second = signal(seconds()));
    setInterval(() => ticking.set(seconds()), 1000);
  }
  return second();
}

// The person looking

/** Opens a web or mail address in their browser. */
export function openLink(url: string) {
  if (!/^(https?|mailto):/i.test(url)) {
    const scheme = /^[^/?#]*?:/.exec(url)?.[0];
    throw new Error(`A panel opens https:, http: and mailto: links, not ${scheme ? `"${scheme}"` : `"${url}", which has no scheme`}.`);
  }
  void host.call("open", url);
}

/** Puts `text` on their clipboard. */
export const copy = async (text: string) => { await host.call("copy", text); };

/** What {@link saved} kept, by name: here before the first data. */
let kept = new Map<string, unknown>();
const choices = new Map<string, Signal<unknown>>();
host.on("saved", (values) => batch(() => {
  kept = new Map(Object.entries(values as object));
  for (const [name, choice] of choices) if (kept.has(name)) choice.set(kept.get(name));
}));

/** A signal that keeps what they chose after the tab closes or Rho UI restarts. */
export function saved<T>(name: string, value: T): Signal<T> {
  let choice = choices.get(name) as Signal<T> | undefined;
  if (!choice) choices.set(name, (choice = signal((kept.has(name) ? kept.get(name) : value) as T)) as Signal<unknown>);
  const { update } = choice;
  const keep = (change: (value: T) => T) => {
    let next!: T;
    update((now) => (next = change(now)));
    host.post("save", { name, args: next ?? null });
  };
  return Object.assign(() => choice!(), { set: (next: T) => keep(() => next), update: keep });
}

// Icons

const icons = new Map<string, Signal<string>>();
/** Rho UI's icon `name`, as an image's source, once it is here. */
function drawing(name: string) {
  let source = icons.get(name);
  if (!source) {
    const here = (source = signal(""));
    icons.set(name, here);
    host.call("icon", name).then(
      (svg) => here.set(`data:image/svg+xml,${encodeURIComponent(svg as string)}`),
      report,
    );
  }
  return source();
}

/** One of Rho UI's icons in one color, 16 px unless `size` says otherwise. */
export const Icon = (props: { name: Name; size?: 12 | 14 | 16; class?: string }) => (
  <View style={{ width: props.size ?? 16, height: props.size ?? 16, flexShrink: 0 }}>
    {!!drawing(props.name) && (
      <Image src={{ url: drawing(props.name), size: { width: 24, height: 24 } }} class={`w-full h-full ${props.class ?? "tint-muted-foreground"}`} />
    )}
  </View>
);
