---
title: A panel's view
---

`view.tsx` draws a [custom panel](./custom-panels). Its default export is a component. It can only import from `rho-ui`, not packages or local files. No build step: a saved edit shows at once.

## Data

```tsx
import { act, Button, Checkbox, computed, copy, data, Each, Field, List, now, openLink, openSession, Panel, read, Row, saved, signal, Text } from "rho-ui";

type Job = { id: string; name: string; state: "running" | "failed"; started: number };

const jobs = data<Job[]>();
const onlyFailed = saved("only-failed", false);
const failed = computed(() => jobs().filter((job) => job.state === "failed"));
const log = signal({ id: "", text: "" });

async function showLog(id: string) {
  log.set({ id, text: await read("log", { id }) });
}

export default () => (
  <Panel>
    <Checkbox label={`Only the ${failed().length} failed`} checked={onlyFailed()} onChange={onlyFailed.set} />
    <List items={onlyFailed() ? failed() : jobs()} empty="No builds.">
      {(job) => (
        <Row title={job().name} note={`${Math.floor((now() - job().started) / 60)} min`}>
          <Button label="Show log" onPress={() => showLog(job().id)} />
          <Text>{log().id === job().id ? log().text : ""}</Text>
        </Row>
      )}
    </List>
  </Panel>
);
```

- **`data<T>()`** is what `show` last gave. Call what it returns to read it: `jobs()`.
- **`now()`** is the time in Unix seconds. What uses it stays current.
- **`signal(value)`** holds what the view itself remembers until the panel closes. `log()` reads it and `log.set(…)` changes it.
- **`saved(name, value)`** is a signal that stays when the panel closes and Rho UI restarts, for choices, such as a filter, and unsent text. **Remove…** in Settings deletes it. Call `set` before slow work, which closing cuts off.
- **`computed(…)`** is a value made from others.

What reads one of these is drawn again when it changes. So read them where you draw or in a `computed`, not at the top of the file, where a `saved` still has its default.

## Actions

`act(name, args)` and `read(name, args)` ask the [program](./panel-program) and return a promise of its answer.

```tsx
<Button label="Retry all" onPress={() => act("retry", { ids: failed().map((job) => job.id) })} />
```

If `onPress` returns a promise, the button is busy until it settles, and an error shows at the top of the panel.

## Conditions

```tsx
const reason = signal("");

const Reason = () => <>{failed().length > 0 && <Field label="Reason" value={reason()} onChange={reason.set} />}</>;
```

A part behind `&&` stays while the condition holds, so typing isn't lost when new data comes in.

**A form for an item also stays when you pick another item**, with the first one's text. Save would write that to the second. `Each` makes a new form for each `key`:

```tsx
const picked = signal<Job | null>(null);

const Edit = (props: { item: Job }) => {
  const { id, name } = props.item;
  const text = signal(name);
  return <Field label="Name" value={text()} onChange={text.set} onSubmit={() => act("rename", { id, name: text() })} />;
};
```

```tsx
<Each of={picked() ? [picked()!] : []} key={(item) => item.id}>
  {(item) => <Edit item={item()} />}
</Each>
```

`key` goes on `Each`, not on the part as in React. Read the id and the text together, once, as `Edit` does. Then a save always goes to the item the text came from.

After `||` or `??`, in a function of your own such as `{form()}`, or stored in a variable, `&&` doesn't keep the part. Use `<If when={…} else={…}>` there.

## Links, sessions and the clipboard

```tsx
<Button icon="external-link" name="Open the build" onPress={() => openLink(`https://ci.example.com/${jobs()[0].id}`)} />
<Button icon="copy" name="Copy the log" onPress={() => copy(log().text)} />
<Button label="Fix it" onPress={async () => openSession((await act<{ id: string }>("fix")).id)} />
```

- **`openLink(url)`** opens an `https:`, `http:` or `mailto:` address in the browser of whoever looks at the panel. A program must not open one itself: with [`rho-ui serve`](./browser), it would open on the server's computer.
- **`openSession(id, machine?)`** opens a session, only from an `onPress` or `onSubmit`, also after an awaited `act`. `machine` is its name in Rho UI, or else the program's computer. The panel shows beside it, except on phones, in narrow windows or with `"showInOpenedSession": false` in `panel.json`.
- **`copy(text)`** puts text on their clipboard. A panel can't read the clipboard.

## In your editor

Rho UI keeps the types of its components in `panels/.rho-ui`. A `tsconfig.json` in the panel's folder uses them:

```json
{ "extends": "../.rho-ui/tsconfig.json" }
```

VS Code, and any editor with TypeScript, completes components and marks mistakes. To check a panel in a terminal, run `npx -p typescript tsc` in its folder.

## When something is wrong

- **`panel.json` or `view.tsx` doesn't read.** The panel says why, and on which line the syntax is wrong.
- **The view fails as it runs.** The panel shows the error, without a line.
- **The program fails.** The panel shows its error, and keeps the last data.
