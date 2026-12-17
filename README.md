<img src="assets/icon.svg" width="64" height="64" alt="">

# Keely

Keyboard, seamlessly. A keyboard-first desktop client for WhatsApp, for personal and group chats, built with [Rune](https://github.com/anomalyco/rune).
Chats only: no status or communities. On macOS, calls run in the official WhatsApp app (see [Calls](#calls)).

> [!WARNING]
> Keely is an unofficial client, built on [whatsmeow](https://github.com/tulir/whatsmeow). It is not affiliated with or endorsed by WhatsApp or Meta. Using an unofficial client may break WhatsApp's Terms of Service and can get your account banned. Use it at your own risk.

## Install

Needs recent stable Rust (edition 2024) and Go 1.27 or later. On macOS, also the Xcode Command Line Tools (`xcode-select --install`). One command builds, installs and opens the app:

```sh
./install.sh
```

macOS: `~/Applications/Keely.app` (notifications need this bundle). Linux: the `keely` command and a menu entry. Run it again to update; you stay logged in.

Scan the QR code from your phone: WhatsApp → Linked devices → Link a device.

Session and chat history live in the app data folder (on macOS `~/Library/Application Support/keely`). Set `KEELY_DATA` to use another folder.

To bring in a [wacli](https://wacli.sh) archive of the same account, quit Keely and run `keely-bridge migrate-wacli` (`-wacli` names the store, `~/.wacli` by default). It copies the messages and their media files into Keely's data folder, and only reads wacli's store. Keely doesn't use the store afterwards.

## AI agents

`keely-bridge mcp` is an MCP server. Agents such as Claude Code can use it to read chats, search them, draft replies, and schedule messages, change them or cancel them. Drafts go to the chat's composer. A draft is sent only when you send it. A scheduled message goes out at its time.

```sh
claude mcp add keely -- "$HOME/Applications/Keely.app/Contents/MacOS/keely-bridge" mcp
```

On Linux the binary is `~/.local/share/keely/keely-bridge`. Add `-hide "Ibu,628123456789@s.whatsapp.net"` to keep chats away from the agent, by name or jid.

Add `-read-only` for automations that must only read. Keely then refuses every tool that changes something.

Add `-organize` to let the agent mark chats read or unread, archive and pin them. These changes reach your phone too, so they are off by default.

Reading chats and the scheduled list works while the app is closed. Everything else needs the app open.

The [keely skill](skills/keely/SKILL.md) teaches an agent how to use these tools well. To install it:

```sh
npx skills add akunbeben/keely --skill keely -g
```

Agents should connect through `keely-bridge mcp`. The `agent.sock` and `agent-ro.sock` files in the data folder are internal and may change.

## Needs reply

The overview and the `needs_reply` filter mark chats that seem to wait for your answer:

- In a personal chat, any new message marks it, unless the last one only closes the talk: an ack such as "ok thanks", a lone emoji, or a sticker.
- In a group, only a reply to you or a tag of you marks it.
- From someone you never wrote to, only a short question, a greeting, or your name marks it.

The words come from `reply-rules.json` in the data folder. Without the file, English defaults apply. Restart the app after you change it.

```json
{
  "acks": ["ok", "thanks", "got it"],
  "titles": ["bro", "sir"],
  "greetings": ["hi", "hello", "good (morning|evening)"],
  "names": ["sam", "sammy"]
}
```

- `acks`: words that close a talk when a message holds nothing else.
- `titles`: words that may follow an ack and still close it, as in "ok bro".
- `greetings`: openers from a stranger that want an answer.
- `names`: what people call you. The first word of your WhatsApp profile name always counts.

Each entry is a regular expression, matched as whole words and ignoring case. A list in the file replaces that default list, and lists you leave out keep their defaults. If the file is broken, the app shows an error and uses the defaults. To start, copy [examples/reply-rules.en.json](examples/reply-rules.en.json), which holds the English defaults, and edit it. [examples/reply-rules.id.json](examples/reply-rules.id.json) adds Indonesian.

## Themes

Keely can wear VS Code color themes. Click the palette at the bottom of the chat list, search for a theme such as `dracula`, press Enter, and click a result to add it. A link to an extension's page works too. Choose file reads a `.vsix` package or a theme's `.json` file.

Search and downloads use [Open VSX](https://open-vsx.org). A theme that is only in the VS Code Marketplace can be added from its `.vsix` file.

## Calls

macOS only, for personal chats. The call buttons at the top right of a chat open it in the official WhatsApp app, start the call there, and close WhatsApp's main window once the call window is up.

- The first call asks for Accessibility access: System Settings → Privacy & Security → Accessibility → Keely. After reinstalling, remove Keely from that list and allow it again.
- Without access, the chat only opens in WhatsApp. Start the call there.
- To get chat notifications from Keely only, turn off message and group notifications in WhatsApp (Settings → Notifications) and keep call notifications on.

## Keys

Vim style by default. Press `?` in the app for the full list.

Prefer the mouse? Press `?`, or click `help` at the bottom of the chat list, and choose Simple. Letters then always type, and a menu button shows on each chat and message under the pointer.

| Keys | Action |
| --- | --- |
| `j` `k`, `gg` `G`, `Ctrl-d` `Ctrl-u` | Move in the chat list or the open chat (counts work: `5j`) |
| `h` `l` | Chat list / open chat |
| `Enter` `o` | Open chat and type · open photo · play voice message · preview video or file (Quick Look on macOS) |
| `i` `a` | Type a message; `Esc` back to Normal. `↑` in an empty message edits your last one |
| `J` `K`, `n`, `Space Space` | Next / previous chat, next unread chat, the chat before this one |
| `L` | Peek: open the chat under the cursor without marking it read. Typing in it, or `L` again, reads it |
| `/` or `c` | Search chats, contacts and message text. Type a number with its country code to start a new chat |
| `Tab` `⇧Tab` | Filter the chat list: All, Unread, Reply, Groups |
| `yy`, `Space x` | Copy message, open its link |
| `r` `e` `f`, `dd`, `+` | Reply, edit, forward, delete, react to the selected message (`+` shows the emoji above it) |
| `v` | Pick several messages; `f`, `yy` and `dd` then act on all of them. `Esc` lets go |
| `Space b`, `Space B` | Save the message, show saved messages |
| `Space g` | Media, documents and links of the chat (`Tab` changes part) |
| `u` or `⌘Z` | Take back the message just sent, for 5 seconds |
| `p` `u` `s`, `dd`, `Space a` | Pin, mark unread, archive, delete the chat under the cursor; show the archive |
| `Space m` `Space h` `Space z` | Mute, mark as handled, remind me later (see [Yours alone](#yours-alone)) |
| `Space f` | Attach photos, videos or files. Pasting a picture or copied files attaches them too |
| `Space t`, `Space T` | Schedule the message, show scheduled messages |
| `Space d` | Drop the reply, edit and files in the composer. `Esc` never drops files |
| `Space s` | Sensor for screen sharing: blur chat text and pictures |
| `Space c` | Themes; `x` removes one |
| `gh` | Overview |
| `Esc` | Step back: out of typing, a reply, a view, the search, then close the open chat. Its draft and files stay |

A key that waits for another, such as `Space`, shows what can follow it.

These work in both styles, also while typing: `⌘K` search, `⌘N` new chat, `⌘U` attach, `⌘1`…`⌘9` open a chat, `⌘[` `⌘]` previous and next chat, `⌘/` help, `Ctrl+Tab` the chat before this one. Off macOS they take Ctrl, in the Simple style only.

Deleting a chat or a message, sending a scheduled message now and logging out ask first, in the row, under the message or in place of the button they are about. `y` says yes (`m` or `e` for a message: for me, for everyone), `Esc` says no.

Right-click a message or a chat for the same actions.

In a group, type `@` to tag someone (`Tab` picks). Groups and photos from before this version are missing or show as text. Log out (`?` → Log out) and scan again to sync them as photos.

## Yours alone

Some things are Keely's own and never reach WhatsApp or your phone. They live in `local.json` in the data folder.

- **Mute** (`Space m`): the chat posts no notification and doesn't count on the Dock icon.
- **Handled** (`Space h`): the chat leaves the Reply filter until a newer message comes.
- **Remind me** (`Space z`, then a time): the chat shows a bell with the time, and comes back to Reply then, with a notification. `Space Z` lists every reminder; `x` removes one.
- **Saved replies**: type `/+pagi pagi mas, izin update` and press Enter to save one. Type `/pagi` to use it, `/-pagi` to remove it.
- **Mentions**: a chat where someone tags you, or answers you in a group, shows `@` until you open it, and has its own filter. A tag rings even in a muted chat.
- **Watched words**: type `/watch invoice` and press Enter. A message with that word rings even in a muted chat. `/unwatch invoice` stops it.
- **Quiet hours**: `/quiet 22-7` posts no notifications from 22.00 to 07.00. `/quiet off` ends it. A moon shows at the bottom of the chat list meanwhile.
- **Saved messages** (`Space b`): kept in a list to come back to. `Space z` on a message saves it with a reminder.
- **No answer yet**: the overview lists chats where you asked something a day ago or more and nobody answered. `Space h` dismisses one.
- **Undo send**: a text message waits 5 seconds before it goes. `/undo off` sends at once. A message still waiting when the app closes comes back as a draft.

## License

MIT. See [LICENSE](LICENSE). The bridge uses [whatsmeow](https://github.com/tulir/whatsmeow), licensed under MPL-2.0.
