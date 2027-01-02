// Formatted text, as Rho UI draws it. nsh colors no code here: some code, such as `i++ /* next */` in JavaScript, would
// have it never end. Rho UI does (`src/highlight.rs`), and shows the code without colors until then.
import { computed, host, Scroll, signal, Text, View } from "nsh";
import { TextView } from "nsh/base";
import { Trouble } from "rho-ui/action";
import { looks, openLink } from "rho-ui/core";
import type * as Panels from "rho-ui";

const CLASSES = {
  root: "text-sm leading-[1.5] text-foreground",
  heading1: "text-xl leading-[1.4]", heading2: "text-lg leading-[1.4]", heading3: "text-base leading-[1.4]",
  heading4: "text-sm leading-[1.5]", heading5: "text-sm leading-[1.5]", heading6: "text-sm leading-[1.5] text-muted-foreground",
  link: "text-link decoration-link", code: "bg-code px-1 text-[0.8125rem]", blockquote: "border-border text-muted-foreground",
  tableGrid: "border-border", tableCell: "border-border text-sm", tableHeaderCell: "bg-code", rule: "border-border",
  // nsh's box is for larger text: this one is level with ours, which starts where a bullet's does.
  taskMarker: "size-3.5 mt-[0.21875rem] -mr-0.5",
  taskMarkerChecked: "bg-check border-check text-check-foreground",
};

/** Pieces of the code in order, each with its color if it has one. */
type Pieces = readonly (readonly [text: string, color: string | null])[];

function Code(props: { code: string; language?: string }) {
  const colored = signal<{ code: string; pieces: Pieces }>({ code: "", pieces: [] });
  let asked = 0;
  const ask = computed(() => {
    looks();
    const { code, language } = props;
    const mine = ++asked;
    if (language) {
      host.call("highlight", { language, code }).then((pieces) => {
        if (mine === asked) colored.set({ code, pieces: pieces as unknown as Pieces });
      }, () => {});
    }
    return code;
  });
  // Code that grows keeps the colors it has.
  const pieces = computed((): Pieces => {
    const code = ask(), { code: known, pieces } = colored();
    return known && code.startsWith(known) ? [...pieces, [code.slice(known.length), null]] : [[code, null]];
  });
  return (
    <View class="rounded-(--radius) bg-code">
      <Scroll horizontal contentClass="px-3 py-2">
        <Text class="select-text font-mono text-[0.8125rem] leading-[1.5] text-foreground">
          {pieces().map(([text, color]) => (color ? <Text style={{ color }}>{text}</Text> : text))}
        </Text>
      </Scroll>
    </View>
  );
}

export function Markdown(props: Parameters<typeof Panels.Markdown>[0]) {
  const trouble = Trouble();
  const open = (url: string) => {
    // A place in the text itself.
    if (url.startsWith("#")) return;
    trouble.set("");
    try { openLink(url); } catch (error) { trouble.set((error as Error).message); }
  };
  return (
    <TextView
      markdown={props.text} selectable classes={CLASSES}
      // A picture's address would tell its server who looks. Its words show instead.
      options={{ images: false, math: false, streaming: true }}
      renderCodeBlock={(block) => <Code code={block.code} language={block.language} />}
      onLinkPress={({ url }) => open(url)}
    />
  );
}
