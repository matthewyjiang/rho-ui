---
title: Attachments
---

What the model gets depends on the file:

| File | Sent as |
| --- | --- |
| PNG, JPEG, GIF or WebP image | An image the model sees |
| Text file up to 200,000 characters | Its whole text |
| Anything else, including PDFs and longer text | A path for the agent’s tools |

Local paths point to the original, including later changes. Files over 12 MiB always go by path. A draft kept after Rho UI quits holds only the path, so a file moved since has to be attached again. The message, including inline data and links, must fit in 16 MiB.

## Files on another machine

Rho UI uploads files that would go by path. In [a browser](./browser), so do files for the server’s machine. The session must allow attachments and saving. Use a paired bridge or SSH. If the machine’s Rho is [too old](./versions), [update it](./update-rho) or remove those files. Images and short text that fit still travel in the message.

Uploads start when the message is due to go, even for queued messages. Selecting files or switching machines doesn’t upload anything. Choose original files, not symbolic links, and leave them unchanged until transfer finishes. The agent gets generated paths on the session’s machine. Its usual permissions apply. A separate sandbox may not see those paths.

- Keep the app open until the upload ends: quitting stops it, and the message comes back unsent. Cancel stops the message, not a running turn. If any file fails, nothing goes. Reattach files that changed.
- If delivery is uncertain, check the conversation before resending. A steer may still be waiting for the model. Resending can leave another copy.
- Rho keeps completed batches, even after failed or cancelled delivery, until it discards or deletes the session. Forks still refer to the original files.

Up to 4,096 files per batch, one batch per connection and four at once per machine. Storage, including filesystem overhead: 512 MiB per session, 1 GiB total. Rho reserves 512 MiB free when admitting uploads.

## MCP resources

Type `@` in an open session (not a draft) to attach a resource from its MCP servers. Rho UI reads it immediately. Wait for the read to finish before sending.

The model gets text under the resource URI or a lone image. Text beyond 200 KiB is cut off and marked. Binary parts are described. Resource templates insert editable URI text.

## Videos in replies

A desktop reply can name a video relative to the session folder:

````md
```video
artifacts/preview.mp4
```
````

Play reads the current file on the session’s machine, following symbolic links even outside the folder. Sound uses your local default output, so unplugging headphones can switch to speakers.

Rho UI plays one clip at a time using system codecs. Linux needs x86-64, your distribution's FFmpeg 4 to 9 and libpulse; Fedora's and openSUSE's FFmpeg needs OpenH264.

Use self-contained MP4 with constant-rate H.264 (no reordered frames) and mono 48 kHz AAC-LC. Limits: 48 MiB, 30 seconds, 1920×1080 either way and 160 MiB decoded. Three seconds at 1080p24 exceeds the decoded limit.
