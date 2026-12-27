// The states of an action, once for `Button`, `MenuItem` and `Dialog`: busy until its promise settles, and what went
// wrong shown where the person looks.
import { computed, context, signal, type Signal } from "nsh";
import type { Press } from "rho-ui";

type Names = Signal<ReadonlySet<string>>;

/** Adds `name` to `names`, or takes it out. */
export function put(names: Names, name: string, on: boolean) {
  const next = new Set(names());
  if (on) next.add(name);
  else next.delete(name);
  names.set(next);
}

/** Where controls keep what they remember, by name. */
export interface Place {
  id: () => string;
  /** Whether `id` is a `List` item's own, so that of the row that draws it. */
  item?: boolean;
  /** The actions that run. */
  busy: Names;
  /** The rows that are open. */
  open: Names;
}

export const place = (): Place => ({ id: () => "", busy: signal<ReadonlySet<string>>(new Set()), open: signal<ReadonlySet<string>>(new Set()) });

/**
 * The place that the controls below it share. Without one each keeps its own. A `List` draws another item in a row that scrolled away, so a row's place goes by
 * its item's id: what a control keeps for itself would turn up on that other item.
 */
export const Where = context<Place | null>(null);

/** Where a failed action says why: at the panel's top, or in the dialog around it. */
export const Trouble = context<{ (): string; set: (why: string) => void }>(signal(""));

/** The action of the control called `name`. */
export function action(name: () => string, press: () => Press | undefined, shared = Where(), trouble = Trouble()) {
  const where = shared ?? place();
  const key = () => (shared ? `${where.id()}/${name()}` : "");
  const busy = computed(() => where.busy().has(key()));
  /** Does it, unless it runs. Whether it went well. */
  const run = async () => {
    // Its item may be another by the time it is done.
    const mine = key();
    if (where.busy().has(mine)) return false;
    trouble.set("");
    try {
      const going = press()?.();
      if (going) {
        put(where.busy, mine, true);
        await going;
      }
      return true;
    } catch (error) {
      trouble.set(error instanceof Object && "message" in error ? String(error.message) : String(error));
      return false;
    } finally {
      put(where.busy, mine, false);
    }
  };
  return { busy, run };
}
