---
title: Custom panels
---

A custom panel is a tab of your own in the right panel: your builds, your team's tickets, a robot's battery. It has two parts. A **program** in any language gives the data, and a **view** in TypeScript draws it. There is nothing to install or build.

## Your first panel

The starter is a small to-do list. Copy it into [the panels folder](./files):

```bash
mkdir -p ~/.config/rho-ui/panels/todo
cd ~/.config/rho-ui/panels/todo
curl -fsSL https://github.com/matthewyjiang/rho-ui/archive/main.tar.gz |
  tar xz --strip-components=4 rho-ui-main/examples/panels/starter
```

On Windows, in PowerShell:

```powershell
mkdir $env:APPDATA\rho-ui\config\panels\todo
cd $env:APPDATA\rho-ui\config\panels\todo
curl.exe -fsSLo starter.tgz https://github.com/matthewyjiang/rho-ui/archive/main.tar.gz
tar xzf starter.tgz --strip-components=4 rho-ui-main/examples/panels/starter
del starter.tgz
```

The starter's program needs Python. Open **To do** in the right panel. Now change a word in `view.tsx` and save. The panel changes with it.

![The starter beside a session](/shots/panel-starter.webp)

## What is in the folder

The folder's name is the panel's. `panel.json` says what to show and what to run:

```json
{
  "$schema": "https://matthewyjiang.github.io/rho-ui/schemas/panel.json",
  "title": "To do",
  "icon": "list-checks",
  "command": ["python3", "todo.py"],
  "windows": ["py", "todo.py"],
  "components": 1
}
```

- **`$schema`** has your editor complete and check this file.
- **`icon`** is one of [the icons](./panel-components#icons) Rho UI has.
- **`command`** is the program and its arguments, run in the panel's folder. `./todo` is a program in that folder, and `python3` one on your PATH. No shell reads it, so `~` and `$HOME` mean nothing.
- **`windows`** is the command on Windows, if it differs.
- **`components`** is the [component](./panel-components) version the panel targets: 1, or 2 if it uses [`Markdown`](./panel-components#markdown). An older Rho UI shows which version the panel needs and tells you to update Rho UI.

`view.tsx` draws the data and asks the program to act:

```tsx
import { act, Button, data, Field, List, Panel, Row, signal } from "rho-ui";

type Todo = { id: number; title: string };

const todos = data<Todo[]>();
const title = signal("");

async function add() {
  // Empty at once: Enter and Add are two controls, and the next to-do can be typed meanwhile.
  const adding = title();
  title.set("");
  try {
    await act("add", { title: adding });
  } catch (error) {
    title.set(title() || adding);
    throw error;
  }
}

export default () => (
  <Panel>
    <Field label="New" value={title()} onChange={title.set} onSubmit={add} />
    <Button label="Add" disabled={!title()} onPress={add} />
    <List items={todos()} empty="Nothing to do.">
      {(todo) => (
        <Row
          title={todo().title}
          end={<Button label="Done" onPress={() => act("done", { id: todo().id })} />}
        />
      )}
    </List>
  </Panel>
);
```

`todo.py` keeps the list in a small database, as calls may run at the same time, and prints it as JSON. `tsconfig.json` lets your editor complete and check the view.

## Go on

- [The program](./panel-program): what it is asked, and how it answers.
- [The view](./panel-view): data, actions, and errors.
- [Components](./panel-components) and [controls](./panel-controls): what a view is made of.
- [Share a panel](./panel-sharing): install one from GitHub, or publish yours.

To have an agent write one, give it a link to this page and say what the panel should show.

## Where it runs

A panel's program runs as you, on the computer Rho UI runs on. In a browser, that is the computer that runs [`rho-ui serve`](./browser), and the panels are the ones in its folder. What you choose in a panel, such as a filter, is kept there too. If the app there is open as well, each shows the other's choices once it starts again, and the last one counts. A page opened from a [guest link](./guest-links) has no custom panels.

Only add panels you trust. Rho UI takes none from a project, but an agent that can write to your files can add one.
