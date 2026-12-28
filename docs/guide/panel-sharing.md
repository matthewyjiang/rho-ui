---
title: Share a panel
---

A [custom panel](./custom-panels) can come from a Git repository, on GitHub or anywhere else `git` reaches.

## Install one

Open **Settings › Panels**, choose **Add…** and paste the repository's URL, such as `https://github.com/you/builds-panel`. Rho UI clones it into the panels folder of the computer it runs on, which needs `git`.

A panel's program runs as you and can do what you can. Read it before you add it.

Each panel's menu has **Remove…**, and **Update** if it came from a repository:

- **Update** gets the repository's newest version. If a file you changed is in the way, it changes nothing and says which. With two or more such panels, **Update all** at the top of the page does it for each.
- **Remove…** deletes the folder, with what the program keeps in it.

A private repository needs a key or a sign-in that `git` already has.

## Publish yours

Put the files at the top of a repository, `panel.json` among them:

```bash
cd ~/.config/rho-ui/panels/todo
git init
git add .
git commit -m "To do panel"
gh repo create todo-panel --public --source . --push
```

Before you do:

- **Leave out what the program keeps.** List it in `.gitignore`, as the starter does with `todos.db`. An update then leaves it alone too.
- **Keep secrets out.** Read a key from the user's own files or an environment variable, and say in the README which.
- **Name the program from the panel's folder**, as in `["python3", "todo.py"]`, since others' folders are elsewhere.
- **Think of Windows.** Add a [`windows` command](./panel-program#windows) if the usual one doesn't run there.
- **Say in the README** what the program needs, such as Python or a command-line tool.

You can go on working in the panels folder: it is an ordinary clone.
