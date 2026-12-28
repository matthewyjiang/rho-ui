// What every panel stands on: its data, the calls to its program, Rho UI's look,
// and the first components. Rho UI's half is `src/right_panel/panel.rs`.
import { batch, host, Image, List as Rows, mount, setTheme, signal, Text as Line, View, type JSX, type Signal } from "nsh";

// Rho UI

/** What Rho UI says of its look: nsh's theme tokens, and whether it is a phone's. */
interface Look {
  tokens: Parameters<typeof setTheme>[0];
  touch: boolean;
}

/** Whether controls are at least a finger's size. */
export const touch = signal(false);
host.on("theme", (value) => batch(() => {
  const look = value as unknown as Look;
  setTheme(look.tokens);
  touch.set(look.touch);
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

/** Draws `Body` once there is data for it. */
export function start(Body: () => JSX.Element) {
  let drawn = false;
  host.on("data", (value) => {
    answer.set(value);
    if (!drawn) mount(() => <Body />);
    drawn = true;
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
    host.call("icon", name).then((svg) => here.set(`data:image/svg+xml,${encodeURIComponent(svg as string)}`), report);
  }
  return source();
}

/** One of Rho UI's icons in one color, 16 px unless `size` says otherwise. */
export const Icon = (props: { name: string; size?: 12 | 14 | 16; class?: string }) => (
  <View style={{ width: props.size ?? 16, height: props.size ?? 16, flexShrink: 0 }}>
    {drawing(props.name) && (
      <Image src={{ url: drawing(props.name), size: { width: 24, height: 24 } }} class={`w-full h-full ${props.class ?? "tint-muted-foreground"}`} />
    )}
  </View>
);

// Components

/** Holds the whole view. */
export const Panel = (props: { children?: JSX.Element }) => (
  <View class="flex-1 min-h-0 bg-background">{props.children}</View>
);

/** Text that can be selected. */
export const Text = (props: { children?: JSX.Element; muted?: boolean; strong?: boolean }) => (
  <Line class={`select-text text-sm leading-5 ${props.muted ? "text-muted-foreground" : "text-foreground"} ${props.strong ? "font-medium" : ""}`}>
    {props.children}
  </Line>
);

/** A list of any length, which keeps its place as its items change. */
export function List<T>(props: {
  items: readonly T[];
  empty: string;
  id?: (item: T) => string | number;
  children: (item: () => T) => JSX.Element;
}) {
  const key = (item: T) => String(props.id ? props.id(item) : (item as { id: string | number }).id);
  return (
    <Rows
      each={props.items}
      keyExtractor={key}
      estimatedItemSize={touch() ? 44 : 32}
      class="flex-1 min-h-0"
      empty={
        <View class="flex-1 items-center justify-center p-6">
          <Line class="text-sm text-center text-muted-foreground">{props.empty}</Line>
        </View>
      }
    >
      {(item) => props.children(item)}
    </Rows>
  );
}
