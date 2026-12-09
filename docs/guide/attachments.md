---
title: Attachments
---

What the model gets depends on the file:

| File | Sent as |
| --- | --- |
| PNG, JPEG, GIF or WebP image | An image the model sees |
| Text file up to 200,000 characters | Its whole text |
| Anything else: a PDF, a binary, a longer text file | Its path, for the agent to read with its own tools |

- **One message carries at most 16 MiB of attachments**, as the daemon reads a message as one line of up to 16 MiB.
- **A session on a remote machine can't take files that would go by path**, since the path is on this machine.

## MCP resources

Type `@` to attach a resource one of the session's MCP servers offers, such as a document or a database row. Rho UI reads the resource when you pick it, and the message can't be sent until the read is done.

- The model gets the resource's text under its URI, or a lone image as an image. Text beyond 200 KiB is cut off and says so, and binary parts are described rather than sent.
- A resource template, such as `docs://users/{id}`, goes into the message as text for you to fill in.
- Resources are offered only in an open session, not in a draft.
