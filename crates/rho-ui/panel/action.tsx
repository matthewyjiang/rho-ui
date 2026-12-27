// The states of an action, once for `Button`, `MenuItem`, `Dialog` and `Field`: busy until its promise settles, and what went
// wrong shown where the person looks.
import { cleanup, computed, context, host, signal, type Signal } from "nsh";
import { report } from "rho-ui/core";
import type { Press } from "rho-ui";

/** What a control is known by, and which rows are open around it. */
export interface Place {
  /** The name of what the place began with: a list, a row, a dialog or a control by itself. */
  name: () => string;
  /** The way from there to the control, by names. */
  id: () => string;
  /** Whether what the place began with left the view. */
  gone: Signal<boolean>;
  /** In a list, says from now on whether the item it is in now left that list, maybe for another. */
  left?: () => () => boolean;
  /** Whether `id` is a `List` item's own, so that of the row that draws it. */
  item?: boolean;
  open: Signal<ReadonlySet<string>>;
}

/** The actions of this panel that run. They go on when their control leaves the view. */
const running = signal<readonly { name: string; id: string; gone: Signal<boolean>; left?: () => boolean }[]>([]);

/**
 * Whether an action runs that `is` says yes to by its id, and that began where `where` is. One that began in what
 * left the view, or in an item that left its list, counts too: what has its name now is taken for that control.
 */
export const runs = (where: Place, is: (id: string) => boolean) =>
  running().some(({ name, id, gone, left }) => (gone === where.gone || ((gone() || left?.()) && name === where.name())) && is(id));

/**
 * The place that the controls below it share. A `List` draws another item in a row that scrolled away, so a row's place
 * goes by its item's id: what a control keeps for itself would turn up on that other item.
 */
export const Where = context<Place | null>(null);

/** The place of what is called `name`, in the one around it. */
export function within(name: () => string, around = Where()): Place {
  if (around) return { ...around, id: () => `${around.id()}/${name()}`, item: false };
  const gone = signal(false);
  cleanup(() => gone.set(true));
  return { name, id: () => "", gone, open: signal<ReadonlySet<string>>(new Set()) };
}

/** Where a failed action says why: at the panel's top, or in the dialog around it. */
export const Trouble = context<{ (): string; set: (why: string) => void }>(signal(""));

/** How many actions run that the person's presses began. */
let pressed = 0;

/** Opens a session, if they pressed something for it. */
export function openSession(id: string, machine?: string) {
  if (pressed) void host.call("session", { id, machine: machine ?? null });
  else report("openSession works only while something the user pressed is being done, as in `onPress`.");
}

/** The action of the control called `name`. */
export function action(name: () => string, press: () => Press | undefined, around = Where(), trouble = Trouble()) {
  const where = within(name, around);
  const going = () => runs(where, (id) => id === where.id());
  /** Does it, unless it runs. Whether it went well. */
  const run = async () => {
    if (going()) return false;
    // Its item may be another by the time it is done.
    const mine = { name: where.name(), id: where.id(), gone: where.gone, left: where.left?.() };
    trouble.set("");
    pressed++;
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
      pressed--;
      running.update((all) => all.filter((other) => other !== mine));
    }
  };
  return { busy: computed(going), run };
}
