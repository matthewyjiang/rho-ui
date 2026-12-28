import { Text, View, type JSX } from "nsh";
import { Button as Base } from "nsh/base";
import { Icon } from "rho-ui/core";
import type * as Panels from "rho-ui";

const TONE = {
  info: { icon: "info", ink: "tint-info", box: "border-info/35 bg-info/8" },
  success: { icon: "circle-check", ink: "tint-success", box: "border-success/35 bg-success/8" },
  warning: { icon: "triangle-alert", ink: "tint-warning", box: "border-warning/35 bg-warning/8" },
  danger: { icon: "circle-x", ink: "tint-destructive", box: "border-destructive/35 bg-destructive/8" },
} as const;

export function Notice(props: Parameters<typeof Panels.Notice>[0]) {
  const tone = () => TONE[props.tone ?? "info"];
  return (
    <View role="alert" class={`shrink-0 flex-row gap-2 rounded-(--radius) border px-3 py-2 ${tone().box}`}>
      <View class="h-5.5 justify-center"><Icon name={tone().icon} size={14} class={tone().ink} /></View>
      <Text class="min-w-0 flex-1 select-text text-sm leading-[1.618] text-foreground">{props.children as JSX.Element}</Text>
      {props.onClose && <Cross onPress={props.onClose} />}
    </View>
  );
}

/** Closes what it stands in. */
export const Cross = (props: { onPress: () => void; class?: string }) => (
  <Base accessibilityLabel="Close" onPress={props.onPress} hitSlop={12}
    class={`size-5 shrink-0 items-center justify-center rounded-(--radius) cursor-default hover:bg-ghost-hover active:bg-ghost-active focus-visible:ring-3 focus-visible:ring-focus ${props.class ?? ""}`}>
    <Icon name="x" size={12} class="tint-secondary-foreground" />
  </Base>
);
