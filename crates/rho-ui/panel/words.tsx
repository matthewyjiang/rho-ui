import { computed, Text, type JSX } from "nsh";
import type { Children } from "rho-ui";

export const WORDS = "select-text text-sm leading-[1.5]";

/** What stands between a component's tags. A view shows no bare words, so these become text. */
export function shown(children: Children, look = `${WORDS} text-foreground`): JSX.Element {
  // Each part that changes by itself is kept apart, so that one's change makes no other anew.
  const kept = (part: unknown): unknown =>
    typeof part === "function" ? computed(() => kept(part()) as object) : Array.isArray(part) ? part.map(kept) : part;
  const flat = (part: unknown): unknown[] =>
    typeof part === "function" ? flat(part()) : Array.isArray(part) ? part.flatMap(flat) : [part];
  const parts = kept(children);
  return computed(() => {
    const all: unknown[] = [];
    let words = "";
    const end = () => { if (words.trim()) all.push(<Text class={look}>{words.trim()}</Text>); words = ""; };
    for (const part of flat(parts)) {
      if (typeof part === "string" || typeof part === "number") words += part;
      else if (part !== null && part !== undefined && typeof part !== "boolean") { end(); all.push(part); }
    }
    end();
    return all;
  }) as unknown as JSX.Element;
}
