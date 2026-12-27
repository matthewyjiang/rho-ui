import { View } from "nsh";
import { Icon } from "rho-ui/core";

/** Kit's spinner: a turn in 0.8 s. */
export const Spinner = (props: { size?: 12 | 14 | 16; class?: string }) => (
  <View class="shrink-0 animate-spin"><Icon name="loader" size={props.size} class={props.class} /></View>
);
