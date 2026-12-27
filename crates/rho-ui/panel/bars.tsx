// The bars above and below what scrolls. A `Toolbar`, `Tabs` or a `Footer` stands anywhere in the view, and is drawn there.
import { cleanup, context, signal, type JSX } from "nsh";

export function side() {
  const bars = signal<readonly { draw: () => JSX.Element }[]>([]);
  return {
    bars,
    /** Draws a bar here for as long as the component that calls this is there. */
    hold: (draw: () => JSX.Element) => {
      const bar = { draw };
      bars.update((all) => [...all, bar]);
      cleanup(() => bars.update((all) => all.filter((one) => one !== bar)));
      return null;
    },
  };
}

/** The panel's bars, where the view is the panel's own: a dialog or an open row has none. */
export const Bars = context<{ top: ReturnType<typeof side>; bottom: ReturnType<typeof side> } | null>(null);

/** Whether controls stand side by side: they line up by their middles, and there is no room for a label above them. */
export const InLine = context(false);

export const self = () => (InLine() ? "self-center" : "self-start");

/** Draws in the panel's bar, or here where there is none. A bar has its sides' `room` of its own. */
export const inBar = (where: "top" | "bottom", draw: (room: string) => JSX.Element) => {
  const bars = Bars();
  return bars ? bars[where].hold(() => draw("px-3")) : draw("");
};
