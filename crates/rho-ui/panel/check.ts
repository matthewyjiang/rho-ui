// Fails `nsh check` when `rho-ui.d.ts` and the components' source say different things. The source takes its props from
// that file, so what is left to compare is what each exports, takes and gives back.
import type * as Declared from "rho-ui";
import * as source from "./rho-ui";

type Source = typeof source;
type Declares = Omit<typeof Declared, "jsx" | "jsxs" | "Fragment">;
type Value = "act" | "computed" | "copy" | "data" | "now" | "openLink" | "openSession" | "read" | "saved" | "signal";
export const values: Pick<Declares, Value> = source;

type Takes<F> = F extends (...args: infer Args) => unknown ? Args : never;
type Component = Exclude<keyof Declares | keyof Source, Value>;
/** The components that only one of them has, or that take something else. */
type Wrong = {
  [Name in Component]: Name extends keyof Declares & keyof Source ? (Takes<Declares[Name]> extends Takes<Source[Name]> ? never : Name) : Name;
}[Component];
export const wrong: { [Name in Wrong]: "differs" } = {};
