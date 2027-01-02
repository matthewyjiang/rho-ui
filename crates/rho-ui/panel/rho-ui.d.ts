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

/**
 * What stands between a component's tags. `{failed() && <Notice>…</Notice>}` draws nothing while
 * false. While it is true the part stays, and its props follow, so a field keeps what is typed when
 * data comes in. But in `{picked() && <Edit item={picked()!} />}` it stays for the next item too: a
 * form that took its text from the first would save it to the second. `Each` makes a new part for
 * each item. A `key` on the part itself is an error.
 */
export type Children = JSX.Element | string | number | boolean | null | undefined | readonly Children[];

/** `{a() && <Part />}` as a tag, whose part also stays behind `||` or `??`, or in a function of your own. */
export function If(props: { when: unknown; else?: Children; children?: Children }): JSX.Element;

/**
 * A part for each item, made anew when its `key` changes. For one that remembers its item, as a
 * form does: `<Each of={picked() ? [picked()!] : []} key={(item) => item.id}>{(item) => <Edit
 * item={item()} />}</Each>`. `List` is for the rows of a panel.
 */
export function Each<T>(props: { of: readonly T[]; key: (item: T) => string | number; children: (item: () => T) => JSX.Element }): JSX.Element;

// Values

/** A value the view remembers while it is open: `count()` reads it, `count.set(1)` changes it. */
export interface Signal<T> {
  (): T;
  set(value: T): void;
  update(change: (value: T) => T): void;
}
export function signal<T>(value: T): Signal<T>;
/**
 * A `signal` that Rho UI keeps when the tab closes and when it restarts, for what
 * the user chose, such as a filter. `name` is its own in this panel, `value` what
 * it is until the user chooses. It keeps what JSON can say. Read it in a
 * component or a `computed`: at the top of the file it still has its first `value`.
 */
export function saved<T>(name: string, value: T): Signal<T>;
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
/** Opens an `https:`, `http:` or `mailto:` address in the user's browser. Any other is an `Error`. */
export function openLink(url: string): void;
/**
 * Opens a session in Rho UI: the one with this ID on `machine`, one of the user's by the
 * name Rho UI shows for it, or without one on the computer that runs the panel's program. It works only in
 * a {@link Press}, until what that returns settles, so also after an awaited `act`. At any
 * other time it only shows an error. Rho UI says so if the session or machine isn't there.
 * The panel shows beside that session too where there is room, unless `panel.json` has
 * `"showInOpenedSession": false`.
 */
export function openSession(id: string, machine?: string): void;
/** Puts text on the user's clipboard. */
export function copy(text: string): Promise<void>;

/**
 * What a press does. If it returns a promise, as `act` does, the control is busy
 * until that settles, also if it goes out of view meanwhile, and an error it leaves shows
 * at the top of the panel, or in the dialog the control is in.
 *
 * A control is known by its `name`, or `label` if it has no name, a `Row` or `Dialog`
 * by its `title`, and an item of a `List` by its id. Keep that the same while the
 * control is busy. Two controls need different names within one item of a `List`,
 * within what one `Row` opens to, and within one `Menu`. So do controls that can take
 * each other's place, as in tabs, dialogs and lists. Otherwise one can look busy for
 * the other, and ignore presses.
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
/** What something means. Each has its color in the user's theme. */
export type Tone = "muted" | "info" | "success" | "warning" | "danger";

/** Text that can be selected. */
export function Text(props: { children?: Children; tone?: Tone; strong?: boolean }): JSX.Element;

/**
 * Renders GitHub-flavored Markdown: headings, lists, tables, quotes and code. Images aren't loaded
 * and show their alt text instead. Links open as with `openLink`.
 */
export function Markdown(props: { text: string }): JSX.Element;

/**
 * A list of any length, which keeps its place as its items change. An item may move
 * to another list while one of its controls is busy, but not between lists that are
 * themselves in items of a `List`.
 */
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
  icon?: Icon;
  /** The icon's color. */
  tone?: Tone;
  /** What the icon and its color say, in a word: "Failed". Pointing at the icon shows it, and screen readers say it. */
  state?: string;
  /** More about it, after the title, or below it where there is no room. */
  detail?: string;
  /** A few words at the end, such as a time. */
  note?: string;
  /** A control at the end. */
  end?: Children;
  /** `MenuItem`s, for a menu of its own at the end. Leave it out where there are none. */
  menu?: Children;
  /** What it opens to when pressed. Leave it out for a line that doesn't open. */
  children?: Children;
  /** Whether it is open, where the view decides that, with `onOpen`. Without it the row does. */
  open?: boolean;
  /** It was pressed to open or to shut. */
  onOpen?: (open: boolean) => void;
}): JSX.Element;

/** What the user should know. A failed action shows one by itself. */
export function Notice(props: {
  children?: Children;
  /** `info` unless given. */
  tone?: Exclude<Tone, "muted">;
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
  icon?: Icon;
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
  /**
   * What Enter does unless the field is empty; in a field of several lines, Shift+Enter
   * starts a line. There the setting "Send with" counts too: with Ctrl+Enter, Enter starts a
   * line, and a phone needs a button to send. While it is busy the text can't be changed. A button that does the
   * same is an action of its own, which this doesn't make busy. Without it, Enter starts
   * a line, or in a field of one line confirms the dialog around it.
   */
  onSubmit?: Press;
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
  | { label: string; icon?: Icon; name?: string }
  | { icon: Icon; name: string; label?: undefined };

/** The icons Rho UI has. https://lucide.dev/icons shows most of them. */
export type Icon =
  | "a-large-small" | "alarm-clock" | "app-window" | "archive" | "arrow-down" | "arrow-left"
  | "arrow-left-right" | "arrow-right" | "arrow-right-left" | "arrow-right-to-line" | "arrow-up"
  | "arrow-up-right" | "asterisk" | "ban" | "battery" | "battery-charging" | "battery-full" | "battery-low"
  | "battery-medium" | "battery-warning" | "bell" | "bell-off" | "book-open" | "bot" | "box" | "brain"
  | "briefcase" | "building-2" | "calendar" | "calendar-days" | "camera" | "case-sensitive" | "chart-pie"
  | "check" | "chevron-down" | "chevron-left" | "chevron-right" | "chevron-up" | "chevrons-up-down" | "circle"
  | "circle-alert" | "circle-arrow-up" | "circle-check" | "circle-dashed" | "circle-dot" | "circle-minus"
  | "circle-question-mark" | "circle-slash" | "circle-user" | "circle-x" | "circuit-board" | "clipboard-paste"
  | "clock" | "close" | "cloud" | "cog" | "columns-2" | "container" | "copy" | "corner-down-left"
  | "corner-down-right" | "cpu" | "credit-card" | "dash" | "database" | "delete" | "diamond" | "dices" | "download"
  | "ellipsis" | "ellipsis-vertical" | "external-link" | "eye" | "eye-off" | "face-slightly-smiling" | "face-slightly-smiling-plus"
  | "fast-forward" | "file" | "file-archive" | "file-braces" | "file-code" | "file-diff" | "file-image"
  | "file-spreadsheet" | "file-text" | "film" | "flask-conical" | "fold-vertical" | "folder" | "folder-closed"
  | "folder-git-2" | "folder-open" | "folder-plus" | "frame" | "gallery-vertical-end" | "gamepad-2" | "gauge"
  | "git-branch" | "git-commit-horizontal" | "git-fork" | "git-merge" | "git-pull-request"
  | "git-pull-request-closed" | "git-pull-request-draft" | "github" | "globe" | "gpu" | "graduation-cap"
  | "hammer" | "hard-drive" | "hash" | "heart" | "heart-off" | "hexagon" | "hourglass" | "house" | "image" | "image-off"
  | "inbox" | "info" | "inspector" | "key-round" | "keyboard" | "laptop" | "layers" | "layout-dashboard"
  | "layout-list" | "link" | "list-checks" | "list-end" | "list-filter" | "list-tree" | "loader" | "loader-circle" | "lock"
  | "lock-open" | "log-in" | "mail" | "map" | "map-pin" | "maximize" | "memory-stick" | "menu"
  | "message-circle-question-mark" | "message-square" | "messages-square" | "mic" | "microchip" | "minimize"
  | "minus" | "monitor" | "moon" | "mouse-pointer-2" | "music" | "network" | "notebook-text" | "package"
  | "palette" | "panel-bottom" | "panel-bottom-open" | "panel-left" | "panel-left-close" | "panel-left-open"
  | "panel-right" | "panel-right-close" | "panel-right-open" | "panels-top-left" | "paperclip" | "pause"
  | "pc-case" | "pencil" | "phone" | "pin" | "pin-off" | "pipette" | "play" | "plug" | "plus" | "printer" | "puzzle" | "redo" | "redo-2"
  | "refresh-cw" | "replace" | "reply" | "resize-corner" | "rewind" | "rotate-ccw" | "rotate-cw" | "rows-2" | "scan"
  | "scroll-text" | "search" | "search-x" | "send" | "server" | "settings" | "settings-2" | "share-2" | "shield"
  | "shield-alert" | "shield-off" | "shopping-cart" | "skip-back" | "skip-forward" | "smartphone" | "sort-ascending"
  | "sort-descending" | "square" | "square-dashed" | "square-pen" | "square-terminal" | "star" | "star-fill"
  | "star-half" | "star-off" | "sun" | "tag" | "terminal" | "text-quote" | "thumbs-down" | "thumbs-up" | "ticket"
  | "timer"
  | "trash" | "triangle" | "triangle-alert" | "undo" | "undo-2" | "unlink" | "unplug" | "upload" | "user"
  | "volume" | "volume-1" | "volume-2" | "volume-x" | "webhook" | "whole-word" | "window-close"
  | "window-maximize" | "window-minimize" | "window-restore" | "workflow" | "wrench" | "x" | "zap" | "zoom-in"
  | "zoom-out";
