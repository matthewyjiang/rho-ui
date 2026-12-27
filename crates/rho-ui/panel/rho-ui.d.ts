/**
 * What a custom panel's `view.tsx` imports. It stands alone, so an editor needs
 * nothing else: Rho UI writes it beside the user's panels. The components take
 * their props from it, and `cargo xtask check-panels` compares the rest.
 */

export namespace JSX {
  /** What a component returns. */
  interface Element { readonly [element]: never }
  interface ElementChildrenAttribute { children: {} }
  /** None: a panel is made of the components below. */
  interface IntrinsicElements {}
}
declare const element: unique symbol;
// Only what says `export` is one.
export {};

// For `"jsx": "react-jsx"` in an editor. Rho UI compiles JSX its own way.
export function jsx(type: unknown, props: unknown): JSX.Element;
export const jsxs: typeof jsx;
export function Fragment(props: { children?: Children }): JSX.Element;

/** What stands between a component's tags. `{failed() && <Notice>…</Notice>}` draws nothing while false. */
export type Children = JSX.Element | string | number | boolean | null | undefined | readonly Children[];

// Values

/** A value the view remembers while it is open: `count()` reads it, `count.set(1)` changes it. */
export interface Signal<T> {
  (): T;
  set(value: T): void;
  update(change: (value: T) => T): void;
}
export function signal<T>(value: T): Signal<T>;
/** A value made from others, worked out again when one of them changes. */
export function computed<T>(make: () => T): () => T;

/** What the program last answered to `show`. */
export function data<T>(): () => T;
/** The time in Unix seconds. What reads it is drawn anew each second. */
export function now(): number;
/** Has the program do something. Its answer, or an `Error` in its words. `show` runs again afterwards. */
export function act<T = unknown>(name: string, args?: unknown): Promise<T>;
/** Asks the program for the details of something. Its answer, or an `Error` in its words. */
export function read<T = unknown>(name: string, args?: unknown): Promise<T>;

/**
 * What a press does. If it returns a promise, as `act` does, the control is busy
 * until that settles, and an error it leaves shows at the top of the panel, or in
 * the dialog the control is in.
 */
export type Press = () => void | Promise<unknown>;

// The panel's parts

/** Holds the whole view. What is in it scrolls, but for its `Toolbar`s and its `Footer`. */
export function Panel(props: { children?: Children }): JSX.Element;
/** Controls at the top, which go on to another line where there is no room. */
export function Toolbar(props: {
  children?: Children;
  /** Controls at the far end. */
  end?: Children;
}): JSX.Element;
/** A line at the bottom. */
export function Footer(props: { children?: Children }): JSX.Element;
/** Text that can be selected. */
export function Text(props: { children?: Children; muted?: boolean; strong?: boolean }): JSX.Element;

/** A list of any length, which keeps its place as its items change. */
export function List<T>(props: {
  items: readonly T[];
  /** What it says with nothing in it. */
  empty: string;
  /** Draws one item: `item()` is the item as it is now. */
  children: (item: () => T) => JSX.Element;
} & (T extends { id: string | number }
  ? { /** Tells one item from the others. Its `id`, unless this says otherwise. */ id?: (item: T) => string | number }
  : { /** Tells one item from the others. */ id: (item: T) => string | number })): JSX.Element;

/** One line of a list. */
export function Row(props: {
  title: string;
  /** A Lucide icon's name: https://lucide.dev/icons */
  icon?: string;
  /** The icon's color. */
  tone?: "muted" | "success" | "danger";
  /** More about it, after the title. */
  detail?: string;
  /** A few words at the end, such as a time. */
  note?: string;
  /** A control at the end. */
  end?: Children;
  /** `MenuItem`s, for a menu of its own at the end. */
  menu?: Children;
  /** What it opens to when pressed. */
  children?: Children;
}): JSX.Element;

/** What the user should know. A failed action shows one by itself. */
export function Notice(props: {
  children?: Children;
  /** `info` unless given. */
  tone?: "info" | "success" | "danger";
  /** Gives it a cross. */
  onClose?: () => void;
}): JSX.Element;

// Actions

export function Button(props: {
  onPress: Press;
  /** `outline` unless given. */
  look?: "primary" | "outline" | "ghost" | "danger";
  disabled?: boolean;
} & Labelled): JSX.Element;

/** A button that opens a menu of `MenuItem`s, with a `MenuLine` between groups. */
export function Menu(props: { children?: Children } & Labelled): JSX.Element;
export function MenuItem(props: {
  label: string;
  /** A Lucide icon's name: https://lucide.dev/icons */
  icon?: string;
  /** A tick, for a choice that is on. `false` keeps its place free. */
  checked?: boolean;
  disabled?: boolean;
  danger?: boolean;
  onPress: Press;
}): JSX.Element;
export function MenuLine(): JSX.Element;

/** A question or a form over the panel. */
export function Dialog(props: {
  open: boolean;
  title: string;
  /** It was closed, or its `confirm` is done: set `open` to false. */
  onClose: () => void;
  children?: Children;
  /** The button that does it, beside Cancel. The dialog closes once `onPress` is done, and stays open if it fails. */
  confirm?: { label: string; danger?: boolean; disabled?: boolean; onPress: Press };
}): JSX.Element;

// Values the user sets

export function Search(props: { value: string; placeholder: string; onChange: (value: string) => void }): JSX.Element;
export function Field(props: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  /** How many lines it shows, for longer text. */
  lines?: number;
  /** What is wrong with the value. */
  error?: string;
  disabled?: boolean;
}): JSX.Element;
export function Checkbox(props: Checked): JSX.Element;
export function Switch(props: Checked): JSX.Element;

/** One of a few choices, all in view. */
export function Segmented<T extends string>(props: Chosen<T>): JSX.Element;
/** One of many choices, in a list that opens. */
export function Select<T extends string>(props: Chosen<T>): JSX.Element;
/** The parts of a panel. Show the one that `value` names below it. */
export function Tabs<T extends string>(props: Chosen<T>): JSX.Element;

/** A choice, or its value and what the user reads. */
export type Choice<T extends string> = T | { value: T; label: string };

interface Chosen<T extends string> {
  choices: readonly Choice<NoInfer<T>>[];
  value: T;
  onChange: (value: T) => void;
  /** What is chosen. In a `Toolbar` only screen readers say it. */
  label?: string;
}

interface Checked {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
}

/** A label, an icon or both. An icon alone needs a `name`, for screen readers. */
type Labelled =
  | { label: string; icon?: string; name?: string }
  | { /** A Lucide icon's name: https://lucide.dev/icons */ icon: string; name: string; label?: undefined };
