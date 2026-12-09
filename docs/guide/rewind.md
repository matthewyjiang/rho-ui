---
title: Rewind
---

Rewind takes the conversation back to a message and puts your files back as they were before it. Rho takes a checkpoint each turn, so a rewind undoes what that message's turn and every later turn changed.

- **Rewound files can't be brought back.**
- **Only file edits Rho checkpointed go back.** What commands, subagents and other tools did stays done. The rewind names them before you confirm, and each row in **History** lists them under "also ran".
- **A file that changed since those turns stays as it is**, whoever changed it. The other files go back, but the conversation then stays where it was.
- **If the conversation moves on before you confirm**, as when another client's turn ends, Rho UI asks again with the rewind as it then stands.

To go back without touching files, [edit or branch](./branches) instead.
