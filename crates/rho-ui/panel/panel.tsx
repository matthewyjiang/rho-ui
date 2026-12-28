// The panel itself, with the bars around what scrolls, and its lists.
import { computed, List as Rows, Scroll, signal, Text as Line, View, type JSX } from "nsh";
import { Scrollbar } from "nsh/base";
import { Trouble, Where, within } from "rho-ui/action";
import { Bars, inBar, InLine, side } from "rho-ui/bars";
import { touch } from "rho-ui/core";
import { Notice } from "rho-ui/notice";
import { shown, WORDS } from "rho-ui/words";
import type * as Panels from "rho-ui";
import type { Children } from "rho-ui";

type Props<F extends (props: never) => unknown> = Parameters<F>[0];

Scrollbar.setTheme({
  mode: "scrolling", motion: { idle: 2000, enter: 300, exit: 500 }, minThumbLength: 48,
  vertical: {
    class: "absolute inset-y-0 right-0 w-4 py-1 pr-1 items-end",
    thumbClass: "w-1.5 rounded-(--radius) bg-thumb hover:bg-thumb-hover active:w-2 active:bg-thumb-hover transition-all duration-300",
  },
});

export function Panel(props: Props<typeof Panels.Panel>) {
  const said = signal("");
  const bars = { top: side(), bottom: side() };
  return (
    <Trouble.Provider value={said}>
      <Bars.Provider value={bars}>
        <View class="min-h-0 flex-1 bg-background">
          <Bars.Provider value={null}><Each of={bars.top.bars()}>{(bar) => bar().draw()}</Each></Bars.Provider>
          {/* Outside what scrolls, so that it is seen wherever that is. */}
          {!!said() && <View class="shrink-0 px-3 pt-2"><Notice tone="danger" onClose={() => said.set("")}>{said()}</Notice></View>}
          <Scroll class="flex-1" contentClass="grow gap-2 px-3 py-2" keyboardShouldPersistTaps="handled">
            {shown(props.children)}
          </Scroll>
          <Bars.Provider value={null}><Each of={bars.bottom.bars()}>{(bar) => bar().draw()}</Each></Bars.Provider>
        </View>
      </Bars.Provider>
    </Trouble.Provider>
  );
}

export const Toolbar = (props: Props<typeof Panels.Toolbar>) => inBar("top", (room) => (
  <InLine.Provider value={true}>
    <View role="toolbar" class={`shrink-0 flex-row flex-wrap items-center gap-2 pt-2 ${room}`}>
      {shown(props.children)}
      {"end" in props && <View class="ml-auto flex-row items-center gap-2">{shown(props.end)}</View>}
    </View>
  </InLine.Provider>
));

export const Footer = (props: Props<typeof Panels.Footer>) => inBar("bottom", (room) => (
  <InLine.Provider value={true}>
    <View class={`min-h-8 shrink-0 flex-row flex-wrap items-center gap-2 border-t border-border ${room}`}>
      {shown(props.children, "text-xs text-muted-foreground")}
    </View>
  </InLine.Provider>
));

const TONE = { muted: "text-muted-foreground", info: "text-info", success: "text-success", warning: "text-warning", danger: "text-destructive" };

export const Text = (props: Props<typeof Panels.Text>) => (
  <Line class={`${WORDS} ${props.tone ? TONE[props.tone] : "text-foreground"} ${props.strong ? "font-semibold" : ""}`}>
    {props.children as JSX.Element}
  </Line>
);

export function List<T>(props: Parameters<typeof Panels.List<T>>[0]) {
  // Items may move to a list elsewhere, so only another list's item is part of its place.
  const around = Where();
  const where = within(() => "list", around?.left ? around : null);
  const id = (item: T) => String(props.id ? props.id(item) : (item as { id: string | number }).id);
  const ids = computed(() => new Set(props.items.map(id)));
  const leaves = (mine: string) => () => !ids().has(mine);
  return (
    <Rows
      each={props.items} keyExtractor={id} viewport="parent" estimatedItemSize={touch() ? 44 : 32} class="shrink-0"
      empty={<View class="items-center justify-center p-6"><Line class="text-center text-sm text-muted-foreground">{props.empty}</Line></View>}
    >
      {(item) => (
        <Where.Provider value={{ ...where, id: () => `${where.id()}/${id(item())}`, item: true, left: where.left ?? (() => leaves(id(item()))) }}>
          {shown(props.children(item))}
        </Where.Provider>
      )}
    </Rows>
  );
}
