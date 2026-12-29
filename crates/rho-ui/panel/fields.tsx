// What the user types and ticks.
import { effect, keymap, platform, signal, Text, View, type JSX, type ViewRef } from "nsh";
import { Button as Base, Checkbox as BaseCheckbox, Input, Switch as BaseSwitch } from "nsh/base";
import { action } from "rho-ui/action";
import { InLine, self } from "rho-ui/bars";
import { RING, Spinner } from "rho-ui/button";
import { Asking } from "rho-ui/dialog";
import { enterSends, Icon } from "rho-ui/core";
import type * as Panels from "rho-ui";

type Props<F extends (props: never) => unknown> = Parameters<F>[0];

const FRAME = "min-w-0 rounded-(--radius) border";
const WITHIN = "focus-within:border-ring focus-within:ring-3 focus-within:ring-focus";
// A phone's browser zooms in on text smaller than 16 px as one starts to type.
const TYPED = "selection:bg-selection min-w-0 flex-1 text-(length:--field-text) leading-5 caret-caret placeholder:text-muted-foreground";

/** For a field in a dialog. nsh's desktop only takes the focus from a field at Escape, so the dialog closes from here. In a page nsh closes it. */
function escapes() {
  const asking = Asking();
  return { onKeyPress: ({ key }: { key: string }) => { if (key === "Escape" && platform.os !== "web") asking?.close(); } };
}

/** `control` under its label. */
export const Labelled = (props: { label: string; children: JSX.Element }) => (
  <View class="shrink-0 gap-1">
    <Text class="text-sm leading-[1.618] font-medium text-foreground">{props.label}</Text>
    {props.children}
  </View>
);

export function Search(props: Props<typeof Panels.Search>) {
  const escape = escapes();
  return (
    <View class={`h-8 min-h-(--finger) ${InLine() ? "shrink grow basis-24" : "shrink-0"} flex-row items-center gap-1.5 border-input bg-field px-(--field-side) ${FRAME} ${WITHIN}`}>
      <Icon name="search" size={14} />
      <Input {...escape} value={props.value} onChange={({ value }) => props.onChange(value)} placeholder={props.placeholder} accessibilityLabel={props.placeholder}
        autoCapitalize="none" autoCorrect={false} returnKeyType="search" class={`h-full text-foreground ${TYPED}`} />
      {props.value !== "" && (
        <Base focusable={false} accessibilityLabel="Clear" onPress={() => props.onChange("")} hitSlop={16} class="cursor-default">
          <Icon name="x" size={12} class="tint-secondary-foreground" />
        </Base>
      )}
    </View>
  );
}

export function Field(props: Props<typeof Panels.Field>) {
  const asking = Asking();
  const escape = escapes();
  const wrong = signal<ViewRef>();
  const tall = () => (props.lines ?? 1) > 1;
  // As in Rho UI's own message box, Enter does what the user chose for it.
  const breaks = () => tall() && !(props.onSubmit && enterSends());
  const typing = signal(false);
  const { busy, run } = action(() => props.label, () => props.onSubmit);
  const submit = () => {
    if (!props.onSubmit) asking?.confirm?.();
    else if (props.value.trim() && !props.disabled) void run();
  };
  effect(() => { if (typing() && breaks() && props.onSubmit) keymap.bind("mod+enter", submit, { when: "always" }); });
  return (
    <Labelled label={props.label}>
      <View class={`${FRAME} ${props.error ? "border-destructive" : props.disabled ? "border-input/50" : "border-input"} ${props.disabled ? "bg-field/50" : `bg-field ${WITHIN}`} ${tall() ? "" : "h-8 min-h-(--finger)"}`}>
        <Input {...escape} value={props.value} onChange={({ value }) => props.onChange(value)} placeholder={props.placeholder} readonly={props.disabled || busy()} focusable={!props.disabled}
          multiline={tall()} submitBehavior={breaks() ? "newline" : "submit"} returnKeyType={props.onSubmit && !breaks() ? "send" : "default"} onSubmit={submit}
          onFocus={() => typing.set(true)} onBlur={() => typing.set(false)}
          accessibilityLabel={props.label} accessibilityState={{ invalid: !!props.error, disabled: props.disabled, busy: busy() }} accessibilityDescribedBy={props.error ? wrong() ?? null : null}
          class={`px-(--field-side) ${tall() ? "py-(--field-top)" : "h-full"} ${props.disabled || busy() ? "opacity-50" : ""} text-foreground ${TYPED}`}
          style={tall() ? { height: (props.lines ?? 1) * 20 + 16 } : {}} />
        {busy() && <View class="pointer-events-none absolute right-2 bottom-2"><Spinner size={14} /></View>}
      </View>
      {!!props.error && <Text ref={wrong.set} accessibilityElementsHidden class="text-xs leading-[1.5] text-destructive">{props.error}</Text>}
    </Labelled>
  );
}

const ROW = "min-h-(--finger) shrink-0 flex-row items-center gap-2 max-w-full cursor-default";

export const Checkbox = (props: Props<typeof Panels.Checkbox>) => {
  const at = self();
  return (
  <BaseCheckbox checked={props.checked} disabled={props.disabled} onChange={({ checked }) => props.onChange(checked)} class={`rounded-(--radius-small) ${at} ${ROW} ${RING}`}
    indicatorClass={`size-4 shrink-0 items-center justify-center rounded-(--radius-box) border ${props.checked
      ? (props.disabled ? "border-transparent bg-check/50" : "border-check bg-check")
      : (props.disabled ? "border-muted-foreground/50 bg-field/50" : "border-muted-foreground bg-field")}`}
    indicator={props.checked ? <Icon name="check" size={12} class={props.disabled ? "tint-check-disabled-foreground" : "tint-check-foreground"} /> : null}>
    <Text class={`min-w-0 shrink text-sm leading-[1.25] text-foreground ${props.disabled ? "opacity-50" : ""}`}>{props.label}</Text>
  </BaseCheckbox>
  );
};

export const Switch = (props: Props<typeof Panels.Switch>) => {
  const at = self();
  return (
  <BaseSwitch checked={props.checked} disabled={props.disabled} onChange={({ checked }) => props.onChange(checked)} class={`group ${at} ${ROW}`}
    trackClass={`h-5 w-9 shrink-0 justify-center rounded-(--radius-round) border border-transparent p-px transition-colors duration-150
      ${props.checked ? (props.disabled ? "bg-check/50" : "bg-check") : (props.disabled ? "bg-switch/50" : "bg-switch")}
      group-focus-visible:border-ring group-focus-visible:ring-3 group-focus-visible:ring-focus`}
    thumbClass={`size-4 rounded-(--radius-round) ${props.disabled ? "bg-switch-disabled-thumb" : "bg-switch-thumb"} transition-transform duration-150 checked:translate-x-4`}>
    <Text class={`min-w-0 shrink text-sm leading-5 text-foreground ${props.disabled ? "opacity-50" : ""}`}>{props.label}</Text>
  </BaseSwitch>
  );
};
