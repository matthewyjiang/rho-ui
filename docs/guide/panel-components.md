---
title: Panel components
---

What shows things in a [panel's view](./panel-view). What takes a press or text is on [Panel controls](./panel-controls). They all have Rho UI's own look, follow its theme and fit a phone. Pictures and colors of your own aren't possible, but a `Row` and a `Text` have a `tone`: `"muted"`, `"info"`, `"success"`, `"warning"` or `"danger"`.

![A list of builds below tabs and a toolbar](/shots/panel-gallery.webp)

This is [the gallery](https://github.com/matthewyjiang/rho-ui/tree/main/examples/panels/gallery), an example that uses them all. The examples here use this data:

```tsx
import { act, Button, data, Footer, List, Markdown, MenuItem, Notice, Panel, Row, signal, Text, Toolbar } from "rho-ui";

type Job = { id: string; name: string; branch: string; log: string; minutes: number; failed: boolean };

const jobs = data<Job[]>();
const saved = signal(false);
```

## Panel, Toolbar and Footer

`Panel` holds everything. A `Toolbar` stays at its top and a `Footer` at its bottom while the rest scrolls. A toolbar's `end?` is for controls at the far end.

```tsx
<Panel>
  <Toolbar end={<Button icon="refresh-cw" name="Refresh" onPress={() => act("refresh")} />}>
    <Text strong>Builds</Text>
  </Toolbar>
  <Text>{jobs().length} builds</Text>
  <Footer>
    <Text tone="muted">From ci.example.com</Text>
  </Footer>
</Panel>
```

## Text

`tone?`, `strong?`. It can be selected and copied.

```tsx
<Text strong>Nightly</Text>
```

## Markdown

Renders `text` as GitHub-flavored Markdown: headings, lists, tables, quotes and code, with syntax highlighting for languages Rho UI knows. The text can be selected and copied. Links open as with [`openLink`](./panel-view#links-sessions-and-the-clipboard). Images don't load and show their alt text instead.

```tsx
<Markdown text={jobs()[0].log} />
```

Very long text can freeze the page while rendering (about half a second for 100 KB, two seconds for 500 KB), so show an excerpt or split it up.

## List

- `items`: what to list.
- `empty`: what it says without any.
- `id`: what tells one item from another. Leave it out if each has an `id` of its own.
- Inside it, a function that draws one item. It gets a function too: `job()` is the item as it is now.

```tsx
<List items={jobs()} id={(job) => job.id} empty="No builds.">
  {(job) => <Row title={job().name} />}
</List>
```

A list keeps its place when its data changes. Within one item, give each control a different `label` or `name`, and each `Row` a different `title`, so the list can tell them apart.

A long list uses a row again for another item. So keep what is typed in a row in a `signal` outside the list, by the item's id, as the gallery does with its notes.

A list written with `.map(…)` is drawn anew when its data changes. `List` and [`Each`](./panel-view#conditions) keep their parts.

## Row

- `title`, and `detail?` after it, or below it in a narrow panel.
- `icon?`, in the color of `tone?`. `state?` is a word for what they say, for screen readers and as a tooltip.
- `note?`: a few words at the end, such as a time.
- `end?`: a control at the end.
- `menu?`: `MenuItem`s, for a [menu](./panel-controls#menu) of its own.
- Inside it, what it opens to when pressed.
- `open?` and `onOpen?`, if the view decides which row is open, for example from a `saved` value.

```tsx
<List items={jobs()} empty="No builds.">
  {(job) => (
    <Row
      title={job().name}
      detail={job().branch}
      icon={job().failed ? "circle-x" : "circle-check"}
      tone={job().failed ? "danger" : "success"}
      state={job().failed ? "Failed" : "Passed"}
      note={`${job().minutes} min`}
      menu={<MenuItem label="Retry" onPress={() => act("retry", { id: job().id })} />}
    >
      <Text>{job().log}</Text>
    </Row>
  )}
</List>
```

## Icons

An `icon` is a name such as `"circle-check"`, as [Lucide](https://lucide.dev/icons) has it. Rho UI has about 240 of them. Your editor lists them, and marks a name that isn't one. For an unknown name, the panel says that Rho UI has no such icon, and goes on without it.

## Notice

`tone?`: `"info"` unless you say otherwise, `"success"`, `"warning"` or `"danger"`. With `onClose?` it can be closed. An action that fails shows one by itself.

```tsx
{saved() && (
  <Notice tone="success" onClose={() => saved.set(false)}>
    Saved.
  </Notice>
)}
```
