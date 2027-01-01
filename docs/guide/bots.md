---
title: Bots
---

A bot's Rho chat is your chat with it in Rho. Work with it there to keep the noise out of its Discord channels. It is the same bot in both, with one memory.

When someone asks in a channel, the bot can look things up in its whole Rho chat and tell them. That includes command output and files it read there, not only your messages. It is told not to post passwords, keys or other secrets, but nothing filters them.

You can read a channel session in Rho UI and change its model, but you write in Discord, where everyone in the channel can see the conversation.

Each channel has its own model, and so does your Rho chat: changing one leaves the others as they are. Set a channel's in **Settings → Bots**, even before anyone writes there: nothing is posted to Discord. Until you do, a new channel starts on Rho's default. The list leaves out xAI's models, which can search X on their own.

In your Rho chat, a 👍 on “Should I do that?” counts as a yes. If Rho asks for permission or for confirmation before posting to Discord, a reaction can’t answer that prompt.

A reaction starts a turn just like a typed answer, even if the bot says nothing back. If the bot is already working, it reads the reaction at its next step. A different emoji replaces the first. Pick the same one again to take it back. Once the bot has read it, taking it back tells the bot you changed your mind but doesn’t undo any work.

When you reply, the bot gets the quoted text even if Rho has since summarized the conversation. You can quote your own messages too.

With several machines, you choose which one keeps the bot. A machine that supports multiple bots can add one even while another machine is still connecting.

**Settings → Bots** lists the selected machine's bots first, then those on other machines. One machine can keep several bots. Each has its own Rho chat and memory. Discord is optional. Even when two bots answer in the same channel, each has its own conversation there, account permissions and folders it can read. Deleting one bot leaves the others alone.

A bot’s look is shared by the machines that show it in Rho UI. Older versions of Rho UI show one of the six original faces instead.

When you change a look, clear **Update Discord picture** to keep a picture you uploaded to Discord. Renaming a bot doesn’t change its picture. If Discord asks Rho to wait, Rho saves your changes and tries the picture again later. When you first connect a bot, Rho uses its saved picture only if the Discord account has none.

The blue dot on a bot's row in the sidebar isn't only for unread messages: the bot may need you, or its last turn may have failed. The row shows that the bot is writing only if you had its chat open at some point in that turn.
