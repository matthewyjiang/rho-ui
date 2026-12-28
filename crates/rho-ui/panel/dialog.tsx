// A question or a form over the panel, in the panel's own box.
import { cleanup, computed, context, Scroll, signal, Text, View } from "nsh";
import { Dialog as Base } from "nsh/base";
import { action, Trouble, Where, within, type Place } from "rho-ui/action";
import { Column, Drawing } from "rho-ui/button";
import { Cross, Notice } from "rho-ui/notice";
import { shown } from "rho-ui/words";
import type * as Panels from "rho-ui";

type Props = Parameters<typeof Panels.Dialog>[0];

/** The dialog around a field: Enter in the field confirms it, and Escape closes it. */
export const Asking = context<{ confirm?: () => void; close: () => void } | null>(null);

/** Of each dialog, by its place: whether it is on screen, and how often the user closed it. */
const dialogs = new Map<string, { shown: boolean; closes: number }>();

export function Dialog(props: Props) {
  // nsh draws the box anew when what this reads changes, also when it stays true, as `!!form()` does while a field writes to `form`.
  const open = computed(() => props.open);
  const where = within(() => props.title);
  const kept = () => {
    const place = `${where.name()}/${where.id()}`;
    let dialog = dialogs.get(place);
    if (!dialog) dialogs.set(place, (dialog = { shown: false, closes: 0 }));
    return dialog;
  };
  // Of the box on screen, whose title may change.
  let dialog = kept();
  const close = () => { dialog.closes++; props.onClose(); };
  return (
    <Base open={open()} animation="fade" onOpenChange={({ open }) => { if (!open) close(); }}
      accessibilityLabel={props.title} role={props.confirm ? "alertdialog" : "dialog"}
      class="flex-1 px-4 pt-4" style={{ paddingBottom: "calc(env(keyboard-inset-height) + 16px)" }}>
      <Column><Opened {...props} onClose={close} where={where} dialog={(dialog = kept())} /></Column>
    </Base>
  );
}

/** Made anew each time the dialog opens, so nothing of the last time is left in it but an action that still runs. */
function Opened(props: Props & { where: Place; dialog: { shown: boolean; closes: number } }) {
  const said = signal("");
  const behind = Trouble();
  const { dialog } = props;
  let shut = false;
  dialog.shown = true;
  cleanup(() => { shut = true; dialog.shown = false; });
  // An action goes on when the dialog is closed, and what went wrong then shows on the panel.
  const trouble = Object.assign(() => said(), { set: (why: string) => (shut ? behind : said).set(why) });
  const { busy, run } = action(() => "confirm", () => props.confirm?.onPress, props.where, trouble);
  const confirm = async () => {
    const { closes } = dialog;
    if (!props.confirm || props.confirm.disabled || !await run()) return;
    // The view may have drawn it anew meanwhile, but one that was opened again stays.
    if (dialog.shown && dialog.closes === closes) props.onClose();
  };
  return (
    <>
      <View class="absolute inset-0 bg-overlay" onPress={() => props.onClose()} focusable={false} accessible={false} />
      {/* Kit's place, a tenth of the height from the top. This gives way first where there is little room. */}
      <View class="pointer-events-none shrink-[1000] basis-[8%]" />
      <View class="min-h-0 w-full max-w-[448px] shrink gap-4 self-center rounded-(--radius-lg) border border-border bg-background py-4 shadow-lg">
        <Text role="header" class="px-4 pr-10 text-base font-semibold leading-[1.25] text-foreground">{props.title}</Text>
        {!!said() && <View class="shrink-0 px-4"><Notice tone="danger" onClose={() => said.set("")}>{said()}</Notice></View>}
        <Trouble.Provider value={trouble}>
          <Where.Provider value={null}>
            <Asking.Provider value={{ confirm: props.confirm && confirm, close: () => props.onClose() }}>
              {/* The padding leaves a control's focus ring its room. */}
              <Scroll class="-my-1 shrink" contentClass="gap-3 px-4 py-1">
                {shown(props.children)}
              </Scroll>
            </Asking.Provider>
          </Where.Provider>
        </Trouble.Provider>
        {props.confirm ? (
          <View class="shrink-0 flex-row flex-wrap justify-end gap-2 px-4">
            <Drawing look="outline" label="Cancel" onPress={() => props.onClose()} />
            <Drawing look={props.confirm.danger ? "danger" : "primary"} label={props.confirm.label} disabled={props.confirm.disabled} busy={busy()} onPress={confirm} />
          </View>
        ) : <Cross class="absolute right-2.5 top-3 min-h-(--finger) min-w-(--finger)" onPress={() => props.onClose()} />}
      </View>
    </>
  );
}
