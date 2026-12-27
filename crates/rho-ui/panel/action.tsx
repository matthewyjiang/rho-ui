// The states of an action, once for `Button`, `MenuItem` and `Dialog`: busy until its promise settles, and what went
// wrong shown where the person looks.
import { cleanup, computed, context, signal, type Signal } from "nsh";
import type { Press } from "rho-ui";

type Names = Signal<ReadonlySet<string>>;

/** Adds `name` to `names`, or takes it out. */
export function put(names: Names, name: string, on: boolean) {
  const next = new Set(names());
  if (on) next.add(name);
  else next.delete(name);
  names.set(next);
}

/** A control outside every other's place, or a list, with all that is in it. */
interface Home {
  /** Whether it left the view. */
  gone: boolean;
}

/** What a control is known by, and which rows are open around it. */
export interface Place {
  id: () => string;
  home: Home;
  /** Whether `id` is a `List` item's own, so that of the row that draws it. */
  item?: boolean;
  open: Names;
}

/** The actions of this panel that run. They go on when their control leaves the view. */
const running = signal<readonly { id: string; home: Home }[]>([]);

/**
 * Whether an action runs that `is` says yes to by its id, and that began in `where`'s home. One whose home is gone
 * counts too: what has its name now is that control, back in view.
 */
export const runs = (where: Place, is: (id: string) => boolean) =>
  running().some(({ id, home }) => (home === where.home || home.gone) && is(id));

/**
 * The place that the controls below it share. A `List` draws another item in a row that scrolled away, so a row's place
 * goes by its item's id: what a control keeps for itself would turn up on that other item.
 */
export const Where = context<Place | null>(null);

/** The place of what is called `name`, in the one around it. */
export function within(name: () => string, around = Where()): Place {
  if (around) return { ...around, id: () => `${around.id()}/${name()}`, item: false };
  // Its label may change while it is busy.
  const first = name();
  const home = { gone: false };
  cleanup(() => {
    home.gone = true;
    running.update((all) => [...all]);
  });
  return { id: () => first, home, open: signal<ReadonlySet<string>>(new Set()) };
}

/** Where a failed action says why: at the panel's top, or in the dialog around it. */
export const Trouble = context<{ (): string; set: (why: string) => void }>(signal(""));

/** The action of the control called `name`. */
export function action(name: () => string, press: () => Press | undefined, around = Where(), trouble = Trouble()) {
  const where = within(name, around);
  const going = () => runs(where, (id) => id === where.id());
  /** Does it, unless it runs. Whether it went well. */
  const run = async () => {
    if (going()) return false;
    // Its item may be another by the time it is done.
    const mine = { id: where.id(), home: where.home };
    trouble.set("");
    try {
      const work = press()?.();
      if (work) {
        running.update((all) => [...all, mine]);
        await work;
      }
      return true;
    } catch (error) {
      trouble.set(error instanceof Object && "message" in error ? String(error.message) : String(error));
      return false;
    } finally {
      running.update((all) => all.filter((other) => other !== mine));
    }
  };
  return { busy: computed(going), run };
}
