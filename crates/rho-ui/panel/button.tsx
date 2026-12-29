// Rho UI's button, and the `Menu` that opens from one.
import { computed, context, signal, Text, View, type JSX } from "nsh";
import { Button as Base, Menu as BaseMenu, MenuItem as BaseItem, MenuSeparator, Tooltip } from "nsh/base";
import { action, runs, Where, within } from "rho-ui/action";
import { Bars, InLine, self } from "rho-ui/bars";
import { Icon } from "rho-ui/core";
import type * as Panels from "rho-ui";
import type { Icon as IconName } from "rho-ui";

type Props<F extends (props: never) => unknown> = Parameters<F>[0];
type Look = NonNullable<Props<typeof Panels.Button>["look"]>;

/** Whether the buttons below it are of the small size, as in a list's row. */
export const Small = context(false);

/** A column of its own, such as a dialog's, wherever it is written: also in a bar or at a row's end. */
export const Column = (props: { children: JSX.Element }) => (
  <Bars.Provider value={null}><InLine.Provider value={false}><Small.Provider value={false}>{props.children}</Small.Provider></InLine.Provider></Bars.Provider>
);

export const RING = "focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-focus";

/** Each look at rest, what it does under the pointer, and the color of its words, also disabled. A busy button keeps its look and doesn't answer the pointer. */
const LOOK: Record<Look, { rest: string; live: string; ink: string; faded: string }> = {
  primary: {
    rest: "bg-primary disabled:bg-primary-disabled",
    live: "hover:bg-primary-hover active:bg-primary-active",
    ink: "primary-foreground",
    faded: "primary-disabled-foreground",
  },
  danger: {
    rest: "bg-danger disabled:bg-danger-disabled",
    live: "hover:bg-danger-hover active:bg-danger-active",
    ink: "danger-foreground",
    faded: "danger-disabled-foreground",
  },
  outline: {
    rest: "border border-input bg-field disabled:border-input/50 disabled:bg-field/50 aria-expanded:bg-outline-active",
    live: "hover:bg-outline-hover active:bg-outline-active",
    ink: "outline-foreground",
    faded: "outline-foreground/50",
  },
  ghost: {
    rest: "aria-expanded:bg-ghost-open",
    live: "hover:bg-ghost-hover active:bg-ghost-active",
    ink: "secondary-foreground",
    faded: "secondary-foreground/50",
  },
};

/** Kit's spinner: a turn in 0.8 s. */
export const Spinner = (props: { size?: 12 | 14 | 16; class?: string }) => (
  <View class="shrink-0 animate-spin"><Icon name="loader" size={props.size} class={props.class} /></View>
);

/** Says `words` over what the pointer is on, as the `tooltip` of that. */
export function Hint(props: { words?: string }) {
  const over = signal(false);
  return (
    // Not for the keyboard's focus, which Kit's shows no tooltip for either.
    <Tooltip open={over()} onOpenChange={({ open, reason }) => over.set(open && reason === "hover")} placement="top" offset={12}
      class="rounded-(--radius) border border-border bg-popover px-2 py-0.5 shadow-md transition-all duration-150" startingClass="opacity-0 translate-y-1">
      <Text class="text-sm leading-[1.618] text-popover-foreground">{props.words}</Text>
    </Tooltip>
  );
}

interface Drawn {
  label?: string; icon?: IconName; name?: string; look: Look;
  busy?: boolean; caret?: boolean; disabled?: boolean; onPress?: () => void;
}

/** Draws a button. `caret` marks one that opens a menu. */
export function Drawing(props: Drawn) {
  const small = Small();
  const at = self();
  const ink = () => (LOOK[props.look][props.disabled ? "faded" : "ink"]);
  // Made once: nsh reads `tooltip` again with each other prop that changes, and a new one starts out hidden.
  const hint = computed(() => (props.label ? undefined : <Hint words={props.name} />));
  const room = () => (props.label ? (small ? "h-6 px-2 gap-1" : "h-8 px-2.5 gap-2") : small ? "size-6" : "size-8");
  return (
    <Base
      disabled={props.disabled}
      busy={props.busy}
      onPress={props.onPress}
      accessibilityLabel={props.name ?? props.label}
      class={`min-h-(--finger) min-w-(--finger) max-w-full flex-row shrink-0 items-center justify-center ${at} rounded-(--radius) cursor-default
        ${room()} ${LOOK[props.look].rest} ${props.busy ? "opacity-80" : LOOK[props.look].live} ${RING}`}
      tooltip={hint()}
    >
      {props.busy ? <Spinner size={small ? 14 : 16} class={`tint-${ink()}`} /> : props.icon ? <Icon name={props.icon} size={small ? 14 : 16} class={`tint-${ink()}`} /> : null}
      {!!props.label && <Text class={`min-w-0 shrink text-sm leading-[1.25] text-${ink()}`} style={{ numberOfLines: 1 }}>{props.label}</Text>}
      {props.caret && <Icon name="chevron-down" size={small ? 14 : 16} class={`tint-${ink()} opacity-75`} />}
    </Base>
  );
}

export function Button(props: Props<typeof Panels.Button>) {
  const { busy, run } = action(() => props.name ?? props.label ?? "", () => props.onPress);
  return <Drawing look={props.look ?? "outline"} label={props.label} icon={props.icon} name={props.name} disabled={props.disabled} busy={busy()} onPress={run} />;
}

/** Does what was chosen once its menu is shut and the focus is back on the button, where a dialog it opens returns it. */
const Chosen = context<(run: () => void) => void>((run) => run());

export function Menu(props: Props<typeof Panels.Menu>) {
  // The items are made anew each time it opens. What they do shows on the button once it is shut.
  const where = within(() => props.name ?? props.label ?? "");
  const busy = computed(() => runs(where, (id) => id.startsWith(`${where.id()}/`)));
  const open = signal(false);
  let chosen: (() => void) | undefined;
  return (
    <BaseMenu
      open={open()}
      onOpenChange={(event) => open.set(event.open)}
      onClose={() => { chosen?.(); chosen = undefined; }}
      presentation="popover" align="end" offset={4} margin={4}
      popupClass="min-w-32 max-w-80 rounded-(--radius) bg-popover py-[3px] ring-1 ring-popover-ring shadow-md"
      trigger={<Drawing look={props.label ? "outline" : "ghost"} label={props.label} icon={props.icon} name={props.name} caret={!!props.label}
        busy={busy()} />}
    >
      <Chosen.Provider value={(run) => { chosen = run; }}>
        <Where.Provider value={where}>{props.children as JSX.Element}</Where.Provider>
      </Chosen.Provider>
    </BaseMenu>
  );
}

export function MenuItem(props: Props<typeof Panels.MenuItem>) {
  const { busy, run } = action(() => props.label, () => props.onPress);
  const choose = Chosen();
  const ink = () => (props.disabled || busy() ? "muted-foreground" : props.danger ? "destructive" : "popover-foreground");
  const lit = () => (busy() ? "" : props.danger ? "hover:bg-destructive/12 focus:bg-destructive/12" : "hover:bg-accent focus:bg-accent");
  return (
    <BaseItem
      disabled={props.disabled || busy()}
      checked={props.checked}
      destructive={props.danger}
      onSelect={() => choose(run)}
      class={`group mx-1 my-px h-6.5 min-h-(--finger) flex-row items-center gap-1 rounded-(--radius-item) px-2 cursor-default ${lit()}`}
    >
      {props.checked !== undefined && <View class="size-3 shrink-0">{props.checked && <Icon name="check" size={12} class={`tint-${ink()}`} />}</View>}
      {busy() ? <Spinner size={14} /> : props.icon ? <Icon name={props.icon} size={14} class={`tint-${ink()}`} /> : null}
      <Text class={`min-w-0 flex-1 text-sm text-${ink()} ${props.danger ? "" : "group-hover:text-accent-foreground group-focus:text-accent-foreground"}`} style={{ numberOfLines: 1 }}>{props.label}</Text>
    </BaseItem>
  );
}

export const MenuLine = () => <MenuSeparator class="my-[3px] h-0.5 border-b border-border" />;
