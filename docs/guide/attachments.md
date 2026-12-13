---
title: Attachments
---

What the model gets depends on the file:

| File | Sent as |
| --- | --- |
| PNG, JPEG, GIF or WebP image | An image the model sees |
| Text file up to 200,000 characters | Its whole text |
| Anything else: a PDF, a binary, a longer text file | Its path, for the agent to read with its own tools |

On this machine a path points to the original. Changing the file changes what the agent can read. Files over 12 MiB go by path even if they're text or images. The message, including inline data and links, must fit in 16 MiB.

## Files on another machine

For a session on another machine, Rho UI uploads files that would go by path. The session must allow attachments and saving. Use a paired bridge or SSH. If the machine's Rho is [too old](./versions), [update it](./update-rho) or remove those files. Images and short text that fit still travel in the message.

Selecting a file or switching machines doesn't upload it. The transfer starts when the message is due to go, even for a message waiting for the current turn to end. Choose the original files, not symbolic links. Keep them in place and unchanged until transfer finishes. The agent gets generated paths on the session's machine, not the contents. Its usual permissions still apply. A separate sandbox may not see those paths.

- Cancel during upload stops the message, not a running turn. If any file fails, none of the message goes. Keep the app open to keep your draft. Reattach files that changed.
- If delivery is uncertain, check the conversation before sending again. A steer can be waiting for the model without having been used yet.
- Rho keeps completed batches until it discards or deletes the session, even if sending fails or you cancel just as the upload finishes. Sending again can leave another copy. A fork still refers to the original session's files.

A batch can contain up to 4,096 files. Storage includes filesystem overhead: 512 MiB per session, 1 GiB across sessions. Rho reserves 512 MiB of free space when admitting uploads. Only one batch can run per connection and four at once on a machine.

## MCP resources

Type `@` to attach a resource one of the session's MCP servers offers, such as a document or a database row. Rho UI reads the resource when you pick it, and the message can't be sent until the read is done.

- The model gets the resource's text under its URI, or a lone image as an image. Text beyond 200 KiB is cut off and says so, and binary parts are described rather than sent.
- A resource template, such as `docs://users/{id}`, goes into the message as text for you to fill in.
- Resources are offered only in an open session, not in a draft.
