// One of several choices.
import { Text, View, type JSX } from "nsh";
import { Radio, RadioGroup, Select as BaseSelect, Tab, Tabs as BaseTabs } from "nsh/base";
import { inBar, InLine, self } from "rho-ui/bars";
import { RING } from "rho-ui/button";
import { Labelled } from "rho-ui/fields";
import { Icon, touch } from "rho-ui/core";
import type * as Panels from "rho-ui";

type Props = Parameters<typeof Panels.Select<string>>[0];

const choices = (props: Props) => props.choices.map((choice) => (typeof choice === "string" ? { value: choice, label: choice } : choice));

function Named(props: { label?: string; children: JSX.Element }) {
  return InLine() || !props.label ? <>{props.children}</> : <Labelled label={props.label}>{props.children}</Labelled>;
}

export const Segmented = (props: Props) => (
  <Named label={props.label}>
    <RadioGroup axis="horizontal" accessibilityLabel={props.label} class={`max-w-full shrink-0 flex-row flex-wrap items-center pt-px pl-px ${self()}`}>
      <Each of={choices(props)} key={(choice) => choice.value}>{(choice, at) => (
        <Radio checked={props.value === choice().value} onChange={() => props.onChange(choice().value)}
          class={`-mt-px -ml-px h-8 min-h-(--finger) max-w-full ${touch() ? "min-w-(--finger)" : at() === 0 ? "min-w-8" : "min-w-[33px]"} shrink-0 items-center justify-center border border-border bg-background px-2 cursor-default transition-colors duration-150
            hover:bg-picked-hover checked:bg-picked checked:shadow-[inset_0_-1px_0_var(--ring)] focus-visible:shadow-[inset_0_0_0_2px_var(--ring)]
            ${at() === 0 ? "rounded-l-(--radius)" : ""} ${at() === props.choices.length - 1 ? "rounded-r-(--radius)" : ""}`}>
          <Text class="min-w-0 max-w-full text-sm leading-[1.25] text-foreground" style={{ numberOfLines: 1 }}>{choice().label}</Text>
        </Radio>
      )}</Each>
    </RadioGroup>
  </Named>
);

export function Select(props: Props) {
  const wide = !InLine();
  return (
    <Named label={props.label}>
      <BaseSelect
        items={choices(props).map(({ value, label }) => ({ value, title: label }))} value={props.value}
        onChange={({ value }) => { if (value !== null) props.onChange(value); }}
        accessibilityLabel={props.label} presentation="popover" cover={false} align="start" offset={4} margin={4}
        popupClass="rounded-(--radius) bg-popover p-1 ring-1 ring-popover-ring shadow-md" listClass="max-h-80"
        itemClass="group min-h-(--finger) justify-center rounded-(--radius-item) px-[7px] py-1 cursor-default focus:bg-accent hover:bg-accent"
        renderItem={(item) => (
          <View class="flex-row items-center gap-1">
            <Text class="min-w-0 flex-1 text-sm text-foreground group-focus:text-accent-foreground" style={{ numberOfLines: 1 }}>{item.title}</Text>
            <View class="size-3 shrink-0 opacity-0 group-selected:opacity-100"><Icon name="check" size={12} class="tint-foreground" /></View>
          </View>
        )}
        trigger={
          <View class={`h-8 min-h-(--finger) min-w-0 flex-row items-center justify-between gap-1 rounded-(--radius) border border-input bg-field px-(--field-side) cursor-default
            aria-expanded:border-ring aria-expanded:ring-3 aria-expanded:ring-focus ${wide ? "" : "max-w-48 shrink"} ${RING}`}>
            <Text class="min-w-0 shrink text-sm leading-5 text-foreground" style={{ numberOfLines: 1 }}>{choices(props).find(({ value }) => value === props.value)?.label ?? props.value}</Text>
            <Icon name="chevron-down" class="tint-muted-foreground" />
          </View>
        }
      />
    </Named>
  );
}

export const Tabs = (props: Props) => inBar("top", (room) => (
  <View class={`shrink-0 pt-1 ${room}`}><View>
    <View class="absolute inset-x-0 bottom-0 h-px bg-border" />
    <BaseTabs orientation="horizontal" accessibilityLabel={props.label} class="max-w-full shrink-0 flex-row gap-4 self-start" indicatorClass="bottom-0 h-0.5 bg-check">
      <Each of={choices(props)} key={(choice) => choice.value}>{(choice) => (
        <Tab selected={props.value === choice().value} onPress={() => props.onChange(choice().value)}
          class="group h-9 min-h-(--finger) min-w-(--finger) shrink justify-center pb-[3px] rounded-(--radius-small) cursor-default focus-visible:shadow-[inset_0_0_0_2px_var(--ring)]">
          <Text class="text-sm leading-[1.25] text-tab group-hover:text-tab-active group-selected:text-tab-active" style={{ numberOfLines: 1 }}>{choice().label}</Text>
        </Tab>
      )}</Each>
    </BaseTabs>
  </View></View>
));
