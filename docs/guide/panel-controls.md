---
title: Panel controls
---

What takes a press or text in a [panel's view](./panel-view). A control shows the value you give it and tells you of a change, so keep the value in a `signal`.

The examples here use these:

```tsx
import { act, Button, Checkbox, data, Dialog, Field, Menu, MenuItem, MenuLine, Search, Segmented, Select, signal, Switch, Tabs, Text, Toolbar } from "rho-ui";

const settings = data<{ nightly: boolean }>();
const asking = signal(false);
const text = signal("");
const show = signal("All");
const mine = signal(false);
```

## Button

`label?`, `icon?`, `look?` (`"primary"`, `"outline"`, `"ghost"` or `"danger"`), `disabled?`, `onPress`. One with only an icon needs a `name`, for screen readers.

```tsx
<Button label="Deploy" look="primary" onPress={() => act("deploy")} />
<Button icon="refresh-cw" name="Refresh" look="ghost" onPress={() => act("refresh")} />
```

If `onPress` returns a promise, as `act` does, the button is busy until it settles, and shows its error. Menu items and dialogs do the same. Rho UI knows a control by its `name` or `label`: give each its own, also across tabs and dialogs, or one looks busy for the other.

## Dialog

`open`, `title`, `onClose`, and `confirm?` with a `label`, `danger?`, `disabled?` and `onPress`. It closes once `onPress` is done. If that fails, it stays open and says why.

```tsx
<Button label="Delete…" look="danger" onPress={() => asking.set(true)} />
<Dialog
  open={asking()}
  title="Delete the build?"
  onClose={() => asking.set(false)}
  confirm={{ label: "Delete", danger: true, onPress: () => act("delete") }}
>
  <Text>Its logs go too.</Text>
</Dialog>
```

![A dialog that asks for a title](/shots/panel-dialog.webp)

## Menu

`label?`, `icon?`, `name?`. Inside it, `MenuItem`s (`label`, `icon?`, `checked?`, `disabled?`, `danger?`, `onPress`) with a `MenuLine` between groups.

```tsx
<Menu icon="ellipsis" name="More">
  <MenuItem label="Only mine" checked={mine()} onPress={() => mine.set(!mine())} />
  <MenuLine />
  <MenuItem label="Stop all" icon="square" danger onPress={() => act("stop-all")} />
</Menu>
```

## Field and Search

`Field`: `label`, `value`, `onChange`, `placeholder?`, `lines?` for a taller one, `error?`, `disabled?`, `onSubmit?`. `Search`: `value`, `placeholder`, `onChange`.

`onSubmit` is what Enter does, unless the field is empty. In a field with `lines`, Shift+Enter starts a line, and Enter follows [**Send with**](./appearance) in Settings: with Ctrl+Enter there, a phone needs a button that sends.

```tsx
<Field label="Reply" lines={4} value={text()} onChange={text.set} onSubmit={() => act("reply", { text: text() })} />
<Toolbar>
  <Search placeholder="Filter builds" value={text()} onChange={text.set} />
</Toolbar>
```

## Segmented, Select and Tabs

One of a few choices: `choices`, `value`, `onChange`, `label?`. `Segmented` shows all of them, `Select` opens a list, and `Tabs` are for the parts of a panel. A choice is its text, or `{ value, label }` where the two differ.

```tsx
<Segmented choices={["All", "Failed"]} value={show()} onChange={show.set} />
<Select label="Show" choices={["All", "Failed"]} value={show()} onChange={show.set} />
<Tabs choices={["All", "Failed"]} value={show()} onChange={show.set} />
```

## Checkbox and Switch

`label`, `checked`, `onChange`, `disabled?`. Use a `Switch` for what takes effect at once.

```tsx
<Checkbox label="Only mine" checked={mine()} onChange={mine.set} />
<Switch label="Nightly builds" checked={settings().nightly} onChange={(on) => act("nightly", { on })} />
```
