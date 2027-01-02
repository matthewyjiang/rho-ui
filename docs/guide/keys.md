---
title: Keyboard shortcuts
---

On macOS, <kbd>Cmd</kbd> replaces <kbd>Ctrl</kbd>, and the menu bar lists them. A browser [keeps some](./browser#keyboard).

## App

| Key | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> | Command palette. <kbd>Escape</kbd> clears its search, then closes it |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> | Filter sessions. Arrows and <kbd>Enter</kbd> open one; <kbd>Shift</kbd>+<kbd>F10</kbd> or the menu key opens its menu |
| <kbd>Ctrl</kbd>+<kbd>L</kbd> | Focus the main prompt |
| <kbd>Alt</kbd>+<kbd>Left</kbd>, or <kbd>Cmd</kbd>+<kbd>[</kbd> on macOS | Back from a child session |
| <kbd>Ctrl</kbd>+<kbd>I</kbd> | Show or close the project's branch, folder and repository |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd> | New session (skips menu) |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Settings |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | Collapse or open the sidebar |
| <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>B</kbd> | Show or hide the right panel |
| <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Quit |

## Composer

| Key | Action |
| --- | --- |
| <kbd>Enter</kbd> | Send or steer, unless [set](./appearance#sending) to <kbd>Ctrl</kbd>+<kbd>Enter</kbd> |
| <kbd>Shift</kbd>+<kbd>Enter</kbd> or <kbd>Alt</kbd>+<kbd>Enter</kbd> | New line |
| <kbd>Alt</kbd>+<kbd>Enter</kbd>, in a turn | Send [after it](./steering#after-the-turn) |
| <kbd>Ctrl</kbd>+<kbd>V</kbd>, or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd> on any platform | Paste text, an image or a file |
| <kbd>/</kbd> at the start, or <kbd>$</kbd> anywhere | Complete a slash command or a skill |
| <kbd>@</kbd> | Attach an MCP resource |
| <kbd>Up</kbd>, <kbd>Down</kbd>, <kbd>Tab</kbd> | Move through and complete the menu |
| <kbd>Tab</kbd> in an empty box | Take the [suggested next message](./suggested-message), if one shows |
| <kbd>Escape</kbd> | Close the menu, cancel an unchanged edit or stop a [model handoff](./switching-models) |
| <kbd>Escape</kbd> twice | Stop the turn |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>L</kbd> | [Add the selection](./files-and-changes#add-to-prompt) |
| <kbd>Backspace</kbd> in an empty box | Remove the last attachment |

## Approvals, plans and questions

| Key | Action |
| --- | --- |
| <kbd>Tab</kbd> | Move from a new approval or plan to its answers. Until then, <kbd>Space</kbd> and <kbd>Enter</kbd> do nothing |
| <kbd>Up</kbd>, <kbd>Down</kbd>, <kbd>Page Up</kbd>, <kbd>Page Down</kbd> | Scroll a long command or plan until you <kbd>Tab</kbd> to the answers |
| <kbd>Escape</kbd> | Return to the composer, keeping your answers. Press <kbd>Escape</kbd> twice more to stop. Decline requests for secrets |

## Project window

| Key | Action |
| --- | --- |
| <kbd>Space</kbd> | Check the selected project, to start in several. In a typed path, it types a space |
| <kbd>Enter</kbd> | Start in the selected project and those checked. A lead's window checks it instead |

## Transcript

| Key | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Copy the selected text |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> | Select the clicked message (long replies in parts) |
| <kbd>Page Up</kbd>, <kbd>Page Down</kbd> | Scroll the transcript unless the composer scrolls |
| <kbd>Alt</kbd>+<kbd>Up</kbd>, <kbd>Alt</kbd>+<kbd>Down</kbd> | Previous or next turn |
| <kbd>Alt</kbd>+<kbd>U</kbd>, or <kbd>Cmd</kbd>+<kbd>Shift</kbd>+<kbd>U</kbd> on macOS | Next [waiting question](./replies) |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Find: <kbd>Enter</kbd> and <kbd>Shift</kbd>+<kbd>Enter</kbd> go through matches, <kbd>Escape</kbd> closes. With no session open: **Filter sessions** |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd> | Search conversations |

In the image viewer, <kbd>+</kbd>, <kbd>-</kbd>, <kbd>0</kbd> (fit) and <kbd>1</kbd> (full size) zoom; <kbd>Ctrl</kbd>+<kbd>C</kbd> copies the image; <kbd>Escape</kbd> closes it.

## Files

| Key | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>S</kbd> | Save the file the panel shows, except from a dialog or, off macOS, a terminal |
| <kbd>Tab</kbd> | Indent. <kbd>Escape</kbd> goes to the tree |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Find in the file. Off macOS, <kbd>Ctrl</kbd>+<kbd>H</kbd> replaces |

## Lists

<kbd>Tab</kbd> stops once per list: sidebar, Agents, Files, transcript folds, History and Shared. In History and Shared, <kbd>Page Up</kbd>/<kbd>Page Down</kbd> scroll; <kbd>Home</kbd>/<kbd>End</kbd> jump to either end. Elsewhere, arrows move, <kbd>Enter</kbd> or <kbd>Space</kbd> opens, <kbd>Escape</kbd> leaves. In the sidebar, <kbd>Alt</kbd>+<kbd>Up</kbd> or <kbd>Down</kbd> [moves the row](./session-list).

## Terminal

The terminal has [its own](./terminal-keys).
