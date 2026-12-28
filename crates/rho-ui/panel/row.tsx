// One line of a list, which may open.
import { computed, Text, View } from "nsh";
import { Where, within } from "rho-ui/action";
import { InLine } from "rho-ui/bars";
import { Column, Hint, Menu, Small } from "rho-ui/button";
import { Icon } from "rho-ui/core";
import { shown } from "rho-ui/words";
import type * as Panels from "rho-ui";

const TONE = { muted: "tint-muted-foreground", info: "tint-info", success: "tint-success", warning: "tint-warning", danger: "tint-destructive" };

export function Row(props: Parameters<typeof Panels.Row>[0]) {
  const around = Where();
  // Right in a list's item, the row is that item.
  const where = around?.item ? around : within(() => props.title, around);
  const opens = "children" in props;
  const open = computed(() => props.open ?? where.open().has(where.id()));
  const toggle = () => {
    const opening = !open();
    where.open.update((all) => {
      const next = new Set(all);
      if (opening) next.add(where.id());
      else next.delete(where.id());
      return next;
    });
    // Last, as it may change the list, and with it the item that this row shows.
    props.onOpen?.(opening);
  };
  // `end` and `menu` are built when they are read, so they are read once, where they go.
  return (
    <View class={`-mx-1 shrink-0 rounded-(--radius) ${opens ? (open() ? "bg-row-selected" : "hover:bg-row-hover") : ""}`}>
      <View class="min-h-(--finger) flex-row items-center gap-2 pr-2">
        <View onPress={opens ? toggle : undefined} role={opens ? "button" : undefined}
          accessibilityLabel={opens ? [props.title, props.state, props.detail, props.note].filter(Boolean).join(", ") : undefined} accessibilityState={opens ? { expanded: open() } : undefined}
          class="self-stretch min-w-0 flex-1 flex-row items-center gap-2 rounded-(--radius) pl-2 cursor-default focus-visible:shadow-[inset_0_0_0_2px_var(--ring)]">
          {props.icon && (
            // A row that opens says it in its own label.
            <View tooltip={props.state ? <Hint words={props.state} /> : undefined} role={props.state && !opens ? "image" : undefined} accessibilityLabel={opens ? undefined : props.state}>
              <Icon name={props.icon} size={12} class={TONE[props.tone ?? "muted"]} />
            </View>
          )}
          <View class="min-h-8 min-w-0 flex-1 flex-row flex-wrap content-center items-center gap-x-2 py-1">
            <Text class="min-w-0 shrink text-sm leading-[1.618] text-foreground" style={{ numberOfLines: 1 }}>{props.title}</Text>
            {!!props.detail && <Text class="min-w-0 shrink text-xs leading-[1.618] text-muted-foreground" style={{ numberOfLines: 1 }}>{props.detail}</Text>}
          </View>
          {!!props.note && <Text class="shrink-0 text-xs tabular-nums text-muted-foreground" style={{ numberOfLines: 1 }}>{props.note}</Text>}
        </View>
        <InLine.Provider value={true}><Small.Provider value={true}><Where.Provider value={{ ...where, item: false }}>
          {"end" in props && <View class="shrink-0 flex-row items-center gap-1 py-1">{shown(props.end)}</View>}
          {"menu" in props && <Menu icon="ellipsis" name="More">{props.menu}</Menu>}
        </Where.Provider></Small.Provider></InLine.Provider>
      </View>
      {opens && open() && <View class={`gap-2 pr-2 pb-2 ${props.icon ? "pl-7" : "pl-2"}`}><Column><Where.Provider value={within(() => "in", where)}>{shown(props.children)}</Where.Provider></Column></View>}
    </View>
  );
}
