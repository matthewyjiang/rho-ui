// What a view draws by condition and by value: nsh's own tags, which are names of its compiler and so can't be exported.
import type { JSX } from "nsh";
import { shown } from "rho-ui/words";
import type * as Panels from "rho-ui";

const Kept = (props: Parameters<typeof Panels.If>[0]) => (
  <If when={props.when} else={props.else as JSX.Element}>{props.children as JSX.Element}</If>
);

const Keyed = <T,>(props: Parameters<typeof Panels.Each<T>>[0]) => (
  <Each of={props.of} key={props.key}>{(item) => shown(props.children(item))}</Each>
);

export { Keyed as Each, Kept as If };
