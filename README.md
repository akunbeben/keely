<img src="assets/icon.svg" width="64" height="64" alt="">

# Keely

A keyboard-first desktop client for WhatsApp, built with [Rune](https://github.com/anomalyco/rune). Personal and group chats only.

It stays light: a native app with no browser inside, no CPU while idle, and photos and pictures decoded only when they're on screen. The WhatsApp bridge runs in about 25 MB.

> [!WARNING]
> Keely is an unofficial client, built on [whatsmeow](https://github.com/tulir/whatsmeow). It is not affiliated with WhatsApp or Meta, and using it may break WhatsApp's Terms of Service and get your account banned.

## Install

Needs Rust (edition 2024), Go 1.27+, and on macOS the Xcode Command Line Tools.

```sh
./install.sh
```

Run it again to update. Then link your account: WhatsApp on your phone → **Linked devices → Link a device**, and scan the QR code.

Data lives in `~/Library/Application Support/keely` on macOS, or `KEELY_DATA` if set.

## Use

Press `?` for every shortcut, and to switch between the Vim and Simple keyboard styles.

Mutes, reminders, saved replies and quiet hours stay on this device, in `local.json`. Pin, archive and delete reach your phone.

**Needs reply.** The words that decide which chats wait for your answer come from `reply-rules.json` in the data folder. Copy [the English](examples/reply-rules.en.json) or [Indonesian](examples/reply-rules.id.json) example to start.

**Calls** (macOS) open in the official WhatsApp app and need Accessibility access for Keely: System Settings → Privacy & Security → Accessibility.

## AI agents

`keely-bridge mcp` lets agents read chats and draft replies. A draft is sent only when you send it.

```sh
claude mcp add keely -- "$HOME/Applications/Keely.app/Contents/MacOS/keely-bridge" mcp
```

Add `-hide "Name,jid"` to keep chats from the agent, `-read-only` to refuse changes, `-organize` to let it pin, archive and mark chats, or `-react` to let it react to messages. The [keely skill](skills/keely/SKILL.md) teaches an agent to use the tools: `npx skills add akunbeben/keely --skill keely -g`.

## License

MIT. The bridge uses [whatsmeow](https://github.com/tulir/whatsmeow) (MPL-2.0).
